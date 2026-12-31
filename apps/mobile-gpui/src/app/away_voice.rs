//! Dictation that goes on after its draft leaves the screen.

use super::draft_voice::Capture;
use super::*;
use crate::icons;
use crate::outbox::{Slot, Snapshot};
use gpui::{AnimationExt as _, Div, Stateful};
use std::time::Duration;

const NO_SPEECH: &str = "No speech was detected. Speak again and retry dictation.";
const NOT_SAVED: &str = "Could not save the draft on this device.";

pub(super) fn needs_settings(error: &'static str) -> bool {
    matches!(
        error,
        "Allow microphone access in Settings to dictate."
            | "Allow speech recognition in Settings to dictate."
    )
}

#[derive(Clone, PartialEq)]
enum Home {
    Thread(Owner, String),
    New(Owner, String, Slot),
}

/// A capture, or the error it ended with, kept while its draft is off screen.
pub(super) struct Away {
    home: Home,
    title: Option<String>,
    slot: Option<Slot>,
    pub(super) capture: Option<Capture>,
    error: Option<&'static str>,
}

impl Away {
    fn owner(&self) -> Owner {
        match &self.home {
            Home::Thread(owner, _) | Home::New(owner, ..) => *owner,
        }
    }
}

fn round(id: &'static str, label: String) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .size(px(30.))
        .items_center()
        .justify_center()
}

impl App {
    pub(super) fn dictating(&self) -> bool {
        self.draft_voice.is_some()
            || self
                .away_voice
                .as_ref()
                .is_some_and(|away| away.capture.is_some())
    }

    /// Records for the open draft, and keeps recording for it once it is off screen.
    pub(super) fn record_draft(&self, window: &mut Window, cx: &mut Context<Self>) -> Capture {
        Capture::start(
            Duration::from_millis(80),
            |app, id| {
                [
                    Some(&mut app.draft_voice),
                    app.away_voice.as_mut().map(|away| &mut away.capture),
                ]
                .into_iter()
                .flatten()
                .find(|slot| slot.as_ref().is_some_and(|capture| capture.id == id))
            },
            |app, result, window, cx| {
                let away = app
                    .away_voice
                    .as_ref()
                    .is_some_and(|away| away.capture.is_none() && away.error.is_none());
                let result = match result {
                    Ok(text) if away => app.land_away(&text),
                    Ok(text) => {
                        app.input
                            .update(cx, |input, cx| input.insert_dictation(&text, window, cx));
                        Ok(())
                    }
                    Err(error) => Err(error),
                };
                match (result, away) {
                    (Ok(()), true) => app.away_voice = None,
                    (Ok(()), false) => {}
                    (Err(error), true) => {
                        if let Some(away) = &mut app.away_voice {
                            away.error = Some(error);
                        }
                    }
                    (Err(error), false) => app.voice_error = Some(error),
                }
                if result == Err(NO_SPEECH) {
                    app.forget_silence(cx);
                }
            },
            window,
            cx,
        )
    }

    /// The note that nothing was heard needs no answer, so it leaves on its own.
    fn forget_silence(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2500))
                .await;
            this.update(cx, |app, cx| {
                app.voice_error.take_if(|error| *error == NO_SPEECH);
                app.away_voice
                    .take_if(|away| away.capture.is_none() && away.error == Some(NO_SPEECH));
                cx.notify();
            })
        })
        .detach();
    }

    /// Adds the transcript to the draft it was spoken for, which is not open.
    fn land_away(&mut self, transcript: &str) -> Result<(), &'static str> {
        let Some(away) = &self.away_voice else {
            return Ok(());
        };
        let append = |text: &mut String| {
            let end = text.len();
            if let Some(spoken) = crate::input::spaced_dictation(text, &(end..end), transcript) {
                text.push_str(&spoken);
            }
        };
        if let Home::Thread(owner, id) = &away.home {
            let key = (*owner, id.clone());
            if away.slot.is_none() || self.replies.contains_key(&key) {
                append(&mut self.replies.entry(key).or_default().text);
                return Ok(());
            }
        }
        let Some(slot) = &away.slot else {
            return Err(NOT_SAVED);
        };
        let mut snapshot = match slot.restore() {
            Ok(Some(saved)) if saved.ticket.is_some() => return Err(NOT_SAVED),
            Ok(Some(saved)) => saved.draft,
            Ok(None) => Snapshot {
                text: String::new(),
                options: Default::default(),
                model: None,
                files: Vec::new(),
            },
            Err(_) => return Err(NOT_SAVED),
        };
        append(&mut snapshot.text);
        slot.save(snapshot, false).map(drop).map_err(|_| NOT_SAVED)
    }

    fn voice_home(&self) -> Option<Home> {
        match &self.screen {
            Screen::Thread { owner, id, .. } => Some(Home::Thread(*owner, id.clone())),
            Screen::New { owner, project } => {
                Some(Home::New(*owner, project.clone(), self.active_slot()?))
            }
            _ => None,
        }
    }

    /// Call before the open draft leaves the screen, once it is saved.
    pub(super) fn leave_voice(&mut self, cx: &mut Context<Self>) {
        let capture = self.draft_voice.take();
        let error = self.voice_error.take();
        if capture.is_none() && error.is_none() {
            return;
        }
        // A new thread without a place on this device has nowhere to put the transcript.
        let Some(home) = self.voice_home() else {
            return;
        };
        self.away_voice = Some(Away {
            title: match &self.screen {
                Screen::Thread { title, .. } => Some(title.clone()),
                _ => None,
            },
            slot: match &home {
                Home::Thread(..) => self.draft.reply_slot().cloned(),
                Home::New(_, _, slot) => Some(slot.clone()),
            },
            home,
            capture,
            error,
        });
        cx.notify();
    }

    /// Call after a draft is back on screen.
    pub(super) fn return_voice(&mut self) {
        let home = self.voice_home();
        if let Some(away) = self
            .away_voice
            .take_if(|away| Some(&away.home) == home.as_ref())
        {
            self.draft_voice = away.capture;
            self.voice_error = away.error;
        }
    }

    pub(super) fn forget_away_voice(&mut self, owner: Owner) {
        self.away_voice.take_if(|away| away.owner() == owner);
    }

    fn open_dictated_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(away) = &self.away_voice else {
            while self.pop_files(window, cx) {}
            self.review.closed();
            cx.notify();
            return;
        };
        let title = away.title.clone().unwrap_or_default();
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        match away.home.clone() {
            Home::Thread(owner, id) => self.open(owner, id, title, cx),
            Home::New(owner, project, slot) => {
                self.begin_selected_thread(owner, project, Some(slot), cx)
            }
        }
    }

    fn cancel_dictation(&mut self, cx: &mut Context<Self>) {
        if self.away_voice.take().is_none() {
            self.draft_voice = None;
            self.voice_error = None;
        }
        cx.notify();
    }

    fn retry_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictating() {
            return;
        }
        let capture = self.record_draft(window, cx);
        if let Some(away) = &mut self.away_voice {
            away.error = None;
            away.capture = Some(capture);
        } else {
            self.voice_error = None;
            self.draft_voice = Some(capture);
        }
        cx.notify();
    }

    fn voice_error_text(&self, error: &'static str) -> String {
        self.local(if error == NO_SPEECH {
            "No speech was detected."
        } else {
            error
        })
    }

    /// Why the last dictation into the open draft ended.
    pub(super) fn voice_error_row(&self, cx: &Context<Self>) -> Option<Div> {
        let error = self.voice_error?;
        let p = self.settings.prefs.appearance.palette();
        let silent = error == NO_SPEECH;
        Some(
            div()
                .debug_selector(|| "draft-voice-error".into())
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(14.))
                .py(px(10.5))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .text_color(rgb(if silent { p.muted } else { p.danger }))
                        .child(self.voice_error_text(error)),
                )
                .when(!silent, |d| {
                    d.child(
                        round(
                            "dismiss-voice-error",
                            self.local("Dismiss voice input error"),
                        )
                        .size(px(24.5))
                        .child(icons::feed("xmark", 12., p.muted))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.voice_error = None;
                            cx.notify();
                        })),
                    )
                }),
        )
    }

    /// Dictation controls for every screen that does not show the draft.
    pub(super) fn away_voice_pill(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (capture, error, title) = match &self.away_voice {
            Some(away) => (away.capture.as_ref(), away.error, away.title.clone()),
            None if matches!(self.face(), Screen::New { .. } | Screen::Thread { .. }) => {
                return None;
            }
            None => (
                self.draft_voice.as_ref(),
                self.voice_error,
                match &self.screen {
                    Screen::Thread { title, .. } => Some(title.clone()),
                    _ => None,
                },
            ),
        };
        if capture.is_none() && error.is_none() {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let safe = motion::safe_area(window, cx);
        let bottom = safe.bottom.max(px(12.)) + px(64.);
        let border = rgb(if p.light { 0xe4e4e7 } else { 0x191919 });
        let shadow = vec![gpui::BoxShadow {
            color: appearance::tint(0, 0.1).into(),
            offset: gpui::point(px(0.), px(4.)),
            blur_radius: px(6.),
            spread_radius: px(-1.),
            inset: false,
        }];
        if let Some(error) = error.filter(|error| *error == NO_SPEECH) {
            return Some(
                gpui::deferred(
                    div()
                        .absolute()
                        .left(px(14.))
                        .right(px(14.))
                        .bottom(bottom)
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .debug_selector(|| "away-voice-silent".into())
                                .rounded(px(24.))
                                .border_1()
                                .border_color(border)
                                .bg(rgb(p.card))
                                .shadow(shadow)
                                .px(px(14.))
                                .py(px(10.5))
                                .text_size(px(14.))
                                .line_height(px(19.))
                                .text_color(rgb(p.muted))
                                .child(self.voice_error_text(error)),
                        ),
                )
                .with_priority(20)
                .into_any_element(),
            );
        }
        let label = title
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| self.local("Draft"));
        let pill = div()
            .debug_selector(|| "away-voice".into())
            .absolute()
            .right(safe.right)
            .bottom(bottom)
            .h(px(36.))
            .flex()
            .items_center()
            .gap(px(3.5))
            .pl(px(3.5))
            .pr(px(5.25))
            .rounded_l_full()
            .border_1()
            .border_r_0()
            .border_color(border)
            .bg(rgb(p.card))
            .shadow(shadow)
            .occlude()
            .child(
                round(
                    "away-voice-cancel",
                    self.local(if error.is_some() {
                        "Dismiss voice input error"
                    } else {
                        "Cancel dictation"
                    }),
                )
                .child(icons::feed("xmark", 13., p.muted))
                .on_click(cx.listener(|app, _, _, cx| app.cancel_dictation(cx))),
            );
        let pill = match (error, capture) {
            (Some(error), _) => {
                let settings = needs_settings(error);
                let text = self.voice_error_text(error);
                let width =
                    (window.viewport_size().width - safe.left - safe.right - px(32.)).min(px(280.));
                pill.w(width)
                    .child(
                        div()
                            .id("away-voice-error")
                            .debug_selector(|| "away-voice-error".into())
                            .role(gpui::Role::Button)
                            .aria_label(text.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(30.))
                            .text_color(rgb(p.danger))
                            .child(text)
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.open_dictated_draft(window, cx)
                            })),
                    )
                    .child(
                        round(
                            "away-voice-retry",
                            self.local(if settings {
                                "Open microphone settings"
                            } else {
                                "Retry dictation"
                            }),
                        )
                        .child(icons::symbol(
                            "mic",
                            16.,
                            false,
                            p.text,
                            include_bytes!("../../resources/icons/microphone.svg"),
                        ))
                        .on_click(cx.listener(
                            move |app, _, window, cx| {
                                if settings {
                                    app.cancel_dictation(cx);
                                    crate::phone::open_settings();
                                } else {
                                    app.retry_dictation(window, cx);
                                }
                            },
                        )),
                    )
            }
            (None, Some(capture)) => pill
                .child(
                    div()
                        .id("away-voice-open")
                        .debug_selector(|| "away-voice-open".into())
                        .role(gpui::Role::Button)
                        .aria_label(label)
                        .h(px(30.))
                        .px(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(1.75))
                        .children(capture.levels()[56..].iter().map(|&level| {
                            div()
                                .flex_none()
                                .rounded_full()
                                .w(px(2.))
                                .h(px(2. + level * 12.))
                                .bg(rgb(p.text))
                                .opacity(0.22 + level * 0.78)
                        }))
                        .on_click(
                            cx.listener(|app, _, window, cx| app.open_dictated_draft(window, cx)),
                        ),
                )
                .child(if capture.recording() {
                    round("away-voice-stop", self.local("Stop voice input"))
                        .child(icons::feed("stop.fill", 14., p.text))
                        .on_click(cx.listener(|app, _, _, cx| {
                            let capture = match &mut app.away_voice {
                                Some(away) => &mut away.capture,
                                None => &mut app.draft_voice,
                            };
                            if let Some(capture) = capture {
                                capture.finish();
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                } else {
                    div()
                        .id("away-voice-busy")
                        .role(gpui::Role::Status)
                        .aria_label(capture.status(self, cx))
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(self.spinner(18., p.muted, cx))
                        .into_any_element()
                }),
            (None, None) => pill,
        };
        let pill = if motion::reduce_motion(cx) {
            pill.into_any_element()
        } else {
            pill.with_animation(
                "away-voice-in",
                gpui::Animation::new(Duration::from_millis(180)),
                |pill, shown| pill.opacity(shown),
            )
            .into_any_element()
        };
        Some(gpui::deferred(pill).with_priority(20).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use serde_json::json;

    #[gpui::test]
    fn dictation_lands_in_the_draft_it_was_spoken_for(cx: &mut gpui::TestAppContext) {
        let (commands, _calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            let mut shell = crate::shell_model::Shell::default();
            let project = json!({"id":"p","title":"Example","workspaceRoot":"/project"});
            shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[project],"threads":[]}}));
            let mut env = Environment::new(1, "https://example.test".into());
            env.status = Status::Connected;
            env.access = Access {
                read: true,
                operate: true,
                epoch: 1,
                ..Default::default()
            };
            env.projects = shell.projects();
            for id in ["a", "b"] {
                env.rows.push(ThreadRow {
                    id: id.into(),
                    project_id: "p".into(),
                    writable: true,
                    ..Default::default()
                });
            }
            app.environments.push(env);
            app.open(1, "a".into(), "First".into(), cx);
            app.apply(1, Update::Transcript("a".into(), vec![]), cx);
            app.input.update(cx, |input, cx| input.reset("Please", cx));
            app
        });
        draw(cx);
        tap(cx, "draft-dictate");
        view.update(cx, |app, cx| app.open(1, "b".into(), "Second".into(), cx));
        draw(cx);
        tap(cx, "away-voice-stop");
        draw(cx);
        view.update(cx, |app, cx| {
            assert!(app.away_voice.is_none());
            assert_eq!(app.input.read(cx).text(), "");
            app.open(1, "a".into(), "First".into(), cx);
            assert_eq!(app.input.read(cx).text(), "Please review results");
            app.apply(1, Update::Transcript("a".into(), vec![]), cx);
        });
        draw(cx);
        tap(cx, "draft-dictate");
        view.update(cx, |app, cx| {
            app.open(1, "b".into(), "Second".into(), cx);
            assert!(app.dictating() && app.draft_voice.is_none());
        });
        draw(cx);
        tap(cx, "away-voice-open");
        view.update(cx, |app, _| assert!(app.draft_voice.is_some()));
    }
}
