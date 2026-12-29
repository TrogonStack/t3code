//! The pill above the composer: what the thread is doing, its agents and its queue.
use super::conversation::tabular;
use super::thread_sheet::{Kind, card, fit, section, text};
use super::*;
use crate::icons;
use crate::net::thread_actions::Action;
use crate::shell_model::open::{ChildInput, ChildKind, Goal, GoalState};
use gpui::{AnyElement, Div, Stateful};

enum State<'a> {
    Stopping,
    Unresponsive(&'a str),
    Starting,
    Input(&'a ChildInput, String),
    Goal(&'a Goal),
    Extensions(&'a [String]),
}

fn tokens(count: u64) -> String {
    let thousands = (count as f64 / 1_000.).round();
    if count < 1_000 {
        return count.to_string();
    }
    if thousands < 1_000. {
        return format!("{thousands}k");
    }
    let millions = format!("{:.1}", count as f64 / 1_000_000.);
    format!("{}m", millions.trim_end_matches(".0"))
}

fn divider(p: appearance::Palette) -> Div {
    div().flex_none().w(px(1.)).h(px(14.)).bg(rgb(p.line))
}

fn segment(id: &'static str, label: String) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_none()
        .h_full()
        .px(px(10.5))
        .flex()
        .items_center()
}

impl App {
    fn thread_goal(&self) -> Option<&Goal> {
        self.transcript.as_ref()?;
        self.thread_detail()?.facts.goal.as_ref()
    }

    fn runs(&self) -> bool {
        self.queue
            .state
            .as_ref()
            .is_some_and(|state| state.active.is_some())
    }

    pub(super) fn goal_title(&self) -> Option<String> {
        let title = match self.thread_goal()?.state {
            GoalState::Active if self.runs() => "Pursuing goal",
            GoalState::Active => "Goal set",
            GoalState::Paused => "Goal paused",
            GoalState::Blocked => "Goal blocked",
            GoalState::UsageLimited => "Goal hit a usage limit",
            GoalState::BudgetLimited => "Goal reached its token budget",
            GoalState::Complete => "Goal complete",
        };
        Some(self.local(title))
    }

    fn goal_usage(&self, goal: &Goal) -> Option<String> {
        let mut parts = Vec::new();
        if goal.tokens > 0 {
            let used = tokens(goal.tokens);
            parts.push(match goal.budget {
                Some(budget) => self
                    .local("{used} / {budget} tokens")
                    .replace("{used}", &used)
                    .replace("{budget}", &tokens(budget)),
                None => self.local("{used} tokens").replace("{used}", &used),
            });
        }
        if goal.seconds >= 60 {
            parts.push(feed::duration(goal.seconds.saturating_mul(1000) as i64));
        }
        if goal.checks > 0 {
            parts.push(self.local_count("{count} checks", goal.checks as i64));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// The label and command of each thing the provider lets a client do to its goal.
    fn goal_commands(&self, goal: &Goal) -> Vec<(&'static str, &'static str)> {
        let driver = self.open_row().and_then(|row| {
            let (instance, _) = row.model.as_ref()?;
            let env = self.thread_env()?;
            env.info
                .as_ref()?
                .providers
                .iter()
                .find(|provider| provider.instance == *instance)
                .map(|provider| provider.driver.as_str())
        });
        let mut commands = Vec::new();
        if driver == Some("antigravity") {
            return commands;
        }
        if driver != Some("claudeAgent")
            && !self.runs()
            && !matches!(goal.state, GoalState::Active | GoalState::Complete)
        {
            commands.push(("Resume", "/goal resume"));
        }
        commands.push(("Clear", "/goal clear"));
        commands
    }

    fn commands_goal(&self) -> bool {
        self.operates_thread() && !self.waits_for(|action| matches!(action, Action::Goal { .. }))
    }

    fn command_goal(&mut self, command: &'static str, cx: &mut Context<Self>) {
        if self.commands_goal() {
            let queue = self.must_queue();
            self.ask_thread(Action::Goal { command, queue }, cx);
        }
    }

    pub(super) fn goal_body(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let Some(goal) = self.thread_goal() else {
            return div();
        };
        let enabled = self.commands_goal();
        let row = |id: &'static str, icon: &'static str, label: &str, color: u32| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::Role::Button)
                .aria_label(self.local(label))
                .min_h(px(fit(49.)))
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
                        .child(icons::feed(icon, fit(22.), color)),
                )
                .child(text(16., 23., color).child(self.local(label)))
        };
        let objective = goal.objective.clone();
        let copy = row("copy-goal", "doc.on.doc", "Copy goal", p.text).on_click(cx.listener(
            move |_, _, _, cx| {
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    gpui::ClipboardItem::new_string(objective.clone()),
                );
                crate::phone::selection_tick();
            },
        ));
        let commands = self
            .goal_commands(goal)
            .into_iter()
            .map(|(label, command)| {
                let row = if label == "Resume" {
                    row("resume-goal", "play", "Resume goal", p.text)
                } else {
                    row("clear-goal", "trash", "Clear goal", p.danger)
                };
                row.map(|row| {
                    if enabled {
                        row.on_click(cx.listener(move |app, _, _, cx| {
                            app.close_thread_sheet(cx);
                            app.command_goal(command, cx);
                        }))
                    } else {
                        row.opacity(0.45)
                    }
                })
            });
        div()
            .px(px(fit(20.)))
            .pt(px(fit(12.)))
            .flex()
            .flex_col()
            .gap(px(fit(20.)))
            .child(
                section(Some(self.local("Goal objective")), p).child(
                    card(p).child(
                        text(16., 23., p.text)
                            .px(px(fit(14.)))
                            .py(px(fit(10.5)))
                            .child(goal.objective.clone()),
                    ),
                ),
            )
            .children(self.goal_usage(goal).map(|usage| {
                section(Some(self.local("Usage")), p).child(
                    card(p).child(
                        div()
                            .px(px(fit(14.)))
                            .py(px(fit(10.5)))
                            .flex()
                            .items_center()
                            .gap(px(fit(8.75)))
                            .child(icons::feed("chart.bar.xaxis", fit(15.), p.muted))
                            .child(
                                text(16., 23., p.text)
                                    .flex_1()
                                    .min_w_0()
                                    .font_features(tabular())
                                    .child(usage),
                            ),
                    ),
                )
            }))
            .child(section(None, p).child(card(p).child(copy).children(commands)))
    }

    fn input_title(&self, inputs: &[ChildInput]) -> String {
        let count = inputs.len() as i64;
        let approvals = inputs.iter().filter(|input| input.approval).count();
        let all = |kind| inputs.iter().all(|input| input.kind == kind);
        let need = if approvals == inputs.len() {
            0
        } else if approvals == 0 {
            1
        } else {
            2
        };
        if let [input] = inputs {
            let titles = match input.kind {
                ChildKind::SideChat => ["Side chat needs approval", "Side chat needs input"],
                _ => ["Subagent needs approval", "Subagent needs input"],
            };
            return self.local(titles[need.min(1)]);
        }
        let titles = if all(ChildKind::SideChat) {
            [
                "{count} side chats need approval",
                "{count} side chats need input",
                "{count} side chats need you",
            ]
        } else if all(ChildKind::Subagent) {
            [
                "{count} subagents need approval",
                "{count} subagents need input",
                "{count} subagents need you",
            ]
        } else {
            [
                "{count} threads need approval",
                "{count} threads need input",
                "{count} threads need you",
            ]
        };
        self.local(titles[need])
            .replace("{count}", &count.to_string())
    }

    fn pill_state(&self) -> Option<State<'_>> {
        let detail = self.thread_detail();
        let ready = self.transcript.is_some();
        if ready {
            let stop = detail.and_then(|detail| {
                let background = detail.facts.background_tasks;
                detail
                    .stop
                    .as_ref()
                    .filter(|stop| !stop.background || background)
            });
            if let Some(stop) = stop.filter(|stop| stop.unresponsive) {
                return Some(State::Unresponsive(&stop.run));
            }
            if stop.is_some() || self.stopping() {
                return Some(State::Stopping);
            }
        }
        if self.asks_question() || !self.approvals().is_empty() {
            return None;
        }
        if self.starting() {
            return Some(State::Starting);
        }
        let facts = &detail.filter(|_| ready)?.facts;
        if let Some(first) = facts.inputs.first() {
            return Some(State::Input(first, self.input_title(&facts.inputs)));
        }
        self.thread_goal().map(State::Goal).or_else(|| {
            let statuses = self.extension_statuses();
            (!statuses.is_empty()).then_some(State::Extensions(statuses))
        })
    }

    /// A thread that was just sent and whose messages have not arrived yet.
    pub(super) fn starting(&self) -> bool {
        self.work.started_here
            && self.transcript.is_none()
            && self.thread_error.is_none()
            && !self
                .thread_detail()
                .is_some_and(|detail| detail.wants_worktree)
    }

    fn pill_tally(&self) -> Option<(String, String)> {
        let tally = self.thread_detail()?.tally.as_ref()?;
        Some(if tally.live > 0 {
            (
                format!("{}/{}", tally.live, tally.total),
                self.local_count("{live} of {total} agents working", tally.total as i64)
                    .replace("{live}", &tally.live.to_string())
                    .replace("{total}", &tally.total.to_string()),
            )
        } else {
            (
                self.local("{count} done")
                    .replace("{count}", &tally.settled.to_string()),
                self.local_count("{count} agents done", tally.settled as i64),
            )
        })
    }

    pub(super) fn has_pill(&self) -> bool {
        self.queued() > 0
            || self.pill_tally().is_some()
            || self.pill_state().is_some()
            || self.has_previews()
    }

    /// The pill's own segments, in the order they read.
    pub(super) fn pill_segments(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = self.settings.prefs.appearance.palette();
        let mut segments = Vec::new();
        let status = |icon: AnyElement| {
            div()
                .min_w_0()
                .h_full()
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(7.))
                .child(div().flex_none().child(icon))
        };
        let label = |label: String| div().min_w_0().truncate().child(label);
        let spinner = || self.spinner(16., p.muted, cx).into_any_element();
        match self.pill_state() {
            Some(State::Stopping) => segments.push(
                status(spinner())
                    .child(label(self.local("Stopping…")))
                    .into_any_element(),
            ),
            Some(State::Unresponsive(run)) => {
                let icon = icons::feed("exclamationmark.triangle", 13., p.warning);
                segments.push(
                    status(icon.into_any_element())
                        .child(label(self.local("Not responding to Stop")))
                        .into_any_element(),
                );
                let offered = self.operates_thread()
                    && self
                        .thread_env()
                        .and_then(|env| env.info.as_ref())
                        .is_some_and(|info| info.force_stops);
                if offered {
                    let forcing = self.waits_for(|a| matches!(a, Action::ForceStop { .. }));
                    let run = run.to_owned();
                    segments.push(
                        segment("force-stop", self.local("Force stop the agent"))
                            .child(self.local(if forcing {
                                "Force stopping..."
                            } else {
                                "Force stop"
                            }))
                            .map(|button| {
                                if forcing {
                                    button.opacity(0.5)
                                } else {
                                    button.on_click(cx.listener(move |app, _, window, cx| {
                                        app.force_stop(run.clone(), window, cx);
                                    }))
                                }
                            })
                            .into_any_element(),
                    );
                }
            }
            Some(State::Starting) => segments.push(
                div()
                    .px(px(14.))
                    .child(self.shimmering(
                        crate::icons::feed("arrow.triangle.branch", 14., p.tertiary),
                        &self.local("Starting…"),
                        cx,
                    ))
                    .into_any_element(),
            ),
            Some(State::Input(input, title)) => {
                let action = if input.approval {
                    "Open approval from {title}"
                } else {
                    "Open question from {title}"
                };
                let (thread, name) = (input.thread.clone(), input.title.clone());
                segments.push(
                    status(icons::feed("text.bubble", 13., p.text).into_any_element())
                        .id("open-input")
                        .debug_selector(|| "open-input".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local(action).replace("{title}", &input.title))
                        .child(label(title))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            window.dismiss_virtual_keyboard();
                            app.open_beside(thread.clone(), name.clone(), cx);
                        }))
                        .into_any_element(),
                );
            }
            Some(State::Extensions(statuses)) => {
                let title = format!("Pi · {}", statuses.join(" · "));
                let all = statuses.join("\n\n");
                segments.push(
                    segment("pi-status", title.clone())
                        .flex_shrink(1.)
                        .min_w_0()
                        .px(px(14.))
                        .child(label(title))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.alert_text("Pi", &all, window, cx);
                        }))
                        .into_any_element(),
                );
            }
            Some(State::Goal(goal)) => {
                let title = self.goal_title().unwrap_or_default();
                let usage = self.goal_usage(goal);
                let spoken = match &usage {
                    Some(usage) => format!("{title}, {usage}: {}", goal.objective),
                    None => format!("{title}: {}", goal.objective),
                };
                let rest = usage
                    .into_iter()
                    .chain([goal.objective.replace('\n', " ")])
                    .map(|part| format!(" · {part}"))
                    .collect::<String>();
                segments.push(
                    status(icons::feed("target", 13., p.text).into_any_element())
                        .id("open-goal")
                        .debug_selector(|| "open-goal".into())
                        .role(gpui::Role::Button)
                        .aria_label(spoken)
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .font_features(tabular())
                                .child(div().flex_none().child(title))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(rgb(p.muted))
                                        .child(rest),
                                ),
                        )
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.open_thread_sheet(Kind::Goal, window, cx);
                        }))
                        .into_any_element(),
                );
                let enabled = self.commands_goal();
                for (name, command) in self.goal_commands(goal) {
                    let (id, spoken) = if name == "Resume" {
                        ("pill-resume-goal", "Resume goal")
                    } else {
                        ("pill-clear-goal", "Clear goal")
                    };
                    segments.push(
                        segment(id, self.local(spoken))
                            .child(self.local(name))
                            .map(|button| {
                                if enabled {
                                    button.on_click(cx.listener(move |app, _, _, cx| {
                                        app.command_goal(command, cx);
                                    }))
                                } else {
                                    button.opacity(0.5)
                                }
                            })
                            .into_any_element(),
                    );
                }
            }
            None => {}
        }
        let tally = self.pill_tally();
        let alone = segments.is_empty() && tally.is_none() && self.queued() == 0;
        segments.extend(self.preview_segment(alone, cx));
        if let Some((shown, spoken)) = tally {
            let spoken = self
                .local("Open agents, {agents}")
                .replace("{agents}", &spoken);
            segments.push(
                segment("open-agents", spoken)
                    .gap(px(5.25))
                    .font_features(tabular())
                    .child(icons::feed("person.2", 13., p.text))
                    .child(shown)
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.open_thread_sheet(Kind::Agents, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        let queued = self.queued();
        if queued > 0 {
            segments.push(
                segment(
                    "show-queue",
                    self.local_count("Open queue, {count} messages", queued as i64),
                )
                .gap(px(7.))
                .font_features(tabular())
                .child(icons::feed("list.number", 13., p.text))
                .child(self.local_count("{count} queued", queued as i64))
                .on_click(cx.listener(|app, _, window, cx| app.open_queue(window, cx)))
                .into_any_element(),
            );
        }
        let mut row = Vec::with_capacity(segments.len() * 2);
        for segment in segments {
            if !row.is_empty() {
                row.push(divider(p).into_any_element());
            }
            row.push(segment);
        }
        row
    }

    /// Opens another thread of the open thread's environment.
    pub(super) fn open_beside(&mut self, thread: String, title: String, cx: &mut Context<Self>) {
        if let Screen::Thread { owner, .. } = &self.screen {
            self.open(*owner, thread, title, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tokens;

    #[test]
    fn goal_tokens_round_like_the_other_clients() {
        let shown = [999, 1_499, 999_499, 999_500, 2_340_000].map(tokens);
        assert_eq!(shown, ["999", "1k", "999k", "1m", "2.3m"]);
    }
}
