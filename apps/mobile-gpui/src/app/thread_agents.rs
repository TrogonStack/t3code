use super::thread_sheet::{card, fit, text};
use super::work::{agents::sky, emerald, rose};
use super::*;
use crate::environment_settings::Provider;
use crate::icons;
use crate::net::thread_actions::Action;
use crate::net::thread_detail::{Agent, Member, Phase, PhaseTitle, Status, Stop, Tone, Workflow};
use gpui::{Div, Stateful};

fn tone(status: Status, p: appearance::Palette) -> u32 {
    match status {
        status if status.active() => sky(p.light),
        Status::Completed => emerald(p.light),
        Status::Failed => rose(p.light),
        _ => p.muted,
    }
}

fn capitalized(value: &str) -> String {
    let mut letters = value.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn dot(status: Status, p: appearance::Palette) -> Div {
    div()
        .flex_none()
        .h(px(fit(17.5)))
        .flex()
        .items_center()
        .child(
            div()
                .size(px(fit(7.)))
                .rounded_full()
                .bg(rgb(tone(status, p))),
        )
}

fn chevron(name: &'static str, p: appearance::Palette) -> Div {
    div()
        .flex_none()
        .child(icons::feed(name, fit(12.), p.tertiary))
}

/// The title with its state, as every agent row starts.
fn heading(title: String, state: String, status: Status, p: appearance::Palette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_baseline()
        .gap(px(fit(5.25)))
        .child(
            text(14., 19., p.text)
                .min_w_0()
                .truncate()
                .font_weight(crate::MEDIUM)
                .child(title),
        )
        .child(text(13., 17., p.muted).flex_none().child("·"))
        .child(
            text(13., 17., tone(status, p))
                .flex_none()
                .font_weight(crate::MEDIUM)
                .child(state),
        )
}

pub(super) fn provider_mark(
    provider: Option<&Provider>,
    driver: Option<&str>,
    under: u32,
    p: appearance::Palette,
) -> Div {
    let Some(driver) = provider.map(|provider| provider.driver.as_str()).or(driver) else {
        return div()
            .flex_none()
            .child(icons::feed("person.2", fit(11.), p.muted));
    };
    let mark = div()
        .relative()
        .flex_none()
        .size(px(fit(12.)))
        .child(icons::provider_sized(driver, p.light, fit(12.)));
    let Some(badge) = provider.and_then(|provider| provider.badge.as_ref()) else {
        return mark;
    };
    let (bg, ink) = badge.colors.unwrap_or((p.card, p.muted));
    mark.child(
        div()
            .absolute()
            .bottom(px(-3.))
            .right(px(-3.))
            .w(px(32.))
            .flex()
            .justify_end()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(12.))
                    .h(px(12.))
                    .px(px(2.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(under))
                    .bg(rgb(bg))
                    .text_size(px(7.))
                    .line_height(px(9.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(ink))
                    .whitespace_nowrap()
                    .child(badge.initials.clone()),
            ),
    )
}

impl App {
    fn agent_status(&self, status: Status) -> String {
        self.local(match status {
            Status::Pending | Status::Running => "Working",
            Status::Waiting => "Waiting",
            Status::Idle => "Idle",
            Status::Completed => "Completed",
            Status::Failed => "Failed",
            Status::Cancelled => "Cancelled",
            Status::Interrupted => "Interrupted",
        })
    }

    fn agent_provider(&self, instance: &str) -> Option<&Provider> {
        self.thread_env()?
            .info
            .as_ref()?
            .providers
            .iter()
            .find(|provider| provider.instance == instance)
    }

    pub(super) fn has_agents(&self) -> bool {
        self.thread_detail()
            .is_some_and(|detail| !detail.agents.is_empty() || detail.facts.running_subagents)
    }

    pub(super) fn agents_body(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let detail = self.thread_detail().cloned().unwrap_or_default();
        if detail.agents.is_empty() {
            return text(14., 19., p.muted)
                .pt(px(fit(21.)))
                .text_center()
                .child(self.local("No agents yet"));
        }
        div()
            .px(px(fit(17.5)))
            .children(detail.agents.iter().map(|agent| {
                match &agent.workflow {
                    Some(workflow) => self.workflow(agent, workflow, p, cx),
                    None => div()
                        .border_b_1()
                        .border_color(rgb(p.line))
                        .pl(px(agent.depth.min(4) as f32 * fit(16.)))
                        .child(self.agent_row(agent, p.bg, p, cx)),
                }
            }))
    }

    fn agent_time_of(
        &self,
        timing: crate::net::thread_detail::Timing,
        status: Status,
        cx: &Context<Self>,
    ) -> Option<Div> {
        timing
            .elapsed(status, now_ms())
            .map(|ms| self.clock(feed::duration(ms), status.active(), cx))
    }

    fn agent_row(
        &self,
        agent: &Agent,
        under: u32,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> Div {
        let state = self.agent_status(agent.status);
        let far = agent.remote.clone();
        let far = far.filter(|(machine, _)| self.far_thread(machine).is_some());
        let opens = agent.child.is_some() || far.is_some();
        let hint = self.local(if opens {
            "Opens this agent's thread"
        } else {
            "Provider-managed agent. Its work appears in the transcript."
        });
        let on = agent
            .runs_on
            .as_ref()
            .map(|label| self.local("on {label}").replace("{label}", label));
        let top = div()
            .min_h(px(fit(17.5)))
            .flex()
            .items_center()
            .gap(px(fit(7.)))
            .child(
                heading(agent.title.clone(), state.clone(), agent.status, p)
                    .children(on.map(|on| text(13., 17., p.muted).min_w_0().truncate().child(on))),
            )
            .children(
                self.agent_time_of(agent.timing, agent.status, cx)
                    .map(|d| d.text_size(px(fit(13.))).line_height(px(fit(17.)))),
            )
            .when(opens, |d| d.child(chevron("chevron.right", p)));
        let detail = agent.detail.clone().map(|detail| {
            let failed = agent.status == Status::Failed;
            text(13., 17., if failed { rose(p.light) } else { p.muted })
                .line_clamp(3)
                .text_ellipsis()
                .child(detail)
        });
        let id = format!("agent-row-{}", agent.key);
        let row = div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .aria_label(format!("{}, {state}", agent.title))
            .aria_description(hint)
            .flex_1()
            .min_w_0()
            .py(px(fit(12.25)))
            .flex()
            .when(agent.depth > 0, |d| {
                d.child(
                    div()
                        .flex_none()
                        .mr(px(fit(10.5)))
                        .w(px(1.))
                        .bg(rgb(p.line)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(fit(10.5)))
                    .child(dot(agent.status, p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(fit(3.5)))
                            .child(top)
                            .child(self.agent_metadata(agent, under, p))
                            .children(detail),
                    ),
            );
        div()
            .flex()
            .items_center()
            .child(self.opens_agent(row, agent.child.clone(), far, agent.title.clone(), cx))
            .children(self.stop_button(agent.stop.as_ref(), &agent.title, cx))
    }

    fn opens_agent(
        &self,
        row: Stateful<Div>,
        child: Option<String>,
        far: Option<(String, String)>,
        title: String,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(child) = child else {
            return row.when_some(far, |row, far| {
                row.role(gpui::Role::Link)
                    .active(|d| d.opacity(0.7))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        crate::phone::selection_tick();
                        app.close_thread_sheet(cx);
                        app.open_far(far.clone(), title.clone(), window, cx);
                    }))
            });
        };
        row.role(gpui::Role::Link)
            .active(|d| d.opacity(0.7))
            .on_click(cx.listener(move |app, _, _, cx| {
                crate::phone::selection_tick();
                app.open_beside(child.clone(), title.clone(), cx);
            }))
    }

    fn agent_metadata(&self, agent: &Agent, under: u32, p: appearance::Palette) -> Div {
        let provider = self.agent_provider(&agent.instance);
        let slug = agent.model.as_deref();
        let model = slug.map(|slug| provider.map_or(slug, |p| p.model_name(slug)));
        let effort = agent.effort.as_deref().map(|effort| {
            provider
                .and_then(|p| p.effort_name(effort))
                .unwrap_or(effort)
        });
        let label = [provider.map(|p| p.name.as_str()), model, effort]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let places = [
            ("Project", "folder", &agent.project),
            ("Branch", "arrow.triangle.branch", &agent.branch),
            ("Folder", "folder", &agent.folder),
        ];
        let small = || text(13., 17., p.muted);
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(fit(5.25)))
            .child(provider_mark(provider, agent.driver.as_deref(), under, p))
            .child(small().min_w_0().truncate().child(label))
            .children(
                places
                    .into_iter()
                    .filter_map(|(name, icon, value)| Some((name, icon, value.clone()?)))
                    .map(|(name, icon, value)| {
                        div()
                            .id(name)
                            .aria_label(format!("{}: {value}", self.local(name)))
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(fit(5.25)))
                            .child(small().flex_none().child("·"))
                            .child(
                                div()
                                    .flex_none()
                                    .child(icons::feed(icon, fit(11.), p.muted)),
                            )
                            .child(small().min_w_0().truncate().child(value))
                    }),
            )
    }

    fn stop_button(
        &self,
        stop: Option<&Stop>,
        label: &str,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let stop = stop.filter(|_| self.operates_thread())?.clone();
        let p = self.settings.prefs.appearance.palette();
        let busy = self.waits_for(|action| matches!(action, Action::Stop(known) if *known == stop));
        let name = match (&stop, busy) {
            (Stop::Workflow { .. }, true) => "Stopping workflow {label}",
            (Stop::Workflow { .. }, false) => "Stop workflow {label}",
            (_, true) => "Stopping agent {label}",
            (_, false) => "Stop agent {label}",
        };
        let label = label.to_owned();
        let id = format!("stop-{label}");
        Some(
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .role(gpui::Role::Button)
                .aria_label(self.local(name).replace("{label}", &label))
                .flex_none()
                .size(px(fit(42.)))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(if busy { p.subtle_strong } else { p.danger_bg }))
                .child(icons::stop(
                    fit(24.),
                    if busy { p.tertiary } else { p.danger },
                ))
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |app, _, window, cx| {
                        app.stop_agent(stop.clone(), &label, window, cx)
                    }))
                }),
        )
    }

    fn open_phase(&self, key: &str) -> Option<Option<u64>> {
        self.open_thread.sheet.as_ref()?.phases.get(key).copied()
    }

    fn show_phase(&mut self, key: &str, phase: Option<Option<u64>>, cx: &mut Context<Self>) {
        if let Some(sheet) = &mut self.open_thread.sheet {
            match phase {
                Some(phase) => sheet.phases.insert(key.to_owned(), phase),
                None => sheet.phases.remove(key),
            };
            cx.notify();
        }
    }

    fn phase_title(&self, phase: &Phase) -> String {
        match &phase.title {
            PhaseTitle::Named(title) => title.clone(),
            PhaseTitle::Number(number) => self
                .local("Phase {number}")
                .replace("{number}", &number.to_string()),
            PhaseTitle::Agents => self.local("Agents"),
            PhaseTitle::Other => self.local("Other"),
        }
    }

    fn workflow(
        &self,
        agent: &Agent,
        workflow: &Workflow,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> Div {
        let open = self
            .open_phase(&agent.key)
            .and_then(|key| workflow.phases.iter().find(|phase| phase.key == key));
        let state = self.agent_status(agent.status);
        let id = format!("workflow-{}", agent.key);
        let key = agent.key.clone();
        let next = if open.is_some() {
            None
        } else {
            workflow.current()
        };
        let filled = !workflow.phases.is_empty();
        let header = div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .role(gpui::Role::Button)
            .aria_label(
                self.local("{label} workflow, {status}")
                    .replace("{label}", &workflow.name)
                    .replace("{status}", &state),
            )
            .aria_description(self.local(if open.is_some() {
                "Collapses the workflow"
            } else {
                "Opens the current phase"
            }))
            .aria_expanded(open.is_some())
            .flex_1()
            .min_w_0()
            .min_h(px(fit(63.)))
            .px(px(fit(14.)))
            .py(px(fit(10.5)))
            .flex()
            .items_center()
            .gap(px(fit(10.5)))
            .child(
                div()
                    .flex_none()
                    .size(px(fit(21.)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::feed(
                        "point.3.connected.trianglepath.dotted",
                        fit(22.),
                        p.text,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(fit(3.5)))
                    .child(text(16., 23., p.text).child(workflow.name.clone()))
                    .child(text(14., 19., p.muted).child(state)),
            )
            .children(
                self.agent_time_of(agent.timing, agent.status, cx)
                    .map(|d| d.text_size(px(fit(14.))).line_height(px(fit(19.)))),
            )
            .when(filled, |d| {
                d.child(chevron(
                    if open.is_some() {
                        "chevron.up"
                    } else {
                        "chevron.down"
                    },
                    p,
                ))
                .active(|d| d.opacity(0.7))
                .on_click(cx.listener(move |app, _, _, cx| app.show_phase(&key, next, cx)))
            });
        let rail = filled.then(|| {
            div()
                .id(SharedString::from(format!("rail-{}", agent.key)))
                .overflow_x_scroll()
                .child(
                    div()
                        .flex()
                        .gap(px(fit(7.)))
                        .px(px(fit(14.)))
                        .pb(px(fit(10.5)))
                        .children(workflow.phases.iter().map(|phase| {
                            let selected = open.is_some_and(|open| open.key == phase.key);
                            self.phase_chip(&agent.key, phase, selected, p, cx)
                        })),
                )
        });
        div().my(px(fit(7.))).child(
            card(p)
                .child(
                    div().flex().items_center().child(header).children(
                        self.stop_button(agent.stop.as_ref(), &workflow.name, cx)
                            .map(|button| button.mr(px(fit(7.)))),
                    ),
                )
                .children(rail)
                .children(open.map(|phase| self.phase_members(agent, phase, p, cx))),
        )
    }

    fn phase_chip(
        &self,
        agent: &str,
        phase: &Phase,
        selected: bool,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let tone = phase.tone();
        let (icon, state) = match tone {
            Tone::Working => ("circle.inset.filled", "working"),
            Tone::Completed => ("checkmark.circle.fill", "completed"),
            Tone::Failed => ("xmark.circle.fill", "failed"),
            Tone::Stopped => ("circle", "stopped"),
            Tone::Queued => ("circle.dashed", "queued"),
        };
        let title = self.phase_title(phase);
        let count = matches!(tone, Tone::Working | Tone::Failed)
            .then(|| format!("{}/{}", phase.completed(), phase.members.len()));
        let mut spoken = self
            .local("{title} phase, {tone}")
            .replace("{title}", &title)
            .replace("{tone}", &self.local(state));
        let mut label = title;
        if let Some(count) = count {
            spoken = format!(
                "{spoken}, {}",
                self.local("{count} completed").replace("{count}", &count)
            );
            label = format!("{count} {label}");
        }
        let ink = if selected { p.on_primary } else { p.muted };
        let (key, agent) = (phase.key, agent.to_owned());
        let id = format!(
            "phase-{agent}-{}",
            key.map_or("rest".into(), |k| k.to_string())
        );
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .role(gpui::Role::Button)
            .aria_label(spoken)
            .aria_selected(selected)
            .flex_none()
            .min_h(px(fit(28.)))
            .px(px(fit(10.5)))
            .py(px(fit(5.25)))
            .flex()
            .items_center()
            .gap(px(fit(5.25)))
            .rounded(px(fit(14.)))
            .bg(rgb(if selected { p.accent } else { p.subtle }))
            .active(|d| d.opacity(0.7))
            .child(div().flex_none().child(icons::feed(icon, fit(15.), ink)))
            .child(
                text(14., 19., ink)
                    .max_w(px(180.))
                    .truncate()
                    .font_weight(crate::MEDIUM)
                    .child(label),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.show_phase(&agent, (!selected).then_some(key), cx)
            }))
    }

    fn phase_members(
        &self,
        workflow: &Agent,
        phase: &Phase,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> Div {
        let row = || div().border_t_1().border_color(rgb(p.divider_card));
        if phase.members.is_empty() {
            return row()
                .px(px(fit(14.)))
                .py(px(fit(10.5)))
                .child(text(14., 19., p.muted).child(self.local("No agents yet")));
        }
        let provider = self.agent_provider(&workflow.instance);
        div().children(phase.members.iter().map(|member| {
            div()
                .child(row().child(self.member_row(member, provider, p, cx)))
                .children(member.below.iter().map(|agent| {
                    row()
                        .pr(px(fit(14.)))
                        .pl(px(fit(16. + agent.depth.min(4) as f32 * 14.)))
                        .child(self.agent_row(agent, p.panel, p, cx))
                }))
        }))
    }

    fn member_row(
        &self,
        member: &Member,
        provider: Option<&Provider>,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let state = self.agent_status(member.status);
        let model = member
            .model
            .as_deref()
            .map(|slug| provider.map_or(slug, |p| p.model_name(slug)).to_owned());
        let effort = member.effort.as_deref().map(|effort| {
            provider
                .and_then(|p| p.effort_name(effort))
                .map_or_else(|| capitalized(effort), str::to_owned)
        });
        let speed = member.speed.as_deref().map(capitalized);
        let fast = member.speed.as_deref() == Some("fast");
        let labels: Vec<String> = [model, effort].into_iter().flatten().collect();
        let spoken = [member.title.clone(), state.clone()]
            .into_iter()
            .chain(labels.iter().cloned())
            .chain(speed.clone())
            .chain(member.error.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let amber = if p.light { 0xb45309 } else { 0xfcd34d };
        let metadata = (!labels.is_empty() || speed.is_some()).then(|| {
            let mut line = labels.join(" · ");
            if speed.is_some() && !labels.is_empty() {
                line.push_str(" · ");
            }
            div()
                .min_w_0()
                .flex()
                .items_center()
                .child(text(13., 17., p.muted).min_w_0().truncate().child(line))
                .children(speed.map(|speed| {
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(fit(1.75)))
                        .when(fast, |d| d.child(icons::feed("bolt.fill", fit(11.), amber)))
                        .child(text(13., 17., if fast { amber } else { p.muted }).child(speed))
                }))
        });
        let line = |value: &Option<String>, color: u32| {
            value
                .clone()
                .map(|value| text(13., 17., color).truncate().child(value))
        };
        let id = format!("member-{}", member.key);
        let row = div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .aria_label(spoken)
            .aria_description(self.local(if member.child.is_some() {
                "Opens this agent's thread"
            } else {
                "Its thread is not available yet"
            }))
            .min_h(px(fit(38.5)))
            .px(px(fit(14.)))
            .py(px(fit(10.5)))
            .flex()
            .gap(px(fit(10.5)))
            .child(dot(member.status, p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(fit(3.5)))
                    .child(
                        div()
                            .min_h(px(fit(17.5)))
                            .flex()
                            .items_center()
                            .gap(px(fit(7.)))
                            .child(heading(member.title.clone(), state, member.status, p))
                            .children(
                                self.agent_time_of(member.timing, member.status, cx)
                                    .map(|d| d.text_size(px(fit(13.))).line_height(px(fit(17.)))),
                            )
                            .when(member.child.is_some(), |d| {
                                d.child(chevron("chevron.right", p))
                            }),
                    )
                    .children(metadata)
                    .children(line(&member.prompt, p.muted))
                    .children(line(&member.error, rose(p.light))),
            );
        self.opens_agent(row, member.child.clone(), None, member.title.clone(), cx)
    }
}
