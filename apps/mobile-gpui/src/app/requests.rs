use super::*;
use crate::app::appearance::{Palette, tint};
use crate::icons::{self, Chevron};
use crate::net::{
    queue::{Action, Request},
    requests::{Answer, Approval, Draft, FullAccess, Question, UserInput, Visible, approval_text},
};
use gpui::{Div, ScrollHandle, Stateful};
use std::{collections::HashMap, rc::Rc};

type Key = (Owner, String, String);

#[derive(Default)]
pub(super) struct State {
    forms: HashMap<Key, Form>,
    details: HashMap<String, Detail>,
    sending: Option<Key>,
    failed: Option<String>,
    collapsed: Option<String>,
    why: Option<String>,
}

struct Form {
    drafts: HashMap<String, Draft>,
    fields: HashMap<String, Entity<TextInput>>,
    prompts: Vec<Rc<[transcript::Block]>>,
    previews: HashMap<(String, String), Rc<[transcript::Block]>>,
}

struct Detail {
    source: String,
    start: Visible,
    ending: Option<(usize, Visible)>,
    scroll: ScrollHandle,
}

impl State {
    pub(super) fn reopened(&mut self) {
        self.details.clear();
        self.sending = None;
        self.failed = None;
        self.collapsed = None;
        self.why = None;
    }

    pub(super) fn disconnected(&mut self) {
        self.sending = None;
    }

    pub(super) fn forget(&mut self, owner: Owner) {
        self.forms.retain(|(machine, ..), _| *machine != owner);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Primary,
    Secondary,
    Danger,
    Text,
}

fn action(id: String, title: String, tone: Tone, enabled: bool, p: Palette) -> Stateful<Div> {
    let button = div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Button)
        .aria_label(title.clone())
        .flex_none()
        .w_full()
        .min_h(px(44.))
        .px(px(21.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_center()
        .text_size(px(16.))
        .font_weight(crate::MEDIUM)
        .child(title);
    if tone == Tone::Text {
        return button.text_color(rgb(if enabled { p.accent } else { p.muted }));
    }
    if !enabled {
        return button.bg(rgb(p.panel)).text_color(rgb(p.muted));
    }
    match tone {
        Tone::Primary => button.bg(rgb(p.accent)).text_color(rgb(p.on_accent())),
        Tone::Danger => button.bg(tint(p.danger, 0.14)).text_color(rgb(p.danger)),
        _ => button.bg(rgb(p.panel)).text_color(rgb(p.text)),
    }
}

fn card(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .min_w_0()
        .gap(px(8.75))
        .p(px(14.))
        .rounded(px(20.))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.card))
        .text_color(rgb(p.text))
}

fn eyebrow(label: String, p: Palette) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(p.muted))
        .child(label.to_uppercase())
}

fn heading(label: String) -> Div {
    div()
        .text_size(px(18.))
        .line_height(px(23.))
        .font_weight(FontWeight::BOLD)
        .child(label)
}

fn small(label: String, color: u32) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(17.))
        .text_color(rgb(color))
        .child(label)
}

fn shown(text: &Visible, p: Palette) -> gpui::StyledText {
    gpui::StyledText::new(text.text.clone()).with_highlights(text.named.iter().map(|range| {
        (
            range.clone(),
            gpui::HighlightStyle {
                color: Some(rgb(p.warning).into()),
                ..Default::default()
            },
        )
    }))
}

impl App {
    fn request_key(&self, request: &str) -> Option<Key> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        Some((*owner, id.clone(), request.into()))
    }

    pub(super) fn sync_requests(&mut self, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let (owner, thread) = (*owner, id.clone());
        let Some(state) = self.queue.state.clone() else {
            return;
        };
        let asked = &state.requests;
        self.requests.forms.retain(|(machine, open, request), _| {
            *machine != owner || *open != thread || asked.inputs.iter().any(|r| r.id == *request)
        });
        self.requests
            .details
            .retain(|request, _| asked.approvals.iter().any(|r| r.id == *request));
        for approval in &asked.approvals {
            let source = approval.detail.clone().unwrap_or_default();
            if self
                .requests
                .details
                .get(&approval.id)
                .is_some_and(|detail| detail.source == source)
            {
                continue;
            }
            let (start, ending) = approval_text(&source);
            let scroll = ScrollHandle::new();
            scroll.scroll_to_bottom();
            self.requests.details.insert(
                approval.id.clone(),
                Detail {
                    source,
                    start,
                    ending,
                    scroll,
                },
            );
        }
        for request in &asked.inputs {
            let key = (owner, thread.clone(), request.id.clone());
            if !self.requests.forms.contains_key(&key) {
                let form = self.request_form(&key, request, cx);
                self.requests.forms.insert(key, form);
            }
        }
        let prompt = self.reply_prompt();
        self.input
            .update(cx, |field, cx| field.set_placeholder(&prompt, cx));
    }

    pub(super) fn reply_prompt(&self) -> String {
        self.local(match self.approvals().first() {
            Some(request) if request.feedback => "Send feedback to decline this request",
            Some(_) => "Send a message to decline and redirect the agent",
            None => "Ask anything",
        })
    }

    fn request_form(&self, key: &Key, request: &UserInput, cx: &mut Context<Self>) -> Form {
        let prompt = self.local("Or type a custom answer");
        let mut form = Form {
            drafts: HashMap::new(),
            fields: HashMap::new(),
            prompts: vec![],
            previews: HashMap::new(),
        };
        for question in &request.questions {
            let draft = question.seed();
            form.prompts.push(transcript::blocks(&question.text));
            for choice in &question.choices {
                if let Some(preview) = &choice.preview {
                    form.previews.insert(
                        (question.id.clone(), choice.value.clone()),
                        transcript::blocks(preview),
                    );
                }
            }
            if question.custom {
                let initial = draft.custom.clone().unwrap_or_default();
                let field = cx.new(|cx| {
                    TextInput::new(&prompt, &initial, cx)
                        .multiline(px(23.), px(138.))
                        .inline()
                });
                let (key, asked) = (key.clone(), question.clone());
                cx.subscribe(&field, move |app, field, _: &Edited, cx| {
                    let text = field.read(cx).text();
                    if let Some(form) = app.requests.forms.get_mut(&key) {
                        asked.write(form.drafts.entry(asked.id.clone()).or_default(), text);
                        cx.notify();
                    }
                })
                .detach();
                form.fields.insert(question.id.clone(), field);
            }
            form.drafts.insert(question.id.clone(), draft);
        }
        form
    }

    pub(super) fn approvals(&self) -> &[Approval] {
        self.queue
            .state
            .as_ref()
            .map_or(&[], |state| &state.requests.approvals)
    }

    /// The question that takes the place of the message box until it is answered or dismissed.
    pub(super) fn asks_question(&self) -> bool {
        self.queue
            .state
            .as_ref()
            .is_some_and(|state| !state.requests.inputs.is_empty())
    }

    fn may_answer(&self) -> bool {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return false;
        };
        self.environments.iter().any(|env| {
            env.id == *owner
                && env.status == Status::Connected
                && env.access.read
                && env.access.operate
                && env.rows.iter().any(|row| row.id == *id && row.writable)
        })
    }

    fn post_answer(
        &mut self,
        request: &str,
        answer: Answer,
    ) -> Option<async_channel::Receiver<bool>> {
        if self.requests.sending.is_some() || !self.may_answer() {
            return None;
        }
        let key = self.request_key(request)?;
        let env = self.environments.iter().find(|env| env.id == key.0)?;
        let (reply, rx) = async_channel::bounded(1);
        let command = Command::Queue(Request {
            epoch: env.access.epoch,
            thread: key.1.clone(),
            state: self.queue.state.clone()?,
            action: Action::Answer(request.into(), answer),
            reply,
        });
        self.commands.try_send((key.0, command)).ok()?;
        self.requests.failed = None;
        self.requests.sending = Some(key);
        Some(rx)
    }

    fn answered(&mut self, key: &Key, success: bool) {
        if self.requests.sending.as_ref() != Some(key) {
            return;
        }
        self.requests.sending = None;
        if success {
            self.requests.forms.remove(key);
        } else {
            self.requests.failed = Some(key.2.clone());
        }
    }

    fn answer(&mut self, request: &str, answer: Answer, cx: &mut Context<Self>) {
        let Some(rx) = self.post_answer(request, answer) else {
            return;
        };
        let Some(key) = self.request_key(request) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let success = rx.recv().await == Ok(true);
            let _ = this.update(cx, |app, cx| {
                app.answered(&key, success);
                app.sync_requests(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A message sent while an approval waits declines it. Providers that accept feedback
    /// receive the text with the decision, the others receive it as the next message.
    pub(super) fn decline_with_message(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(first) = self.approvals().first().cloned() else {
            return false;
        };
        let live: Vec<_> = self
            .approvals()
            .iter()
            .filter(|request| request.live)
            .map(|request| request.id.clone())
            .collect();
        if live.is_empty() {
            return false;
        }
        let text = self.input.read(cx).text();
        if self.requests.sending.is_some()
            || !self.may_answer()
            || (text.trim().is_empty() && self.draft.attachments.is_empty())
        {
            return true;
        }
        let editor = self.input.entity_id();
        if first.feedback {
            if !self.draft.attachments.is_empty() || !self.reply_context(&text).is_empty() {
                self.send_error = Some(
                    self.local("Send approval feedback without attachments or added context."),
                );
                cx.notify();
                return true;
            }
            let answer = Answer::Decide {
                decision: "decline".into(),
                feedback: Some(text.trim().into()),
            };
            let Some(rx) = self.post_answer(&first.id, answer) else {
                return true;
            };
            let key = self.request_key(&first.id);
            cx.spawn_in(window, async move |this, cx| {
                let success = rx.recv().await == Ok(true);
                let _ = this.update_in(cx, |app, window, cx| {
                    if let Some(key) = &key {
                        app.answered(key, success);
                    }
                    if success
                        && app.input.entity_id() == editor
                        && app.input.read(cx).text() == text
                    {
                        app.input.update(cx, |field, cx| field.clear(window, cx));
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return true;
        }
        cx.spawn_in(window, async move |this, cx| {
            for id in &live {
                let Ok(Some((key, rx))) = this.update(cx, |app, cx| {
                    if app.input.entity_id() != editor
                        || app
                            .approvals()
                            .iter()
                            .any(|r| r.live && !live.contains(&r.id))
                    {
                        return None;
                    }
                    let decline = Answer::Decide {
                        decision: "decline".into(),
                        feedback: None,
                    };
                    cx.notify();
                    Some((app.request_key(id)?, app.post_answer(id, decline)?))
                }) else {
                    return;
                };
                let success = rx.recv().await == Ok(true);
                let _ = this.update(cx, |app, cx| {
                    app.answered(&key, success);
                    cx.notify();
                });
                if !success {
                    return;
                }
            }
            let _ = this.update_in(cx, |app, window, cx| {
                if app.input.entity_id() == editor
                    && !app
                        .approvals()
                        .iter()
                        .any(|r| r.live && !live.contains(&r.id))
                {
                    let queue = app.must_queue();
                    app.deliver(queue, window, cx);
                }
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(super) fn request_cards(
        &mut self,
        width: f32,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some(state) = self.queue.state.clone() else {
            return vec![];
        };
        let mut cards = vec![];
        if let Some(request) = state.requests.approvals.first() {
            cards.push(self.approval_card(request, cx).into_any_element());
        }
        if let Some(request) = state.requests.inputs.first() {
            cards.push(self.question_card(request, width, cx).into_any_element());
        }
        if state.requests.elsewhere {
            let p = self.settings.prefs.appearance.palette();
            cards.push(
                card(p)
                    .debug_selector(|| "request-elsewhere".into())
                    .child(heading(self.local("Continue on another device")))
                    .child(small(
                        self.local("The agent needs an answer this app cannot give yet. Open this thread in the web or desktop app."),
                        p.muted,
                    ))
                    .into_any_element(),
            );
        }
        cards
    }

    fn blocked_note(&self, copy: &str, p: Palette) -> Option<Div> {
        if self.may_answer() {
            return None;
        }
        let Screen::Thread { owner, .. } = &self.screen else {
            return None;
        };
        let online = self
            .environments
            .iter()
            .any(|env| env.id == *owner && env.status == Status::Connected);
        Some(small(
            self.local(if online { copy } else { "Environment offline" }),
            p.muted,
        ))
    }

    fn failed_note(&self, request: &str, p: Palette) -> Option<Div> {
        (self.requests.failed.as_deref() == Some(request)).then(|| {
            small(
                self.local("Could not send the answer. Check the thread before retrying."),
                p.danger,
            )
            .debug_selector(|| "answer-failed".into())
        })
    }

    fn approval_card(&self, request: &Approval, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mono = self.settings.prefs.appearance.mono();
        let mut body = card(p)
            .debug_selector(|| "approval-card".into())
            .child(eyebrow(self.local("Approval needed"), p))
            .child(heading(if request.hooks.is_some() {
                self.local("Run this repository's push hooks?")
            } else {
                request.title.clone()
            }));
        if let Some(hooks) = &request.hooks {
            let field = |label: &str, value: String| {
                div()
                    .flex()
                    .flex_col()
                    .child(small(self.local(label), p.muted))
                    .child(
                        div()
                            .font_family(mono)
                            .text_size(px(14.))
                            .line_height(px(19.))
                            .child(value),
                    )
            };
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(field("Branch", hooks.branch.clone()))
                    .children(
                        hooks
                            .files
                            .iter()
                            .map(|file| field("Hook file", file.clone())),
                    )
                    .children(hooks.commands.iter().map(|(name, command)| {
                        field("Configured hook", format!("{name}  {command}"))
                    })),
            );
        } else if let Some(detail) = self
            .requests
            .details
            .get(&request.id)
            .filter(|detail| !detail.source.is_empty())
        {
            let scrolled = |id: &'static str, text: &Visible| {
                div()
                    .id(id)
                    .max_h(px(140.))
                    .overflow_y_scroll()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(rgb(p.muted))
                    .child(shown(text, p))
            };
            body = body.child(scrolled("approval-detail", &detail.start));
            if let Some((hidden, ending)) = &detail.ending {
                body = body
                    .child(small(
                        self.local(
                            "… {count} characters in the middle are not shown. The text ends with:",
                        )
                        .replace("{count}", &hidden.to_string()),
                        p.warning,
                    ))
                    .child(scrolled("approval-ending", ending).track_scroll(&detail.scroll));
            }
        }
        if let Some(reason) = &request.reason {
            body = body.child(small(reason.clone(), p.warning));
        }
        if let Some(kind) = request.full_access {
            let open = self.requests.why.as_deref() == Some(request.id.as_str());
            let id = request.id.clone();
            body = body.child(
                small(self.local("Why am I being asked this?"), p.muted)
                    .id("approval-why")
                    .debug_selector(|| "approval-why".into())
                    .role(gpui::Role::Button)
                    .aria_expanded(open)
                    .font_weight(FontWeight::BOLD)
                    .underline()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.requests.why = (!open).then(|| id.clone());
                        cx.notify();
                    })),
            );
            if open {
                body = body.child(small(self.local(match kind {
                    FullAccess::AskRule => "Full access skips approvals, but an ask rule in the agent's own settings matches this action, so it still asks. Remove or narrow that rule to stop these prompts.",
                    FullAccess::ProviderCheck => "Full access skips approvals, but the agent still stops for a few safety checks of its own that no setting can skip, such as a delete whose path it can't verify. T3 Code can't turn these off, so check the request and approve it if it's what you expect.",
                }), p.muted));
            }
        }
        if !request.live {
            body = body.child(
                small(
                    self.local("The provider process for this request is no longer available. Interrupt or restart the run to continue."),
                    p.muted,
                )
                .text_size(px(14.))
                .line_height(px(20.)),
            );
        }
        let defaults = [
            ("accept", "Allow once"),
            ("acceptForSession", "Allow session"),
            ("decline", "Decline"),
        ]
        .map(|(decision, label)| crate::net::requests::Choice {
            decision: decision.into(),
            label: self.local(label),
            warning: None,
        });
        let choices = request.choices.as_deref().unwrap_or(&defaults);
        if let Some(warning) = choices.iter().find_map(|choice| choice.warning.clone()) {
            body = body.child(small(warning, p.warning));
        }
        let enabled = request.live && self.requests.sending.is_none() && self.may_answer();
        body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .children(choices.iter().map(|choice| {
                    let tone = match choice.decision.as_str() {
                        "accept" => Tone::Primary,
                        "decline" => Tone::Danger,
                        _ => Tone::Secondary,
                    };
                    let (id, decision) = (request.id.clone(), choice.decision.clone());
                    action(
                        format!("approval-{decision}"),
                        self.local(&choice.label),
                        tone,
                        enabled,
                        p,
                    )
                    .when(enabled, |button| {
                        button.on_click(cx.listener(move |app, _, _, cx| {
                            app.answer(
                                &id,
                                Answer::Decide {
                                    decision: decision.clone(),
                                    feedback: None,
                                },
                                cx,
                            )
                        }))
                    })
                })),
        )
        .children(self.failed_note(&request.id, p))
        .children(self.blocked_note("This connection cannot respond to approvals.", p))
    }

    fn question_card(&mut self, request: &UserInput, width: f32, cx: &Context<Self>) -> Div {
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
        if collapsed {
            return div().child(
                div()
                    .id("expand-question")
                    .debug_selector(|| "expand-question".into())
                    .role(gpui::Role::Button)
                    .aria_label(title.clone())
                    .aria_expanded(false)
                    .flex_none()
                    .min_h(px(45.5))
                    .pl(px(14.))
                    .pr(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.card))
                    .child(eyebrow(title, p).flex_1().min_w_0().truncate())
                    .child(small(
                        self.local_count("{count} questions", request.questions.len() as i64),
                        p.muted,
                    ))
                    .child(Chevron::Expand { expanded: true }.render(p.muted))
                    .on_click(toggle),
            );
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
        let mut body = card(p).debug_selector(|| "question-card".into()).child(
            div()
                .flex()
                .items_start()
                .gap(px(8.75))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.5))
                        .child(eyebrow(title, p))
                        .child(heading(self.local("Fill in the pending answers"))),
                )
                .child(
                    div()
                        .id("collapse-question")
                        .debug_selector(|| "collapse-question".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Collapse user input"))
                        .size(px(28.))
                        .flex_none()
                        .rounded_full()
                        .bg(rgb(p.panel))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Chevron::Expand { expanded: false }.render(p.muted))
                        .on_click(toggle),
                )
                .children(self.can_stop().then(|| {
                    div()
                        .id("stop-question")
                        .debug_selector(|| "stop-question".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Stop"))
                        .size(px(28.))
                        .flex_none()
                        .rounded_full()
                        .bg(rgb(p.danger))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::stop(13., 0xffffff))
                        .on_click(cx.listener(|app, _, window, cx| app.stop_run(window, cx)))
                })),
        );
        if !request.answerable {
            body = body.child(
                small(
                    self.local("The provider process for this request is no longer available. Interrupt or restart the run to continue."),
                    p.muted,
                )
                .text_size(px(14.))
                .line_height(px(20.)),
            );
        }
        let idle = self.requests.sending.is_none() && self.may_answer();
        let enabled = idle && request.answerable;
        for (i, question) in request.questions.iter().enumerate() {
            let draft = drafts.get(&question.id).cloned().unwrap_or_default();
            let mut section = div().flex().flex_col().gap(px(7.)).pt(px(3.5)).when(
                !question.header.is_empty(),
                |d| {
                    d.child(
                        small(question.header.to_uppercase(), p.muted)
                            .font_weight(FontWeight::BOLD),
                    )
                },
            );
            if let Some(blocks) = prompts.get(i) {
                section = section.child(transcript::message(
                    blocks,
                    self,
                    usize::MAX - i,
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
                            usize::MAX - 100 - i * 32 - n,
                            false,
                            width - 55.,
                            cx,
                        ))
                    });
                let selected = question.selected(&draft, &choice.value);
                let (key, asked, value) = (key.clone(), question.clone(), choice.value.clone());
                section = section
                    .child(
                        choice_row(
                            format!("question-{i}-choice-{n}"),
                            question,
                            choice,
                            selected,
                            p,
                        )
                        .when(!enabled, |d| d.opacity(0.6))
                        .when(enabled, |d| {
                            d.on_click(cx.listener(move |app, _, _, cx| {
                                let Some(form) =
                                    key.as_ref().and_then(|k| app.requests.forms.get_mut(k))
                                else {
                                    return;
                                };
                                asked.toggle(
                                    form.drafts.entry(asked.id.clone()).or_default(),
                                    &value,
                                );
                                if let Some(field) = form.fields.get(&asked.id) {
                                    field.update(cx, |field, cx| field.reset("", cx));
                                }
                                cx.notify();
                            }))
                        }),
                    )
                    .children(preview);
            }
            if let Some(field) = fields.get(&question.id).filter(|_| enabled) {
                section = section.child(
                    div()
                        .debug_selector(|| format!("question-{i}-custom"))
                        .min_h(px(54.))
                        .px(px(12.25))
                        .py(px(14.5))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.card))
                        .text_size(px(16.))
                        .line_height(px(23.))
                        .child(field.clone()),
                );
            }
            body = body.child(section);
        }
        let answers = request.answers(&drafts);
        let ready = enabled && answers.is_some();
        let id = request.id.clone();
        body.when(request.answerable, |d| {
            d.child(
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
                }),
            )
        })
        .when(request.dismissible, |d| {
            let id = request.id.clone();
            d.child(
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
                }),
            )
        })
        .children(self.failed_note(&request.id, p))
        .children(self.blocked_note("This connection cannot submit answers.", p))
    }
}

fn choice_row(
    id: String,
    question: &Question,
    choice: &crate::net::requests::QuestionChoice,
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
        .min_h(px(42.))
        .px(px(12.25))
        .py(px(10.5))
        .flex()
        .items_center()
        .gap(px(8.75))
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(if selected { p.accent } else { p.line }))
        .bg(if selected {
            tint(p.accent, 0.1)
        } else {
            rgb(p.card)
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(14.))
                .line_height(px(19.))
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
                })),
        )
}
