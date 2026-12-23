use super::*;
use crate::net::feed::{Answer, Ask, Request as Call};
use feed::setup::{Held, Look, Phase, ROW as SETUP, Setup, Snapshot, Stage as Step, Status};

const SMALL: (f32, f32) = (12., 16.);

#[derive(Default)]
pub(super) struct State {
    /// The connection that the reader below listens on.
    followed: Option<(Owner, u64)>,
    reader: Option<gpui::Task<()>>,
    held: Held,
    retryable: HashSet<String>,
    retrying: HashSet<String>,
    /// The row of the turn that tells about a setup which still runs.
    chip: Option<String>,
}

impl State {
    pub(super) fn chip(&self, row: &str) -> bool {
        self.chip.as_deref() == Some(row)
    }
}

impl App {
    fn setup<'a>(&'a self, entries: &'a [Entry]) -> Setup<'a> {
        Setup {
            held: self.work.setup.held.snapshot.as_ref(),
            entries,
            runs: &self.media.runs,
            extras: &self.media.rows,
        }
    }

    pub(super) fn setup_holds_turn(&self) -> bool {
        self.setup(self.work.source.as_deref().unwrap_or_default())
            .holds_turn()
    }

    pub(super) fn place_setup(&mut self, entries: &[Entry], rows: &mut Vec<Shown>) {
        self.work.setup.chip = self.setup(entries).place(rows);
        self.work.setup.retryable =
            crate::net::transcript::retryable(&self.media.runs, &self.media.rows);
    }

    pub(super) fn ask_feed(&self, ask: Ask, reply: async_channel::Sender<Answer>) -> bool {
        let Some((env, _)) = self.media_scope() else {
            return false;
        };
        let call = Call {
            epoch: env.access.epoch,
            ask,
            reply,
        };
        let sent = (env.id, Command::Feed(Box::new(call)));
        self.commands.try_send(sent).is_ok()
    }

    fn wants_setup(&self) -> bool {
        let row = self.open_row();
        let held = &self.work.setup.held.snapshot;
        feed::latest(&self.media.runs).is_some_and(|run| run.status == "preparing")
            || row.is_some_and(|row| row.state == Some("Setting up"))
            || held.as_ref().is_some_and(|held| held.running())
            || !self.work.setup.retryable.is_empty()
            || held.is_none() && row.is_some_and(|row| row.is_worktree)
    }

    /// Listens to how the worktree is being prepared for as long as that can still change.
    pub(in crate::app) fn follow_setup(&mut self, cx: &mut Context<Self>) {
        self.follow_automations(cx);
        self.follow_opening(cx);
        let wanted = self
            .media_scope()
            .filter(|_| self.work.source.is_some() && self.wants_setup())
            .map(|(env, thread)| ((env.id, env.access.epoch), thread.to_owned()));
        if wanted.as_ref().map(|(scope, _)| *scope) == self.work.setup.followed {
            return;
        }
        self.work.setup.reader = None;
        self.work.setup.followed = wanted.as_ref().map(|(scope, _)| *scope);
        let Some((_, thread)) = wanted else {
            return;
        };
        let (reply, answers) = async_channel::unbounded();
        let ask = Ask::Setup {
            thread: thread.clone(),
        };
        if !self.ask_feed(ask, reply) {
            return;
        }
        self.work.setup.reader = Some(cx.spawn(async move |this, cx| {
            while let Ok(Answer::Item(value)) = answers.recv().await {
                let read = Snapshot::read(&value, &thread);
                if read.is_none() && !value.is_null() {
                    continue;
                }
                let told = this.update(cx, |app, cx| {
                    app.work.setup.held.receive(read);
                    app.refresh_feed();
                    app.follow_setup(cx);
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        }));
    }

    fn cancel_setup(&mut self) {
        let Some((_, thread)) = self.media_scope() else {
            return;
        };
        let thread = thread.to_owned();
        let (reply, _) = async_channel::bounded(1);
        self.ask_feed(Ask::CancelSetup { thread }, reply);
    }

    /// Prepares the workspace of a turn again after that failed or was stopped.
    pub(super) fn retry_preparation(
        &self,
        item: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let run = self.media.rows.get(item)?.run.as_ref()?;
        let setup = &self.work.setup;
        if !setup.retryable.contains(run) || !self.media_scope()?.0.access.operate {
            return None;
        }
        let busy = setup.retrying.contains(run);
        let run = run.clone();
        Some(
            self.text_button("retry-preparation", Some("arrow.clockwise"), "Retry", busy)
                .aria_label(self.local("Retry workspace preparation"))
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.prepare_again(run.clone(), cx);
                    }))
                }),
        )
    }

    fn prepare_again(&mut self, run: String, cx: &mut Context<Self>) {
        crate::phone::selection_tick();
        let Some((_, thread)) = self.media_scope() else {
            return;
        };
        let ask = Ask::Prepare {
            thread: thread.to_owned(),
            run: run.clone(),
        };
        let (reply, answers) = async_channel::bounded(1);
        if !self.ask_feed(ask, reply) || !self.work.setup.retrying.insert(run.clone()) {
            return;
        }
        cx.spawn(async move |this, cx| {
            answers.recv().await.ok();
            this.update(cx, |app, cx| {
                app.work.setup.retrying.remove(&run);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn setup_row(&self, look: &Look, cx: &Context<Self>) -> Div {
        match look {
            Look::Preparing => self.setup_card(None, cx),
            Look::Card(snapshot) => self.setup_card(Some(snapshot), cx),
            Look::Summary(snapshot) => self.setup_summary(snapshot, cx),
        }
    }

    fn setup_card(&self, snapshot: Option<&Arc<Snapshot>>, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let still = self.media.context.is_some();
        let running = snapshot.is_none_or(|snapshot| snapshot.running());
        let failed = snapshot
            .is_some_and(|snapshot| snapshot.phase == Phase::Failed || snapshot.stage_failed());
        let label = match snapshot.map(|snapshot| snapshot.phase) {
            None | Some(Phase::Running) => "Setting up worktree…",
            Some(Phase::Cancelled) => "Worktree setup cancelled",
            Some(Phase::Failed) => "Worktree setup failed",
            Some(Phase::Done) if failed => "Setup script failed",
            Some(Phase::Done) => "Worktree ready",
        };
        let details = snapshot.map(|_| {
            div()
                .id("worktree-setup-details")
                .debug_selector(|| "worktree-setup-details".into())
                .role(gpui::Role::Button)
                .aria_label(self.local("Worktree setup details"))
                .min_h(px(38.5))
                .flex_none()
                .px(px(7.))
                .flex()
                .items_center()
                .gap(px(3.5))
                .children(
                    failed.then(|| crate::icons::feed("exclamationmark.circle", 12., p.danger)),
                )
                .child(
                    small(1.)
                        .text_color(rgb(p.muted))
                        .child(self.local("Details")),
                )
                .child(crate::icons::feed("chevron.right", 10., p.tertiary))
                .on_click(cx.listener(|app, _, window, cx| app.open_setup(window, cx)))
        });
        let head = div()
            .relative()
            .min_h(px(38.5))
            .px(px(3.5))
            .flex()
            .items_center()
            .gap(px(7.))
            .border_b(px(1.))
            .border_color(rgb(p.line))
            .child(self.setup_label(self.local(label), running && !still, failed, 1., cx))
            .children(snapshot.and_then(|x| self.elapsed(x.started, x.ended, 1.)))
            .children(details)
            .when(running && snapshot.is_some(), |d| d.child(self.ticking(cx)));
        let waiting;
        let stages: Vec<_> = match snapshot {
            Some(snapshot) => snapshot.steps().collect(),
            None => {
                waiting = feed::setup::preparing();
                waiting.iter().collect()
            }
        };
        let script = snapshot.and_then(|snapshot| snapshot.script.as_deref());
        div()
            .debug_selector(|| SETUP.into())
            .py(px(3.5))
            .child(head)
            .child(
                div()
                    .pt(px(3.5))
                    .pb(px(7.))
                    .children(stages.into_iter().map(|stage| {
                        self.setup_stage(stage, script, 1., !still, cx)
                            .min_h(px(28.))
                    })),
            )
    }

    fn setup_label(
        &self,
        text: String,
        moving: bool,
        failed: bool,
        s: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let size = (LABEL.0 * s, LABEL.1 * s);
        let label = div()
            .flex_1()
            .min_w_0()
            .text_size(px(size.0))
            .line_height(px(size.1))
            .text_color(rgb(if failed { p.danger } else { p.muted }))
            .font_features(conversation::tabular());
        let line = label.child(div().truncate().child(text.clone()));
        if moving {
            self.glowing(line, text.into(), 0., size, cx)
        } else {
            line
        }
    }

    fn elapsed(&self, started: Option<i64>, ended: Option<i64>, s: f32) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        let time = feed::duration((ended.unwrap_or_else(now_ms) - started?).max(0));
        let text = small(s).text_color(rgb(p.muted));
        Some(text.font_features(conversation::tabular()).child(time))
    }

    fn setup_stage(
        &self,
        stage: &Step,
        script: Option<&str>,
        s: f32,
        moves: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let label = match stage.id.as_str() {
            "fetch" => self.local("Fetch base branch"),
            "checkout" => self.local("Check out files"),
            "submodules" => self.local("Init submodules"),
            "setup-script" => script.map_or_else(|| self.local("Run setup script"), str::to_owned),
            id => id.to_owned(),
        };
        let running = stage.status == Status::Running;
        let (symbol, color, status) = match stage.status {
            Status::Pending => ("circle", p.tertiary, "pending"),
            Status::Running => ("clock", p.tertiary, "running"),
            Status::Done => ("checkmark", p.tertiary, "done"),
            Status::Skipped => ("minus", p.tertiary, "skipped"),
            Status::Failed => ("xmark", p.danger, "failed"),
            Status::Warning => ("exclamationmark.triangle", p.warning, "warning"),
        };
        let detail = match (stage.status, stage.percent) {
            (Status::Pending, _) => None,
            (Status::Skipped, _) => Some(
                stage
                    .detail
                    .clone()
                    .unwrap_or_else(|| self.local("skipped")),
            ),
            (Status::Running, Some(percent)) if stage.id == "checkout" => {
                Some(format!("{percent}%"))
            }
            _ => stage.detail.clone(),
        };
        let spoken = format!("{label}, {}", self.local(status));
        let timed = !matches!(stage.status, Status::Pending | Status::Skipped);
        let failed = stage.status == Status::Failed;
        div()
            .id(SharedString::from(format!("setup-stage-{}", stage.id)))
            .role(gpui::Role::Label)
            .aria_label(spoken)
            .flex()
            .items_center()
            .gap(px(8. * s))
            .when(stage.status == Status::Pending, |d| d.opacity(0.4))
            .child(
                div()
                    .w(px(21. * s))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(if running && moves {
                        self.spinner(15. * s, p.tertiary, cx)
                    } else {
                        crate::icons::feed(symbol, 14. * s, color)
                    }),
            )
            .child(self.setup_label(label, running && moves, failed, s, cx))
            .children(detail.map(|detail| {
                small(s)
                    .max_w(gpui::relative(0.25))
                    .truncate()
                    .text_color(rgb(p.muted))
                    .child(detail)
            }))
            .children(
                timed
                    .then(|| self.elapsed(stage.started, stage.ended, s))
                    .flatten(),
            )
    }

    pub(super) fn setup_chip(&self, cx: &Context<Self>) -> Option<gpui::Stateful<Div>> {
        let script = self.work.setup.held.snapshot.as_ref()?.script.clone();
        let p = self.settings.prefs.appearance.palette();
        let script = script.unwrap_or_else(|| self.local("Setup script"));
        let spoken = self
            .local("Background setup is still running: {scriptName}. Show setup progress.")
            .replace("{scriptName}", &script);
        Some(
            div()
                .id("worktree-setup-chip")
                .debug_selector(|| "worktree-setup-chip".into())
                .role(gpui::Role::Button)
                .aria_label(spoken)
                .min_w_0()
                .max_w(gpui::relative(0.55))
                .rounded_full()
                .border_1()
                .border_color(rgb(p.line))
                .px(px(7.))
                .py(px(3.5))
                .flex()
                .items_center()
                .gap(px(3.5))
                .active(|d| d.opacity(0.7))
                .child(self.spinner(12., p.tertiary, cx))
                .child(
                    small(1.)
                        .truncate()
                        .font_weight(gpui::FontWeight::NORMAL)
                        .child(self.local("Background setup")),
                )
                .on_click(cx.listener(|app, _, window, cx| app.open_setup(window, cx))),
        )
    }

    fn setup_summary(&self, snapshot: &Snapshot, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let label = self.local(match snapshot.phase {
            Phase::Failed => "Worktree setup failed",
            Phase::Cancelled => "Worktree setup cancelled",
            _ => "Worktree ready, setup script failed",
        });
        let spoken = self
            .local("{label}. Show setup details.")
            .replace("{label}", &label);
        div().pb(px(3.5)).child(
            div()
                .id("worktree-setup-summary")
                .debug_selector(|| "worktree-setup-summary".into())
                .role(gpui::Role::Button)
                .aria_label(spoken)
                .min_h(px(28.))
                .px(px(3.5))
                .flex()
                .items_center()
                .gap(px(8.))
                .active(|d| d.opacity(0.7))
                .child(slot(crate::icons::feed("xmark", 14., p.danger)))
                .child(self.setup_label(label, false, true, 1., cx))
                .children(self.elapsed(snapshot.started, snapshot.ended, 1.))
                .child(crate::icons::feed("chevron.right", 10., p.tertiary))
                .on_click(cx.listener(|app, _, window, cx| app.open_setup(window, cx))),
        )
    }

    pub(in crate::app) fn setup_details(&self, s: f32, cx: &Context<Self>) -> Div {
        let Some(snapshot) = &self.work.setup.held.snapshot else {
            return div();
        };
        let prefs = &self.settings.prefs.appearance;
        let (p, mono) = (prefs.palette(), prefs.mono());
        let script = snapshot.script.as_deref();
        let stages = snapshot.steps().map(|stage| {
            let failed = stage.status == Status::Failed;
            let output = stage.id == "setup-script"
                && (failed || stage.status == Status::Running || !stage.tail.is_empty());
            let tail = output.then(|| {
                let (color, line, back) = if failed {
                    (p.danger, p.danger_border, p.danger_bg)
                } else {
                    (p.muted, p.line, p.card_alt)
                };
                let skipped = stage.tail.len().saturating_sub(4);
                let blank = 4_usize.saturating_sub(stage.tail.len());
                let lines = std::iter::repeat_n("\u{a0}", blank)
                    .chain(stage.tail[skipped..].iter().map(String::as_str))
                    .map(|line| if line.is_empty() { "\u{a0}" } else { line });
                div()
                    .id("worktree-setup-output")
                    .debug_selector(|| "worktree-setup-output".into())
                    .role(gpui::Role::Label)
                    .aria_label(self.local("Setup script output"))
                    .ml(px(28. * s))
                    .mb(px(7. * s))
                    .rounded(px(6. * s))
                    .border_1()
                    .border_color(rgb(line))
                    .bg(rgb(back))
                    .px(px(10.5 * s))
                    .py(px(7. * s))
                    .font_family(mono)
                    .text_size(px(12. * s))
                    .line_height(px(17.5 * s))
                    .text_color(rgb(color))
                    .children(lines.map(|line| div().truncate().child(line.to_owned())))
            });
            div()
                .child(
                    self.setup_stage(stage, script, s, true, cx)
                        .min_h(px(38.5 * s)),
                )
                .children(tail)
        });
        let started = feed::latest(&self.media.runs).is_some_and(|run| run.started);
        let cancel = snapshot.running()
            && !started
            && self
                .media_scope()
                .is_some_and(|(env, _)| env.access.operate);
        div()
            .relative()
            .debug_selector(|| "worktree-setup-sheet".into())
            .when(snapshot.running(), |d| d.child(self.ticking(cx)))
            .children(stages)
            .children(
                snapshot
                    .error
                    .clone()
                    .filter(|_| snapshot.phase == Phase::Failed)
                    .map(|error| {
                        media::on_hold(
                            div()
                                .ml(px(28. * s))
                                .mt(px(7. * s))
                                .text_size(px(13. * s))
                                .line_height(px(17. * s))
                                .text_color(rgb(p.danger))
                                .child(error.clone()),
                            move |_, window, _| {
                                artifact::select_text(window, &error);
                            },
                        )
                    }),
            )
            .when(cancel, |d| {
                d.child(
                    div()
                        .mt(px(10.5 * s))
                        .pt(px(3.5 * s))
                        .border_t_1()
                        .border_color(rgb(p.line))
                        .flex()
                        .justify_end()
                        .child(
                            div()
                                .id("cancel-worktree-setup")
                                .debug_selector(|| "cancel-worktree-setup".into())
                                .role(gpui::Role::Button)
                                .aria_label(self.local("Cancel worktree setup"))
                                .min_h(px(44. * s))
                                .px(px(21. * s))
                                .rounded_full()
                                .bg(rgb(p.danger_bg))
                                .flex()
                                .items_center()
                                .text_size(px(16. * s))
                                .line_height(px(23. * s))
                                .font_weight(crate::MEDIUM)
                                .text_color(rgb(p.danger))
                                .active(|d| d.opacity(0.7))
                                .child(self.local("Cancel setup"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.close_context(window, cx);
                                    app.cancel_setup();
                                })),
                        ),
                )
            })
    }
}

fn small(s: f32) -> Div {
    div()
        .flex_none()
        .text_size(px(SMALL.0 * s))
        .line_height(px(SMALL.1 * s))
}
