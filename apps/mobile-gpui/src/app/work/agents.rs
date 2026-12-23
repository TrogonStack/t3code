use super::*;

const AVATAR: f32 = 24.5;

pub(in crate::app) fn sky(light: bool) -> u32 {
    if light { 0x0284c7 } else { 0x38bdf8 }
}

fn tone(stage: Stage, light: bool, p: appearance::Palette) -> u32 {
    match stage {
        Stage::Running => sky(light),
        Stage::Done => emerald(light),
        Stage::Failed => rose(light),
        Stage::Idle | Stage::Stopped | Stage::Declined => p.muted,
    }
}

/// From the first start to the last end, or to now while one of them works.
fn elapsed(items: &[Item], now: i64) -> Option<String> {
    let start = items.iter().filter_map(|item| item.created).min()?;
    let live = items.iter().any(|item| item.activity.running());
    let end = if live {
        now
    } else {
        items
            .iter()
            .filter_map(|item| item.activity.ended_ms)
            .max()?
    };
    (end - start >= 1000).then(|| feed::duration(end - start))
}

impl App {
    fn agent_state(&self, stage: Stage) -> String {
        self.local(match stage {
            Stage::Running => "Working",
            Stage::Idle => "Idle",
            Stage::Done => "Completed",
            Stage::Failed => "Failed",
            Stage::Stopped | Stage::Declined => "Cancelled",
        })
    }

    fn agent_counts(&self, items: &[Item]) -> String {
        [
            ("{count} working", [Stage::Running, Stage::Running]),
            ("{count} done", [Stage::Done, Stage::Done]),
            ("{count} failed", [Stage::Failed, Stage::Failed]),
            ("{count} stopped", [Stage::Stopped, Stage::Declined]),
            ("{count} idle", [Stage::Idle, Stage::Idle]),
        ]
        .into_iter()
        .filter_map(|(label, stages)| {
            let count = items
                .iter()
                .filter(|item| stages.contains(&item.activity.stage))
                .count();
            (count > 0).then(|| self.local(label).replace("{count}", &count.to_string()))
        })
        .collect::<Vec<_>>()
        .join(" · ")
    }

    fn agent_time(&self, items: &[Item], cx: &Context<Self>) -> Option<Div> {
        let live = items.iter().any(|item| item.activity.running());
        elapsed(items, now_ms()).map(|time| {
            self.clock(time, live, cx)
                .text_size(px(13.))
                .line_height(px(17.))
        })
    }

    /// An elapsed time that is drawn again each second while it is `live` and on screen.
    pub(in crate::app) fn clock(&self, time: String, live: bool, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let painted = live.then(|| self.pulse(true, cx));
        div()
            .relative()
            .flex_none()
            .font_features(conversation::tabular())
            .text_color(rgb(p.muted))
            .child(time)
            .children(painted.map(|painted| {
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if window.content_mask().bounds.intersects(&bounds) {
                            painted.set(true);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
            }))
    }

    pub(super) fn agents(&self, row: &str, items: Vec<Item>, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let Some(owner) = (match &self.screen {
            Screen::Thread { owner, .. } => Some(*owner),
            _ => None,
        }) else {
            return div();
        };
        let Some(first) = items.first().map(|item| item.id.clone()) else {
            return div();
        };
        let many = items.len() > 1;
        let open = !many || self.work.open.contains(&first);
        div()
            .when(many, |d| {
                d.child(self.agent_group(row, &first, &items, open, cx))
            })
            .when(open, |d| {
                d.child(
                    div()
                        .mb(px(3.5))
                        .p(px(3.5))
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .rounded(px(10.5))
                        .border(px(1.))
                        .border_color(rgb(p.line))
                        .bg(tint(p.card, 0.3))
                        .children(
                            items
                                .iter()
                                .map(|item| self.agent(item, owner, light, p, cx)),
                        ),
                )
            })
    }

    fn agent_group(
        &self,
        row: &str,
        first: &str,
        items: &[Item],
        open: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let has = |stage| items.iter().any(|item| item.activity.stage == stage);
        let color = if has(Stage::Running) {
            sky(light)
        } else if has(Stage::Failed) {
            rose(light)
        } else {
            p.muted
        };
        let title = self.local_count("{count} subagents", items.len() as i64);
        let counts = self.agent_counts(items);
        let avatar = || {
            div()
                .size(px(AVATAR))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border(px(1.))
                .border_color(rgb(p.line))
                .bg(rgb(p.card))
        };
        let rest = items.len().saturating_sub(3);
        let id = format!("agents-{first}");
        let (key, row) = (first.to_owned(), row.to_owned());
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .role(gpui::Role::Button)
            .aria_label(format!("{title}, {counts}"))
            .min_h(px(49.))
            .px(px(INSET))
            .py(px(7.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(10.5))
            .active(|d| d.bg(rgb(p.subtle)))
            .child(
                div()
                    .flex()
                    .children(items.iter().take(3).enumerate().map(|(at, item)| {
                        avatar().when(at > 0, |d| d.ml(px(-7.))).child(
                            crate::icons::provider_sized(&item.activity.driver, light, 15.),
                        )
                    }))
                    .when(rest > 0, |d| {
                        d.child(
                            avatar()
                                .ml(px(-7.))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(rgb(p.muted))
                                .child(format!("+{rest}")),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.75))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(LABEL.0))
                            .line_height(px(LABEL.1))
                            .font_weight(crate::MEDIUM)
                            .text_color(rgb(p.text))
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(color))
                            .child(counts),
                    ),
            )
            .children(self.agent_time(items, cx))
            .child(trailing(Some(open), p))
            .on_click(cx.listener(move |app, _, _, cx| app.toggle(&key, &row, cx)))
    }

    fn agent(
        &self,
        item: &Item,
        owner: Owner,
        light: bool,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let activity = &item.activity;
        let color = tone(activity.stage, light, p);
        let state = self.agent_state(activity.stage);
        let small = |color: u32| {
            div()
                .text_size(px(13.))
                .line_height(px(17.))
                .text_color(rgb(color))
        };
        let detail = activity.body.output.trim();
        let id = format!("agent-{}", item.id);
        let hint = if activity.child.is_some() {
            self.local("Opens this agent's thread")
        } else {
            self.local("Provider-managed agent")
        };
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .aria_label(format!("{}, {state}, {hint}", activity.label))
            .p(px(10.5))
            .rounded(px(7.))
            .flex()
            .gap(px(10.5))
            .child(
                div()
                    .h(px(17.5))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(div().size(px(7.)).rounded_full().bg(rgb(color))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.5))
                    .child(
                        div()
                            .min_h(px(17.5))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(LABEL.0))
                                    .line_height(px(LABEL.1))
                                    .font_weight(crate::MEDIUM)
                                    .text_color(rgb(p.text))
                                    .child(activity.label.clone()),
                            )
                            .child(small(p.muted).flex_none().child("·"))
                            .child(
                                small(color)
                                    .flex_none()
                                    .font_weight(crate::MEDIUM)
                                    .child(state),
                            )
                            .children(self.agent_time(std::slice::from_ref(item), cx)),
                    )
                    .when(!detail.is_empty(), |d| {
                        d.child(
                            small(if activity.stage == Stage::Failed {
                                rose(light)
                            } else {
                                p.muted
                            })
                            .line_clamp(3)
                            .text_ellipsis()
                            .child(crate::net::activity::plain(detail)),
                        )
                    }),
            )
            .when_some(activity.child.clone(), |d, child| {
                let title = activity.label.clone();
                d.role(gpui::Role::Button)
                    .active(|d| d.bg(rgb(p.subtle)))
                    .child(
                        div()
                            .h(px(17.5))
                            .flex_none()
                            .flex()
                            .items_center()
                            .child(crate::icons::feed("chevron.right", 12., p.tertiary)),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.open(owner, child.clone(), title.clone(), cx)
                    }))
            })
    }
}
