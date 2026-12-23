use super::*;
use crate::app::appearance::{Palette, tint};
use crate::icons;
use crate::net::{
    queue::{Action, Request},
    requests::{Answer, Approval, Draft, FullAccess, Question, UserInput, Visible, approval_text},
};
use gpui::{Div, ScrollHandle, Stateful};
use std::{collections::HashMap, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

mod question;

type Key = (Owner, String, String);

#[derive(Default)]
pub(super) struct State {
    forms: HashMap<Key, Form>,
    details: HashMap<String, Detail>,
    sending: Option<Key>,
    failed: Option<String>,
    collapsed: Option<String>,
    why: Option<String>,
    picking: bool,
    unattached: Option<String>,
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
        self.picking = false;
        self.unattached = None;
    }

    pub(super) fn disconnected(&mut self) {
        self.sending = None;
    }

    pub(super) fn forget(&mut self, owner: Owner) {
        self.forms.retain(|(machine, ..), _| *machine != owner);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tone {
    Primary,
    Secondary,
    Danger,
    Text,
}

pub(super) fn action(
    id: String,
    title: String,
    tone: Tone,
    enabled: bool,
    p: Palette,
) -> Stateful<Div> {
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
        .text_size(px(14.))
        .line_height(px(19.))
        .font_weight(crate::MEDIUM)
        .child(title);
    if tone == Tone::Text {
        return button.text_color(rgb(if enabled { p.accent } else { p.muted }));
    }
    if !enabled {
        return button.bg(rgb(p.subtle_strong)).text_color(rgb(p.muted));
    }
    match tone {
        Tone::Primary => button.bg(rgb(p.accent)).text_color(rgb(p.on_accent())),
        Tone::Danger => button.bg(rgb(p.danger_bg)).text_color(rgb(p.danger)),
        _ => button.bg(rgb(p.subtle_strong)).text_color(rgb(p.text)),
    }
}

pub(super) fn card(p: Palette) -> Div {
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
        .bg(rgb(p.card_alt))
        .text_color(rgb(p.text))
}

/// Letter spacing, which the text system has no setting for. Scripts that join or stack their
/// letters are left whole.
fn tracked(label: String, size: f32, space: f32, family: &'static str, cx: &gpui::App) -> Div {
    let apart = |c: char| matches!(u32::from(c), 0..0x300 | 0x370..0x483 | 0x48a..0x530 | 0x1100..0x1200 | 0x2000..0x2070 | 0x3000..0xd7b0);
    let line = div()
        .flex()
        .flex_wrap()
        .text_size(px(size))
        .font_weight(FontWeight::BOLD);
    if !label.chars().all(apart) {
        return line.child(div().min_w_0().child(label));
    }
    let run = gpui::TextRun {
        len: label.len(),
        font: gpui::font(family).bold(),
        ..Default::default()
    };
    // A text element takes whole points, which would add up to half a point per letter.
    let shaped = gpui::WindowTextSystem::new(cx.text_system().clone()).layout_line(
        &label,
        px(size),
        &[run],
        None,
    );
    line.children(label.split_word_bound_indices().map(|(start, word)| {
        div()
            .flex()
            .flex_none()
            .max_w_full()
            .flex_wrap()
            .children(word.grapheme_indices(true).map(|(at, letter)| {
                let at = start + at;
                let width = shaped.x_for_index(at + letter.len()) - shaped.x_for_index(at);
                div()
                    .flex_none()
                    .w(width + px(space))
                    .whitespace_nowrap()
                    .child(letter.to_owned())
            }))
    }))
}

pub(super) fn heading(label: String) -> Div {
    div()
        .text_size(px(18.))
        .line_height(px(23.33))
        .font_weight(FontWeight::BOLD)
        .child(label)
}

pub(super) fn small(label: String, color: u32) -> Div {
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
        self.read_details();
        let Some(state) = self.queue.state.clone() else {
            return;
        };
        let asked = &state.requests;
        self.requests.forms.retain(|(machine, open, request), _| {
            *machine != owner || *open != thread || asked.inputs.iter().any(|r| r.id == *request)
        });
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

    /// Prepares the text of every approval on screen, for this thread and the ones below it.
    pub(super) fn read_details(&mut self) {
        let below = self.approvals_below();
        let asked: Vec<_> = self
            .approvals()
            .iter()
            .chain(below.iter().flat_map(|child| &child.requests))
            .map(|request| {
                (
                    request.id.clone(),
                    request.detail.clone().unwrap_or_default(),
                )
            })
            .collect();
        let details = &mut self.requests.details;
        details.retain(|request, _| asked.iter().any(|(id, _)| id == request));
        for (id, source) in asked {
            if details
                .get(&id)
                .is_some_and(|detail| detail.source == source)
            {
                continue;
            }
            let (start, ending) = approval_text(&source);
            let scroll = ScrollHandle::new();
            scroll.scroll_to_bottom();
            details.insert(
                id,
                Detail {
                    source,
                    start,
                    ending,
                    scroll,
                },
            );
        }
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
                    let field = TextInput::new(&prompt, &initial, cx).prose();
                    if question.initial.is_some() {
                        field.multiline(px(23.), px(138.)).inline()
                    } else {
                        field.inline()
                    }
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
        self.requests.unattached = None;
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
                let title = self.local("Approval feedback");
                let message =
                    self.local("Send approval feedback without attachments or added context.");
                self.alert_text(&title, &message, window, cx);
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

    /// The approval, which scrolls as a whole, and the question, which scrolls inside its card.
    pub(super) fn request_cards(
        &mut self,
        width: f32,
        cx: &Context<Self>,
    ) -> (Vec<Div>, Option<Div>) {
        let Some(state) = self.queue.state.clone() else {
            return (vec![], None);
        };
        let mut cards = vec![];
        if let Some(request) = state.requests.approvals.first() {
            cards.push(self.approval_card(request, None, cx));
        }
        let question = state
            .requests
            .inputs
            .first()
            .map(|request| self.question_card(request, width, cx));
        (cards, question)
    }

    fn stale_note(&self, p: Palette) -> Div {
        small(
            self.local("The provider process for this request is no longer available. Interrupt or restart the run to continue."),
            p.muted,
        )
        .text_size(px(14.))
        .line_height(px(20.))
    }

    fn blocked_note(&self, copy: &str, color: u32) -> Option<Div> {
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
            color,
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

    pub(super) fn eyebrow(&self, label: String, cx: &gpui::App) -> Div {
        let a = &self.settings.prefs.appearance;
        tracked(label.to_uppercase(), 12., 1.1, a.font(), cx)
            .line_height(px(16.33))
            .text_color(rgb(a.palette().muted))
    }

    /// `below` is the thread the approval belongs to when that is not the open one.
    pub(super) fn approval_card(
        &self,
        request: &Approval,
        below: Option<&str>,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mono = self.settings.prefs.appearance.mono();
        let mut body = card(p)
            .debug_selector(|| "approval-card".into())
            .child(self.eyebrow(self.local("Approval needed"), cx))
            .child(heading(if request.hooks.is_some() {
                self.local("Run this repository's push hooks?")
            } else {
                request.title.clone()
            }));
        if let Some(hooks) = &request.hooks {
            let field = |label: &str, name: &str, code: &str| {
                let lead = if name.is_empty() {
                    String::new()
                } else {
                    format!("{name}  ")
                };
                let start = lead.len();
                let text = lead + code;
                let end = text.len();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.75))
                    .child(small(self.local(label), p.muted))
                    .child(
                        div().text_size(px(14.)).line_height(px(21.)).child(
                            gpui::StyledText::new(text)
                                .with_font_family_overrides([(start..end, mono.into())]),
                        ),
                    )
            };
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.25))
                    .child(field("Branch", "", &hooks.branch))
                    .children(hooks.files.iter().map(|file| field("Hook file", "", file)))
                    .children(
                        hooks
                            .commands
                            .iter()
                            .map(|(name, command)| field("Configured hook", name, command)),
                    ),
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
                    .line_height(px(21.))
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
                    ).line_height(px(19.5)))
                    .child(scrolled("approval-ending", ending).track_scroll(&detail.scroll));
            }
        }
        if let Some(reason) = &request.reason {
            body = body.child(small(reason.clone(), p.warning).line_height(px(19.5)));
        }
        if let Some(kind) = request.full_access {
            let open = self.requests.why.as_deref() == Some(request.id.as_str());
            let id = request.id.clone();
            let explanation = open.then(|| {
                small(self.local(match kind {
                    FullAccess::AskRule => "Full access skips approvals, but an ask rule in the agent's own settings matches this action, so it still asks. Remove or narrow that rule to stop these prompts.",
                    FullAccess::ProviderCheck => "Full access skips approvals, but the agent still stops for a few safety checks of its own that no setting can skip, such as a delete whose path it can't verify. T3 Code can't turn these off, so check the request and approve it if it's what you expect.",
                }), p.muted)
                .mt(px(3.5))
                .line_height(px(19.5))
            });
            body = body.child(
                div()
                    .id("approval-why")
                    .debug_selector(|| "approval-why".into())
                    .role(gpui::Role::Button)
                    .aria_expanded(open)
                    .child(
                        small(self.local("Why am I being asked this?"), p.muted)
                            .font_weight(FontWeight::BOLD)
                            .underline(),
                    )
                    .children(explanation)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.requests.why = (!open).then(|| id.clone());
                        cx.notify();
                    })),
            );
        }
        if !request.live {
            body = body.child(self.stale_note(p));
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
            body = body.child(small(warning, p.warning).line_height(px(19.5)));
        }
        let enabled = request.live
            && match below {
                Some(_) => self.may_answer_below(),
                None => self.requests.sending.is_none() && self.may_answer(),
            };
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
                        let below = below.map(String::from);
                        button.on_click(cx.listener(move |app, _, _, cx| match &below {
                            Some(thread) => app.answer_below(thread, &id, &decision, cx),
                            None => app.answer(
                                &id,
                                Answer::Decide {
                                    decision: decision.clone(),
                                    feedback: None,
                                },
                                cx,
                            ),
                        }))
                    })
                })),
        )
        .children(self.failed_note(&request.id, p))
        .children(self.blocked_note("This connection cannot respond to approvals.", p.muted))
    }
}
