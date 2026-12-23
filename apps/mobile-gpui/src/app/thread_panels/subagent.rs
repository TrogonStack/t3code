//! The bar in place of the composer in a subagent's thread, and the work log it opens.
use super::sheet::Content;
use super::*;

const BUSY: &str = "child-work";

fn step_label(name: &str) -> String {
    let words = name.replace('_', " ").to_lowercase();
    let mut letters = words.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn live(status: &str) -> bool {
    matches!(status, "pending" | "running" | "waiting")
}

impl App {
    fn subagent_status(&self, subagent: &notices::Subagent, now: i64) -> String {
        let Some(status) = subagent.status.as_deref() else {
            return self.local("Starting");
        };
        let label = self.local(match status {
            "idle" => "Idle",
            "waiting" => "Waiting",
            "completed" => "Completed",
            "interrupted" => "Interrupted",
            "failed" => "Failed",
            "cancelled" | "rolled_back" => "Cancelled",
            _ => "Working",
        });
        let (end, wording) = if live(status) {
            (Some(now), "{label} {elapsed}")
        } else if status == "completed" {
            (subagent.completed_ms, "{label} in {elapsed}")
        } else {
            return label;
        };
        let (Some(start), Some(end)) = (subagent.started_ms, end) else {
            return label;
        };
        let elapsed = feed::duration(((end - start) / 1_000).max(1) * 1_000);
        self.local(wording)
            .replace("{label}", &label)
            .replace("{elapsed}", &elapsed)
    }

    /// Stands where the composer would, since a provider's own subagent takes no messages.
    pub(in crate::app) fn subagent_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let subagent = self.panels.notices.subagent.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let status = self.subagent_status(subagent, now_ms());
        let features = self.features();
        let model = features.map_or_else(
            || {
                subagent.selection["model"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            },
            |features| features.model_name(&subagent.selection),
        );
        let effort =
            features.and_then(|features| features.effort(&subagent.selection, &subagent.reported));
        let driver = self
            .panel_env()
            .and_then(|env| env.info.as_ref())
            .and_then(|info| {
                info.providers
                    .iter()
                    .find(|provider| subagent.selection["instanceId"] == provider.instance)
            })
            .map(|provider| provider.driver.clone());
        let described = match &effort {
            Some(effort) => format!("{model}, {effort}"),
            None => model.clone(),
        };
        let label = self
            .local("{modelDescription} subagent, {statusLabel}. It runs on its own and cannot take messages.")
            .replace("{modelDescription}", &described)
            .replace("{statusLabel}", &status);
        let parent = self.panels.notices.parent.clone();
        let ticks = subagent.status.as_deref().is_some_and(live);
        Some(
            div()
                .relative()
                .occlude()
                .debug_selector(|| "subagent-bar".into())
                .mx(px(10.5))
                .mt(px(5.25))
                .mb(px(6.))
                .flex()
                .items_center()
                .gap(px(10.5))
                .rounded(px(31.))
                .border_1()
                .border_color(rgb(if p.light { 0xececee } else { 0x191919 }))
                .bg(rgb(p.card_alt))
                .py(px(7.))
                .pr(px(7.))
                .pl(px(14.))
                .when(ticks, |bar| bar.child(self.ticking(cx)))
                .child(
                    column(1.75)
                        .id("subagent-status")
                        .aria_label(label)
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .items_center()
                                .gap(px(5.25))
                                .children(driver.map(|driver| {
                                    crate::icons::provider_sized(&driver, p.light, 16.)
                                }))
                                .child(
                                    note_text(model, p.text)
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(gpui::FontWeight::BOLD),
                                )
                                .children(effort.map(|effort| {
                                    note_text(effort, p.secondary_label()).flex_none()
                                })),
                        )
                        .child(
                            small(
                                self.local("{statusLabel} · Runs on its own")
                                    .replace("{statusLabel}", &status),
                                p.secondary_label(),
                            )
                            .font_features(conversation::tabular())
                            .truncate(),
                        ),
                )
                .when(self.thread_driver().is_some_and(driver_inspects), |bar| {
                    bar.child(
                        pill(
                            "subagent-work",
                            self.local("Work"),
                            Tone::Secondary,
                            true,
                            p,
                        )
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.open_sheet(Content::ChildWork, window, cx);
                            app.load_child_work(cx);
                        })),
                    )
                })
                .children(parent.map(|parent| {
                    pill(
                        "open-parent",
                        self.local("Open parent"),
                        Tone::Secondary,
                        true,
                        p,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let title = app
                            .panel_env()
                            .and_then(|env| env.rows.iter().find(|row| row.id == parent))
                            .map(|row| row.title.clone());
                        app.open_here(parent.clone(), title.unwrap_or_default(), cx);
                    }))
                })),
        )
    }

    fn load_child_work(&mut self, cx: &mut Context<Self>) {
        let Some((owner, thread)) = self.panel_target() else {
            return;
        };
        let call = (owner, Method::ChildWork, json!({ "threadId": thread }));
        self.run(BUSY, call, cx, |app, answer, _, _| {
            if app.shows_sheet(Content::ChildWork) {
                app.panels.work = Some(answer);
            }
        });
    }

    pub(super) fn child_work_sheet(&self, cx: &Context<Self>) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let quiet = p.secondary_label();
        let busy = self.busy(BUSY);
        let children = match &self.panels.work {
            None => vec![note_text(self.local("Loading…"), quiet)],
            Some(Err(error)) => vec![refused(
                error.text().map_or_else(
                    || self.local("Failed to read the subagent's work."),
                    String::from,
                ),
                p,
            )],
            Some(Ok(work)) => match work["children"].as_array() {
                Some(children) if !children.is_empty() => children
                    .iter()
                    .map(|child| self.child_work(child))
                    .collect(),
                _ => vec![note_text(
                    self.local("The provider has no record of which subagents this call started."),
                    quiet,
                )],
            },
        };
        let refresh = pill(
            "refresh-work",
            self.local("Refresh"),
            Tone::Secondary,
            !busy,
            p,
        )
        .when(!busy, |button| {
            button.on_click(cx.listener(|app, _, _, cx| app.load_child_work(cx)))
        });
        let sheet = column(16.)
            .px(px(20.))
            .pt(px(12.))
            .child(small(
                self.local("Read only. These subagents cannot take messages."),
                quiet,
            ))
            .children(children)
            .child(div().flex().justify_end().child(refresh));
        (self.local("Subagent work"), sheet)
    }

    fn child_work(&self, child: &Value) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let quiet = p.secondary_label();
        let mono = self.settings.prefs.appearance.mono();
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let role = child["role"]
            .as_str()
            .filter(|role| !role.is_empty())
            .map_or_else(|| self.local("Subagent"), String::from);
        let entry = column(7.)
            .child(note_text(role, p.text).font_weight(gpui::FontWeight::BOLD))
            .child(note_text(text(&child["prompt"]), quiet))
            .when(child["truncated"] == true, |entry| {
                entry.child(small(self.local("Earlier steps are not shown."), quiet))
            });
        let Some(steps) = child["steps"].as_array() else {
            return entry.child(small(self.local("No transcript yet."), quiet));
        };
        entry.child(
            column(7.)
                .border_l_1()
                .border_color(rgb(p.line))
                .pl(px(10.5))
                .children(steps.iter().map(|step| {
                    let mut label = step_label(step["type"].as_str().unwrap_or_default());
                    if let Some(status) = step["status"].as_str().filter(|status| *status != "DONE")
                    {
                        label = format!("{label} · {}", step_label(status));
                    }
                    let calls: Vec<_> = step["toolCalls"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|call| format!("{} {}", text(&call["name"]), text(&call["input"])))
                        .collect();
                    column(3.5)
                        .child(small(label, quiet).font_weight(gpui::FontWeight::BOLD))
                        .when(!calls.is_empty(), |step| {
                            step.child(small(calls.join("\n"), p.text).font_family(mono))
                        })
                        .children(
                            step["text"]
                                .as_str()
                                .map(|text| small(text.to_owned(), p.text).font_family(mono)),
                        )
                })),
        )
    }
}

/// The one provider whose subagents keep a work log of their own.
fn driver_inspects(driver: &str) -> bool {
    driver == "antigravity"
}
