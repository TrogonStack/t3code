use super::*;
use crate::dictation::{Event, Session};
use gpui::Div;
use std::time::{Duration, Instant};

// Same -60 dB noise floor and square-root curve as mobile's voiceInputMetering.
fn level(amplitude: f32) -> f32 {
    if !amplitude.is_finite() {
        return 0.;
    }
    ((amplitude - 0.001) / 0.999).clamp(0., 1.).sqrt()
}

enum Phase {
    Preparing,
    Recording {
        started: Instant,
        _clock: gpui::Task<()>,
    },
    Transcribing,
}

// Dropping the draft's capture detaches native callbacks and cancels its event listener.
pub(super) struct Capture {
    pub(super) id: u64,
    session: Session,
    levels: [f32; 64],
    phase: Phase,
    _events: gpui::Task<()>,
}

impl Capture {
    /// `slot` finds where the capture with this id is kept, and `land` takes its result.
    pub(super) fn start(
        interval: Duration,
        slot: impl Fn(&mut App, u64) -> Option<&mut Option<Self>> + 'static,
        land: fn(&mut App, Result<String, &'static str>, &mut Window, &mut Context<App>),
        window: &mut Window,
        cx: &mut Context<App>,
    ) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        let (session, events) = Session::start();
        let slot = std::rc::Rc::new(slot);
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let done = matches!(event, Event::Finished(_));
                let result = this.update_in(cx, |app, window, cx| {
                    let Some(capture) = slot(app, id) else {
                        return;
                    };
                    let Some(voice) = capture.as_mut() else {
                        return;
                    };
                    match event {
                        Event::Recording => {
                            let slot = slot.clone();
                            voice.phase = Phase::Recording {
                                started: cx.background_executor().now(),
                                _clock: cx.spawn(async move |this, cx| {
                                    loop {
                                        cx.background_executor().timer(interval).await;
                                        if this
                                            .update(cx, |app, cx| {
                                                if let Some(Some(voice)) = slot(app, id) {
                                                    voice.levels.rotate_left(1);
                                                    voice.levels[63] =
                                                        level(voice.session.amplitude());
                                                    cx.notify();
                                                }
                                            })
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                }),
                            };
                        }
                        Event::Finished(result) => {
                            *capture = None;
                            land(app, result, window, cx);
                        }
                    }
                    cx.notify();
                });
                if done || result.is_err() {
                    break;
                }
            }
        });
        Self {
            id,
            session,
            levels: [0.; 64],
            phase: Phase::Preparing,
            _events: task,
        }
    }

    pub(super) fn recording(&self) -> bool {
        matches!(self.phase, Phase::Recording { .. })
    }

    /// The loudness of the last moments, newest last.
    pub(super) fn levels(&self) -> &[f32] {
        &self.levels
    }

    pub(super) fn finish(&mut self) {
        if self.recording() {
            self.phase = Phase::Transcribing;
            self.session.finish();
        }
    }

    pub(super) fn status(&self, app: &App, cx: &Context<App>) -> String {
        match &self.phase {
            Phase::Preparing => app.local("Preparing voice input"),
            Phase::Recording { started, .. } => {
                let t = cx
                    .background_executor()
                    .now()
                    .duration_since(*started)
                    .as_secs();
                app.local("Recording {time}")
                    .replace("{time}", &format!("{}:{:02}", t / 60, t % 60))
            }
            Phase::Transcribing => app.local("Transcribing"),
        }
    }
}

fn button(id: &'static str, label: String) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .size(px(44.))
        .items_center()
        .justify_center()
}

impl App {
    fn start_draft_voice(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some()
            || self.dictating()
            || self.draft.picking
            || self.composer_blocked()
            || !matches!(self.screen, Screen::New { .. } | Screen::Thread { .. })
        {
            return;
        }
        self.away_voice = None;
        self.voice_error = None;
        self.draft_voice = Some(self.record_draft(window, cx));
        cx.notify();
    }

    pub(super) fn draft_mic(&self, cx: &Context<Self>) -> Div {
        let color = self.settings.prefs.appearance.palette().text;
        let mic = crate::icons::symbol(
            "mic",
            20.,
            false,
            color,
            include_bytes!("../../resources/icons/microphone.svg"),
        );
        let settings = self.voice_error.is_some_and(away_voice::needs_settings);
        let label = self.local(if settings {
            "Open microphone settings"
        } else {
            "Start dictation"
        });
        let busy = self.pending.is_some() || self.dictating();
        div().flex_none().child(
            button("draft-dictate", label)
                .child(mic)
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |app, event, window, cx| {
                        if settings {
                            app.voice_error = None;
                            crate::phone::open_settings();
                            cx.notify();
                        } else {
                            app.start_draft_voice(event, window, cx);
                        }
                    }))
                })
                .when(busy, |d| d.opacity(0.4)),
        )
    }

    pub(super) fn draft_voice_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let capture = self.draft_voice.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let status = capture.status(self, cx);
        let enabled = capture.recording();
        let cancel = button("draft-cancel-dictation", self.local("Cancel dictation"))
            .child(crate::icons::symbol(
                "xmark",
                20.,
                false,
                p.text,
                include_bytes!("../../resources/icons/x.svg"),
            ))
            .on_click(cx.listener(|app, _, _, cx| {
                app.draft_voice = None;
                cx.notify();
            }));
        let finish = button(
            "draft-finish-dictation",
            if enabled {
                self.local("Finish dictation")
            } else {
                status.clone()
            },
        )
        .child(
            div()
                .size(px(30.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(p.accent))
                .child(crate::icons::checkmark(0xffffff)),
        )
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.on_click(cx.listener(|app, _, _, cx| {
                if let Some(capture) = &mut app.draft_voice {
                    capture.finish();
                    cx.notify();
                }
            }))
        });
        Some(
            div()
                .flex()
                .flex_none()
                .w_full()
                .items_center()
                .rounded_full()
                .bg(rgb(p.panel))
                .child(cancel)
                .when(enabled, |d| {
                    d.child(
                        div()
                            .debug_selector(|| "draft-waveform".into())
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .justify_end()
                            .items_center()
                            .gap(px(3.))
                            .children(capture.levels.iter().map(|&sample| {
                                div()
                                    .flex_none()
                                    .rounded_full()
                                    .w(px(2.))
                                    .h(px(2. + sample * 24.))
                                    .bg(rgb(p.text))
                                    .opacity(0.22 + sample * 0.78)
                            })),
                    )
                })
                .child(
                    div()
                        .when(!enabled, |d| d.flex_1())
                        .when(enabled, |d| d.mx(px(6.)).max_w(px(135.)))
                        .min_w_0()
                        .truncate()
                        .text_center()
                        .text_size(px(14.))
                        .text_color(rgb(p.text))
                        .child(status),
                )
                .child(finish),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_matches_mobile_noise_floor_and_clips_peaks() {
        for value in [0., 0.001, f32::NAN, f32::INFINITY] {
            assert_eq!(level(value), 0.);
        }
        assert!((level(0.25075) - 0.5).abs() < 0.001);
        assert_eq!(level(2.), 1.);
    }
    use crate::app::tests::{draw, tap};
    use crate::shell_model::Shell;
    use serde_json::json;

    #[gpui::test]
    fn new_draft_dictation_preserves_input_and_drops_cancelled_sessions(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(1, "https://example.test".into());
            env.status = Status::Connected;
            env.access = Access {
                read: true,
                operate: true,
                epoch: 1,
                ..Default::default()
            };
            let mut shell = Shell::default();
            let project = json!({"id":"a","title":"Example","workspaceRoot":"/example"});
            shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[project],"threads":[]}}));
            env.projects = shell.projects();
            env.models = crate::compose::models(&json!({"providers":[{
                "instanceId":"example","enabled":true,"status":"ready","models":[{"slug":"demo"}]
            }]}));
            app.model = env.models.first().cloned();
            app.environments.push(env);
            app.screen = Screen::New {
                owner: 1,
                project: "a".into(),
            };
            app.reset_input(cx);
            app.input.update(cx, |input, cx| input.reset("Please", cx));
            app
        });
        draw(cx);
        tap(cx, "draft-dictate");
        draw(cx);
        assert!(cx.debug_bounds("draft-waveform").unwrap().size.width > px(80.));
        tap(cx, "draft-cancel-dictation");
        draw(cx);
        assert!(cx.debug_bounds("draft-waveform").is_none());
        view.update(cx, |app, cx| {
            assert_eq!(app.input.read(cx).text(), "Please")
        });
        tap(cx, "draft-dictate");
        draw(cx);
        tap(cx, "draft-finish-dictation");
        draw(cx);
        view.update(cx, |app, cx| {
            assert_eq!(app.input.read(cx).text(), "Please review results")
        });
        tap(cx, "draft-dictate");
        draw(cx);
        view.update(cx, |app, cx| {
            app.draft_voice.as_mut().unwrap().finish();
            app.reset_input(cx);
        });
        draw(cx);
        view.update(cx, |app, cx| {
            assert!(app.draft_voice.is_none());
            assert!(app.input.read(cx).text().is_empty());
        });
        while let Ok((_, command)) = calls.try_recv() {
            assert!(!matches!(command, Command::Send { .. }));
        }
    }
}
