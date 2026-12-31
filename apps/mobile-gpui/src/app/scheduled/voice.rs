use super::*;
use crate::app::draft_voice::Capture;
use crate::icons::Icon;

pub(super) type Dictation = Capture;

impl App {
    fn start_dictation(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.scheduled.draft.as_mut() else {
            return;
        };
        if draft.dictation.is_some()
            || self
                .away_voice
                .as_ref()
                .is_some_and(|away| away.capture.is_some())
            || self.scheduled.saving.is_some()
            || draft.picker.is_some()
        {
            return;
        }
        draft.dictation_error = None;
        let prompt = draft.prompt.entity_id();
        draft.dictation = Some(Capture::start(
            std::time::Duration::from_secs(1),
            move |app, _| {
                app.scheduled
                    .draft
                    .as_mut()
                    .filter(|draft| draft.prompt.entity_id() == prompt)
                    .map(|draft| &mut draft.dictation)
            },
            |app, result, window, cx| {
                let Some(draft) = &mut app.scheduled.draft else {
                    return;
                };
                match result {
                    Ok(text) => draft
                        .prompt
                        .clone()
                        .update(cx, |field, cx| field.insert_dictation(&text, window, cx)),
                    Err(error) => draft.dictation_error = Some(error),
                }
            },
            window,
            cx,
        ));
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
                let status = voice.status(self, cx);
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
                                .when(!voice.recording(), |button| button.opacity(0.4))
                                .when(voice.recording(), |button| {
                                    button.on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(voice) = this
                                            .scheduled
                                            .draft
                                            .as_mut()
                                            .and_then(|d| d.dictation.as_mut())
                                            && voice.recording()
                                        {
                                            voice.finish();
                                            cx.notify();
                                        }
                                    }))
                                }),
                        ),
                )
            })
    }
}
