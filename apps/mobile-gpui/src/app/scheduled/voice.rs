use super::*;
use crate::dictation::{Event, Session};
use crate::icons::Icon;
use std::time::{Duration, Instant};

enum Phase {
    Preparing,
    Recording {
        started: Instant,
        _clock: gpui::Task<()>,
    },
    Transcribing,
}

// The draft owns both handles so leaving the editor cancels capture and pending results.
pub(super) struct Dictation {
    session: Session,
    phase: Phase,
    _events: gpui::Task<()>,
}

impl App {
    fn start_dictation(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.scheduled.draft.as_mut() else {
            return;
        };
        if draft.dictation.is_some() || self.scheduled.saving.is_some() || draft.picker.is_some() {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        draft.dictation_error = None;
        let (session, events) = Session::start();
        let prompt = draft.prompt.entity_id();
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let done = matches!(event, Event::Finished(_));
                let result = this.update_in(cx, |app, window, cx| {
                    let Some(draft) = app
                        .scheduled
                        .draft
                        .as_mut()
                        .filter(|d| d.prompt.entity_id() == prompt)
                    else {
                        return;
                    };
                    let Some(voice) = &mut draft.dictation else {
                        return;
                    };
                    match event {
                        Event::Recording => {
                            voice.phase = Phase::Recording {
                                started: cx.background_executor().now(),
                                _clock: cx.spawn(async |this, cx| {
                                    loop {
                                        cx.background_executor()
                                            .timer(Duration::from_secs(1))
                                            .await;
                                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                                            break;
                                        }
                                    }
                                }),
                            };
                        }
                        Event::Finished(result) => {
                            draft.dictation = None;
                            match result {
                                Ok(text) => draft.prompt.update(cx, |input, cx| {
                                    input.insert_dictation(&text, window, cx)
                                }),
                                Err(error) => draft.dictation_error = Some(error),
                            }
                        }
                    }
                    cx.notify();
                });
                if done || result.is_err() {
                    break;
                }
            }
        });
        draft.dictation = Some(Dictation {
            session,
            phase: Phase::Preparing,
            _events: task,
        });
        cx.notify();
    }

    pub(super) fn prompt_field(&self, draft: &Draft, editable: bool, cx: &Context<Self>) -> Div {
        let active = draft.dictation.is_some();
        let enabled = editable && self.scheduled.saving.is_none();
        let prompt = div()
            .debug_selector(|| "edit-scheduled-prompt".into())
            .flex_1()
            .min_w_0()
            .child(draft.prompt.clone())
            .when(active || !enabled, |field| {
                field.child(div().absolute().inset_0().block_mouse_except_scroll())
            });
        let input = div()
            .flex()
            .items_end()
            .child(prompt)
            .when(!active && editable, |row| {
                row.child(
                    control("scheduled-dictate")
                        .aria_label(self.local("Start dictation"))
                        .w(px(44.))
                        .justify_center()
                        .child(Icon::Mic.render().size(px(20.)))
                        .when(enabled, |button| {
                            button.on_click(cx.listener(Self::start_dictation))
                        })
                        .when(!enabled, |button| button.opacity(0.4)),
                )
            });
        column()
            .flex_none()
            .child(input)
            .when_some(draft.dictation_error, |field, message| {
                field.child(caption(message).text_color(rgb(ERROR)).pt_2())
            })
            .when_some(draft.dictation.as_ref(), |field, voice| {
                let status = match &voice.phase {
                    Phase::Preparing => self.local("Preparing voice input"),
                    Phase::Recording { started, .. } => {
                        let t = cx
                            .background_executor()
                            .now()
                            .duration_since(*started)
                            .as_secs();
                        format!("Recording {}:{:02}", t / 60, t % 60)
                    }
                    Phase::Transcribing => self.local("Transcribing"),
                };
                field.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pt_1()
                        .child(
                            control("scheduled-cancel-dictation")
                                .aria_label(self.local("Cancel dictation"))
                                .text_color(rgb(0x5396ff))
                                .child(self.local("Cancel"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(draft) = &mut this.scheduled.draft {
                                        draft.dictation = None;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_center()
                                .text_size(px(14.))
                                .child(status),
                        )
                        .child(
                            control("scheduled-finish-dictation")
                                .aria_label(self.local("Finish dictation"))
                                .w(px(44.))
                                .justify_center()
                                .child(
                                    div()
                                        .size(px(34.))
                                        .rounded_full()
                                        .bg(rgb(BLUE))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(Icon::Check.render()),
                                )
                                .when(!matches!(voice.phase, Phase::Recording { .. }), |button| {
                                    button.opacity(0.4)
                                })
                                .when(matches!(voice.phase, Phase::Recording { .. }), |button| {
                                    button.on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(voice) = this
                                            .scheduled
                                            .draft
                                            .as_mut()
                                            .and_then(|d| d.dictation.as_mut())
                                            && matches!(voice.phase, Phase::Recording { .. })
                                        {
                                            voice.phase = Phase::Transcribing;
                                            voice.session.finish();
                                            cx.notify();
                                        }
                                    }))
                                }),
                        ),
                )
            })
    }
}
