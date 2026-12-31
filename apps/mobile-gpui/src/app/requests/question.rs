use super::*;
use crate::app::{
    draft::attachments::{self, Source},
    popup::Kind,
};
use crate::net::{requests::QuestionChoice, uploads::Picked};
use std::sync::Arc;

const MOST_FILES: usize = 100;
const TALLEST: f32 = 560.;

fn round(id: &'static str, label: String, size: f32, fill: u32) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(size))
        .flex_none()
        .rounded_full()
        .bg(rgb(fill))
        .flex()
        .items_center()
        .justify_center()
}

impl App {
    fn stop_question(&self, p: Palette, cx: &Context<Self>) -> Option<Stateful<Div>> {
        self.stoppable().then(|| {
            let enabled = self.can_stop();
            round("stop-question", self.local("Stop"), 31.5, p.danger_bg)
                .child(icons::stop(16., p.danger))
                .when(!enabled, |d| d.opacity(0.5))
                .when(enabled, |d| {
                    d.on_click(cx.listener(|app, _, window, cx| app.stop_run(window, cx)))
                })
        })
    }

    pub(super) fn question_card(
        &mut self,
        request: &UserInput,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let collapsed = self.requests.collapsed.as_deref() == Some(request.id.as_str());
        let id = request.id.clone();
        let toggle = cx.listener(move |app, _: &gpui::ClickEvent, window, cx| {
            window.blur(cx);
            window.dismiss_virtual_keyboard();
            app.requests.collapsed = (!collapsed).then(|| id.clone());
            cx.notify();
        });
        let title = self.local("User input needed");
        let count = request.questions.len() as i64;
        if collapsed {
            return div()
                .flex()
                .items_center()
                .gap(px(7.))
                .rounded_full()
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.card_alt))
                .py(px(5.25))
                .pl(px(14.))
                .pr(px(5.25))
                .child(
                    div()
                        .id("expand-question")
                        .debug_selector(|| "expand-question".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local_count("Expand user input, {count} questions", count))
                        .aria_expanded(false)
                        .flex_1()
                        .min_w_0()
                        .min_h(px(35.))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .active(|d| d.opacity(0.7))
                        .child(self.eyebrow(title, cx))
                        .child(small(self.local_count("{count} questions", count), p.muted))
                        .child(div().flex_1())
                        .child(icons::feed("chevron.up", 12., p.tertiary))
                        .on_click(toggle),
                )
                .children(self.stop_question(p, cx));
        }
        let key = self.request_key(&request.id);
        let Some((drafts, fields, prompts, previews)) = key
            .as_ref()
            .and_then(|key| self.requests.forms.get(key))
            .map(|form| {
                (
                    form.drafts.clone(),
                    form.fields.clone(),
                    form.prompts.clone(),
                    form.previews.clone(),
                )
            })
        else {
            return div();
        };
        let header = div()
            .flex_none()
            .flex()
            .items_start()
            .gap(px(7.))
            .child(
                div()
                    .id("collapse-question")
                    .debug_selector(|| "collapse-question".into())
                    .role(gpui::Role::Button)
                    .aria_label(self.local("Collapse user input"))
                    .aria_expanded(true)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(8.75))
                            .child(self.eyebrow(title, cx))
                            .child(heading(self.local("Fill in the pending answers"))),
                    )
                    .child(
                        div()
                            .size(px(28.))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(p.subtle_strong))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::feed("chevron.down", 13., p.tertiary)),
                    )
                    .on_click(toggle),
            )
            .children(self.stop_question(p, cx));
        let mut body = div()
            .id("question-scroll")
            .debug_selector(|| "question-scroll".into())
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.75))
            .pb(px(3.5));
        if !request.answerable {
            body = body.child(self.stale_note(p).flex_none());
        }
        let idle = self.requests.sending.is_none() && self.may_answer();
        let enabled = idle && request.answerable;
        for (i, question) in request.questions.iter().enumerate() {
            let draft = drafts.get(&question.id).cloned().unwrap_or_default();
            let mut section = div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(7.))
                .pt(px(3.5))
                .when(!question.header.is_empty(), |d| {
                    d.child(
                        tracked(
                            question.header.to_uppercase(),
                            13.,
                            1.,
                            self.settings.prefs.appearance.font(),
                            cx,
                        )
                        .line_height(px(17.33))
                        .text_color(rgb(p.muted)),
                    )
                });
            if let Some(blocks) = prompts.get(i) {
                section = section.child(transcript::message(
                    blocks,
                    self,
                    &Default::default(),
                    false,
                    width - 30.,
                    cx,
                ));
            }
            for (n, choice) in question.choices.iter().enumerate() {
                let preview = previews
                    .get(&(question.id.clone(), choice.value.clone()))
                    .cloned()
                    .map(|blocks| {
                        div().px(px(12.25)).child(transcript::message(
                            &blocks,
                            self,
                            &Default::default(),
                            false,
                            width - 54.5,
                            cx,
                        ))
                    });
                let selected = question.selected(&draft, &choice.value);
                let (key, asked, value) = (key.clone(), question.clone(), choice.value.clone());
                let row = choice_row(
                    format!("question-{i}-choice-{n}"),
                    question,
                    choice,
                    selected,
                    p,
                )
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |app, _, _, cx| {
                        let Some(form) = key.as_ref().and_then(|k| app.requests.forms.get_mut(k))
                        else {
                            return;
                        };
                        asked.toggle(form.drafts.entry(asked.id.clone()).or_default(), &value);
                        if let Some(field) = form.fields.get(&asked.id) {
                            field.update(cx, |field, cx| field.reset("", cx));
                        }
                        cx.notify();
                    }))
                });
                section = section.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.25))
                        .child(row)
                        .children(preview),
                );
            }
            if question.choices.is_empty() {
                section = section.child(div());
            }
            if question.custom {
                let known = self
                    .composer_env()
                    .is_some_and(|(env, _)| env.info.is_some());
                section = section
                    .children(known.then(|| self.attach_answer(i, question, enabled, cx)))
                    .children(self.answer_files(i, question, &draft, enabled, cx));
            }
            if let Some(field) = fields.get(&question.id) {
                section = section.child(
                    div()
                        .debug_selector(|| format!("question-{i}-custom"))
                        .relative()
                        .min_h(px(54.))
                        .px(px(12.25))
                        .flex()
                        .items_center()
                        .map(|d| match question.initial {
                            Some(_) => d.items_start().py(px(10.5)),
                            None => d.pt(px(4.)),
                        })
                        .rounded(px(14.))
                        .border_1()
                        .border_color(rgb(p.input_border))
                        .bg(rgb(p.card))
                        .text_size(px(16.))
                        .line_height(px(23.))
                        .child(div().flex_1().min_w_0().child(field.clone()))
                        .when(!enabled, |d| d.child(div().absolute().inset_0().occlude())),
                );
            }
            body = body.child(section);
        }
        let answers = request.submission(&drafts);
        let answered = answers.is_some();
        let ready = enabled && answered;
        let submit = {
            let id = request.id.clone();
            action(
                "submit-answers".into(),
                self.local("Submit answers"),
                Tone::Primary,
                ready,
                p,
            )
            .when_some(answers.filter(|_| ready), |button, answers| {
                button.on_click(cx.listener(move |app, _, window, cx| {
                    window.blur(cx);
                    window.dismiss_virtual_keyboard();
                    app.answer(&id, Answer::Submit(answers.clone()), cx);
                }))
            })
        };
        let dismiss = request.dismissible.then(|| {
            let id = request.id.clone();
            action(
                "dismiss-question".into(),
                self.local("Dismiss without answering"),
                Tone::Text,
                idle,
                p,
            )
            .when(idle, |button| {
                button.on_click(
                    cx.listener(move |app, _, _, cx| app.answer(&id, Answer::Dismiss, cx)),
                )
            })
        });
        card(p)
            .debug_selector(|| "question-card".into())
            .flex_shrink(1.)
            .min_h_0()
            .max_h(px(TALLEST))
            .overflow_hidden()
            .child(header)
            .child(body)
            .child(submit)
            .children(dismiss)
            .children(self.failed_note(&request.id, p))
            .children(
                self.requests
                    .unattached
                    .clone()
                    .map(|error| small(error, p.danger)),
            )
            .children(self.blocked_note("This connection cannot submit answers.", p.tertiary))
    }

    fn attach_answer(
        &self,
        i: usize,
        question: &Question,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let id = format!("question-{i}-attach");
        let button = div()
            .id(id.clone())
            .debug_selector(|| id)
            .role(gpui::Role::Button)
            .aria_label(self.local("Add attachment"))
            .size(px(44.))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .child(icons::feed("plus", 20., p.text));
        if !enabled {
            return button.opacity(0.5);
        }
        self.opens_popup(
            button.active(|d| d.opacity(0.7)),
            Kind::Answer(question.id.clone()),
            false,
            cx,
        )
    }

    fn answer_files(
        &self,
        i: usize,
        question: &Question,
        draft: &Draft,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        if draft.files.is_empty() {
            return None;
        }
        let key = self.open_form()?;
        let files = draft.files.iter().enumerate().map(|(n, file)| {
            let (key, id, picked) = (key.clone(), question.id.clone(), file.clone());
            self.removable(
                self.tile(file, format!("question-{i}-file-{n}"), false, cx),
                format!("question-{i}-remove-file-{n}"),
                &file.name,
                cx.listener(move |app, _: &gpui::ClickEvent, _, cx| {
                    if !enabled {
                        return;
                    }
                    if let Some(draft) = app
                        .requests
                        .forms
                        .get_mut(&key)
                        .and_then(|form| form.drafts.get_mut(&id))
                    {
                        draft.files.retain(|file| !Arc::ptr_eq(file, &picked));
                        cx.notify();
                    }
                }),
            )
        });
        Some(tiles::strip(format!("question-{i}-files"), files.collect()))
    }

    pub(in crate::app) fn answer_picks(&self) -> impl Iterator<Item = &Arc<Picked>> {
        let form = self
            .open_form()
            .and_then(|key| self.requests.forms.get(&key));
        form.into_iter()
            .flat_map(|form| form.drafts.values())
            .flat_map(|draft| &draft.files)
    }

    fn open_form(&self) -> Option<Key> {
        let request = self.queue.state.as_ref()?.requests.inputs.first()?;
        self.request_key(&request.id)
    }

    pub(in crate::app) fn pick_answer_files(
        &mut self,
        question: &str,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.open_form().filter(|_| self.may_answer()) else {
            return;
        };
        let limit = self
            .environments
            .iter()
            .find(|env| env.id == key.0)
            .and_then(|env| env.info.as_ref())
            .map_or(0, |info| info.file_limit);
        if self.requests.picking || self.requests.sending.is_some() {
            return;
        }
        let Some(form) = self.requests.forms.get(&key) else {
            return;
        };
        let taken: usize = form.drafts.values().map(|draft| draft.files.len()).sum();
        let slots = MOST_FILES.saturating_sub(taken);
        if slots == 0 {
            self.requests.unattached = Some(self.local("Too many attachments."));
            cx.notify();
            return;
        }
        self.requests.picking = true;
        self.requests.unattached = None;
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        let rx = attachments::picker(window, source, slots, limit, 0);
        let question = question.to_owned();
        cx.spawn(async move |this, cx| {
            let selection = rx.recv().await.ok();
            let _ = this.update(cx, |app, cx| {
                app.requests.picking = false;
                if let Some(selection) = selection
                    && let Some(draft) = app
                        .requests
                        .forms
                        .get_mut(&key)
                        .and_then(|form| form.drafts.get_mut(&question))
                {
                    let error = attachments::append(&mut draft.files, selection, limit);
                    app.requests.unattached = error.map(|error| app.local(error));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn choice_row(
    id: String,
    question: &Question,
    choice: &QuestionChoice,
    selected: bool,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(if question.multiple {
            gpui::Role::CheckBox
        } else {
            gpui::Role::RadioButton
        })
        .aria_label(choice.label.clone())
        .aria_selected(selected)
        .min_h(px(42.33))
        .px(px(12.25))
        .py(px(10.5))
        .flex()
        .flex_col()
        .gap(px(1.75))
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(if selected { p.accent } else { p.line }))
        .bg(if selected {
            tint(p.accent, 0.1)
        } else {
            rgb(p.card)
        })
        .text_size(px(14.))
        .line_height(px(19.33))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(if selected { p.text } else { p.muted }))
                .child(choice.label.clone()),
        )
        .children(choice.description.clone().map(|text| {
            div()
                .line_height(px(20.))
                .text_color(rgb(p.muted))
                .child(text)
        }))
}
