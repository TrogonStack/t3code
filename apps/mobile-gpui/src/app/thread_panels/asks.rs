//! The request cards an agent leaves in the feed, and what the user has entered in them.
use super::*;
use crate::input::Submit;
use crate::net::asks::{Ask, Body, Entry, Feedback, Secret, Stage, Trace, What};
use crate::thread_features::Source;

pub(super) struct Form {
    pub(super) ask: Arc<Ask>,
    pub(super) error: Option<String>,
    pub(super) kind: Kind,
}

pub(super) enum Kind {
    Plain,
    Secret(Blanks),
    Handoff(handoff::Choice),
}

/// Typed values live only in these fields until they are sent.
pub(super) struct Blanks {
    fields: Vec<Blank>,
    source: Option<String>,
    reference: Entity<TextInput>,
}

struct Blank {
    name: String,
    input: Entity<TextInput>,
    secret: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Part {
    Report,
    Outline,
    Conversation,
}

const FAILURE: &str = "Could not answer the request. Try again.";

/// Other failures get the generic copy: they can hold the request, and with it what was typed.
pub(super) fn answer_failure(app: &App, failure: &Failure) -> String {
    match failure.known(&["SecretRequestError", "EnvironmentAuthorizationError"]) {
        Some(message) => app.local(message),
        None => app.local(FAILURE),
    }
}

pub(super) fn ask_intro(heading: String, reason: &str, p: Palette) -> Div {
    column(3.5)
        .child(title(heading, p))
        .when(!reason.trim().is_empty(), |intro| {
            intro.child(body(reason.to_owned(), p.muted))
        })
}

fn reveal_button(input: Entity<TextInput>, masked: bool, label: String) -> Stateful<Div> {
    div()
        .id(("reveal", input.entity_id()))
        .debug_selector(|| "reveal-secret".into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(35.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(crate::icons::feed(
            if masked { "eye" } else { "eye.slash" },
            18.,
            controls::ICON_MUTED,
        ))
        .on_click(move |_, _, cx| {
            input.update(cx, |input, cx| input.set_masked(!masked, cx));
        })
}

impl App {
    /// Gives every request the open thread still waits on its fields, and drops the settled ones.
    pub(in crate::app) fn sync_asks(&mut self, cx: &mut Context<Self>) {
        let Some((_, thread)) = self.panel_target() else {
            return;
        };
        let waiting: Vec<_> = self
            .media
            .rows
            .values()
            .filter_map(|row| row.activity.as_ref()?.ask.clone())
            .filter(|ask| ask.stage == Stage::Pending && ask.thread == thread)
            .collect();
        self.panels
            .asks
            .retain(|item, _| waiting.iter().any(|ask| ask.item == *item));
        for ask in waiting {
            if let Some(form) = self.panels.asks.get_mut(&ask.item) {
                form.ask = ask;
                continue;
            }
            let kind = match &ask.body {
                Body::Secret(secret) => Kind::Secret(self.blanks(&ask.item, secret, cx)),
                Body::Handoff(_) => Kind::Handoff(Default::default()),
                Body::Link(_) | Body::Feedback(_) => Kind::Plain,
            };
            let id = ask.item.clone();
            let moves = matches!(kind, Kind::Handoff(_));
            self.panels.asks.insert(
                id.clone(),
                Form {
                    ask,
                    error: None,
                    kind,
                },
            );
            if moves {
                self.load_handoff_options(&id, cx);
            }
        }
    }

    fn blanks(&self, item: &str, secret: &Secret, cx: &mut Context<Self>) -> Blanks {
        let single = [crate::net::asks::Field {
            name: String::new(),
            label: secret.label.clone(),
            placeholder: secret
                .placeholder
                .clone()
                .unwrap_or_else(|| self.local("Paste the secret")),
            secret: true,
        }];
        let fields = secret.fields.as_deref().unwrap_or(&single);
        let fields = fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                let input = cx.new(|cx| {
                    let input = TextInput::new(&field.placeholder, "", cx).inline();
                    if field.secret { input.masked() } else { input }
                });
                cx.subscribe(&input, |_, _, _: &Edited, cx| cx.notify())
                    .detach();
                let id = item.to_owned();
                cx.subscribe(&input, move |app, _, _: &Submit, cx| {
                    app.next_blank(&id, index, cx)
                })
                .detach();
                Blank {
                    name: field.name.clone(),
                    input,
                    secret: field.secret,
                }
            })
            .collect();
        let reference = cx.new(|cx| TextInput::new("", "", cx).inline());
        let id = item.to_owned();
        cx.subscribe(&reference, move |app, _, _: &Edited, cx| {
            if let Some(form) = app.panels.asks.get_mut(&id) {
                form.error = None;
            }
            cx.notify();
        })
        .detach();
        let id = item.to_owned();
        cx.subscribe(&reference, move |app, _, _: &Submit, cx| {
            app.save_secret(&id, cx)
        })
        .detach();
        Blanks {
            fields,
            source: None,
            reference,
        }
    }

    fn secret_form(&self, item: &str) -> Option<&Blanks> {
        match &self.panels.asks.get(item)?.kind {
            Kind::Secret(blanks) => Some(blanks),
            _ => None,
        }
    }

    fn next_blank(&mut self, item: &str, index: usize, cx: &mut Context<Self>) {
        let next = self
            .secret_form(item)
            .and_then(|form| form.fields.get(index + 1))
            .map(|blank| blank.input.clone());
        match next {
            Some(input) => Self::in_window(cx, move |_, window, cx| {
                window.focus(&input.read(cx).focus_handle(cx), cx)
            }),
            None => self.save_secret(item, cx),
        }
    }

    /// A reference answers one value, so a card with fields is always typed.
    fn secret_sources(&self, secret: &Secret) -> &[Source] {
        if secret.fields.is_some() || !self.panel_allows(|access| access.providers_manage) {
            return &[];
        }
        self.features()
            .map_or(&[], |features| features.sources.as_slice())
    }

    fn chosen_source(&self, item: &str) -> Option<Source> {
        let form = self.panels.asks.get(item)?;
        let Body::Secret(secret) = &form.ask.body else {
            return None;
        };
        let chosen = self.secret_form(item)?.source.as_deref()?;
        self.secret_sources(secret)
            .iter()
            .find(|source| source.id == chosen)
            .cloned()
    }

    fn save_secret(&mut self, item: &str, cx: &mut Context<Self>) {
        let source = self.chosen_source(item);
        let Some(form) = self.secret_form(item) else {
            return;
        };
        let answer = if let Some(source) = source {
            let reference = form.reference.read(cx).text();
            if !source.accepts(&reference) {
                let error = self
                    .local(source.invalid())
                    .replace("{example}", source.placeholder());
                self.fail_ask(item, Some(error), cx);
                return;
            }
            json!({"type": "reference", "reference": {"provider": source.id, "reference": reference.trim()}})
        } else {
            let values: Vec<_> = form
                .fields
                .iter()
                .map(|blank| {
                    let text = blank.input.read(cx).text();
                    (blank.name.clone(), text.trim().to_owned())
                })
                .collect();
            if values.iter().any(|(_, value)| value.is_empty()) {
                return;
            }
            let named = self.panels.asks.get(item).is_some_and(
                |form| matches!(&form.ask.body, Body::Secret(secret) if secret.fields.is_some()),
            );
            if named {
                let values: serde_json::Map<_, _> = values
                    .into_iter()
                    .map(|(name, value)| (name, Value::String(value)))
                    .collect();
                json!({"type": "save", "values": values})
            } else {
                let secret = values.into_iter().next().map(|(_, value)| value);
                json!({"type": "save", "secret": secret})
            }
        };
        self.send_secret(item, answer, cx);
    }

    fn send_secret(&mut self, item: &str, answer: Value, cx: &mut Context<Self>) {
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        let Some(form) = self.secret_form(item).filter(|_| !self.busy(item)) else {
            return;
        };
        let typed: Vec<_> = form
            .fields
            .iter()
            .map(|blank| (blank.input.clone(), blank.input.read(cx).text()))
            .collect();
        let payload = self.ask_payload(item, json!({ "answer": answer }));
        for (input, _) in &typed {
            input.update(cx, |input, cx| input.reset("", cx));
        }
        self.fail_ask(item, None, cx);
        Self::in_window(cx, |_, window, cx| {
            window.blur(cx);
            window.dismiss_virtual_keyboard();
        });
        let id = item.to_owned();
        self.run(
            item,
            (owner, Method::AnswerSecret, payload),
            cx,
            move |app, answer, _, cx| match answer {
                Ok(_) => {
                    if let Some(form) = app.secret_form(&id) {
                        let reference = form.reference.clone();
                        reference.update(cx, |input, cx| input.reset("", cx));
                    }
                }
                Err(failure) => {
                    for (input, text) in typed {
                        input.update(cx, |input, cx| input.reset(&text, cx));
                    }
                    let error = answer_failure(app, &failure);
                    app.fail_ask(&id, Some(error), cx);
                }
            },
        );
    }

    /// `threadId` and `turnItemId` of a request, with the answer's own fields next to them.
    pub(super) fn ask_payload(&self, item: &str, mut answer: Value) -> Value {
        if let Some(form) = self.panels.asks.get(item) {
            answer["threadId"] = json!(form.ask.thread);
            answer["turnItemId"] = json!(form.ask.item);
        }
        answer
    }

    pub(super) fn fail_ask(&mut self, item: &str, error: Option<String>, cx: &mut Context<Self>) {
        if let Some(form) = self.panels.asks.get_mut(item)
            && form.error != error
        {
            form.error = error;
            self.remeasure_row(item);
        }
        cx.notify();
    }

    pub(in crate::app) fn ask_row(&mut self, ask: &Arc<Ask>, cx: &Context<Self>) -> Div {
        let row = div().mb(px(10.5));
        let form = self.panels.asks.contains_key(&ask.item);
        if ask.stage == Stage::Pending && form {
            return row.child(match &ask.body {
                Body::Secret(secret) => self.secret_card(&ask.item, secret, cx),
                Body::Feedback(feedback) => self.feedback_card(&ask.item, feedback, cx),
                Body::Link(link) => self.link_card(&ask.item, link, cx),
                Body::Handoff(handoff) => self.handoff_card(&ask.item, handoff, cx),
            });
        }
        if let Body::Feedback(feedback) = &ask.body {
            return row.child(self.settled_feedback(ask, feedback, cx));
        }
        let (icon, text) = self.settled_ask(ask);
        row.child(self.settled_row(icon, text))
    }

    fn settled_row(&self, icon: &'static str, text: String) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .min_h(px(31.5))
            .flex()
            .items_center()
            .gap(px(7.))
            .px(px(3.5))
            .child(crate::icons::feed(icon, 13., p.tertiary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .line_clamp(2)
                    .text_ellipsis()
                    .text_color(rgb(p.muted))
                    .child(text),
            )
    }

    fn settled_ask(&self, ask: &Ask) -> (&'static str, String) {
        let waits = "Waiting for an answer in the original thread";
        let ended = match ask.stage {
            Stage::Declined => "Declined",
            _ => "Request ended",
        };
        match &ask.body {
            Body::Secret(secret) => {
                let (icon, label) = match ask.stage {
                    Stage::Pending => ("lock", waits),
                    Stage::Done => ("checkmark", "Saved securely and kept private"),
                    _ => ("minus", ended),
                };
                (icon, format!("{} · {}", secret.label, self.local(label)))
            }
            Body::Link(link) => match ask.stage {
                Stage::Pending => ("link", self.local(waits)),
                Stage::Done => ("checkmark", self.linked_label(link)),
                Stage::Failed => (
                    "xmark",
                    match &link.failure {
                        Some(failure) => self
                            .local("Could not link: {failure}")
                            .replace("{failure}", failure),
                        None => self.local("Could not link: the other environment refused"),
                    },
                ),
                _ => ("minus", self.local(ended)),
            },
            Body::Handoff(handoff) => {
                let (icon, label) = match ask.stage {
                    Stage::Pending => ("lock", self.local("Waiting in the original thread")),
                    Stage::Done => (
                        "checkmark",
                        match &handoff.accepted {
                            Some(machine) => self
                                .local("Accepted for {machine}")
                                .replace("{machine}", machine),
                            None => self.local("Accepted"),
                        },
                    ),
                    Stage::Declined => ("minus", self.local("Declined")),
                    _ => ("minus", self.local("Closed")),
                };
                (
                    icon,
                    format!("{} · {label}", self.local("Move this thread")),
                )
            }
            Body::Feedback(_) => {
                let (icon, label) = match ask.stage {
                    Stage::Pending => ("lock", "Waiting in the original thread"),
                    Stage::Done => ("checkmark", "Sent"),
                    Stage::Declined => ("minus", "Not sent"),
                    _ => ("minus", "Closed without sending"),
                };
                (
                    icon,
                    format!(
                        "{} · {}",
                        self.local("Feedback for the T3 team"),
                        self.local(label)
                    ),
                )
            }
        }
    }

    fn secret_card(&self, item: &str, secret: &Secret, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let frame = ask_frame(p).child(ask_intro(secret.label.clone(), &secret.reason, p));
        let Some(form) = self.secret_form(item) else {
            return frame;
        };
        let sending = self.busy(item);
        let sources = self.secret_sources(secret);
        let source = sources
            .iter()
            .find(|source| Some(&source.id) == form.source.as_ref());
        let ready = match source {
            Some(_) => !form.reference.read(cx).text().trim().is_empty(),
            None => form
                .fields
                .iter()
                .all(|blank| !blank.input.read(cx).text().trim().is_empty()),
        };
        let note = match (secret.file, &secret.fields) {
            (false, _) => "Stored securely, never shown to the agent",
            (true, None) => {
                "Kept out of chat, in a private file this agent's commands can read for 24 hours"
            }
            (true, Some(_)) => {
                "Kept out of chat, in private files this agent's commands can read for 24 hours"
            }
        };
        let choose = |chosen: Option<Source>| {
            let id = item.to_owned();
            cx.listener(move |app, _: &gpui::ClickEvent, _, cx| {
                app.choose_source(&id, chosen.clone(), cx)
            })
        };
        let (save, decline) = (item.to_owned(), item.to_owned());
        frame
            .children(secret.page.as_ref().map(|page| {
                let href = page.href.clone();
                let label = self.local("Open {host}").replace("{host}", &page.host);
                column(5.25)
                    .child(
                        action("open-secret-page".into(), label, Tone::Secondary, true, p)
                            .on_click(move |_, _, cx| cx.open_url(&href)),
                    )
                    .children(secret.address.clone().map(|address| {
                        small(address, p.muted).font_family(self.settings.prefs.appearance.mono())
                    }))
            }))
            .when(!sources.is_empty(), |card| {
                card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(7.))
                        .child(
                            chip("source-value", self.local("Value"), source.is_none(), p)
                                .when(sending, |chip| chip.opacity(0.45))
                                .when(!sending, |chip| chip.on_click(choose(None))),
                        )
                        .children(sources.iter().map(|option| {
                            let selected = source == Some(option);
                            chip(&option.id, option.label.clone(), selected, p)
                                .when(sending, |chip| chip.opacity(0.45))
                                .when(!sending, |chip| chip.on_click(choose(Some(option.clone()))))
                        })),
                )
            })
            .map(|card| match source {
                Some(source) => {
                    let label = self
                        .local("{label} reference in {source}")
                        .replace("{label}", &secret.label)
                        .replace("{source}", &source.label);
                    card.child(entry(
                        "secret-reference",
                        label,
                        &form.reference,
                        None,
                        sending,
                        p,
                    ))
                }
                None => card.children(form.fields.iter().enumerate().map(|(index, blank)| {
                    let label = secret
                        .fields
                        .as_ref()
                        .and_then(|fields| fields.get(index))
                        .map(|field| field.label.clone());
                    let toggle = blank.secret.then(|| self.reveal(blank, cx));
                    let field = entry(
                        "secret-value",
                        label.clone().unwrap_or_else(|| secret.label.clone()),
                        &blank.input,
                        toggle,
                        sending,
                        p,
                    );
                    match label {
                        Some(label) => column(5.25)
                            .child(note_text(label, p.muted).font_weight(crate::MEDIUM))
                            .child(field),
                        None => field,
                    }
                })),
            })
            .children(self.ask_error(item, p))
            .child(
                action(
                    "save-secret".into(),
                    self.local("Save securely"),
                    Tone::Primary,
                    ready && !sending,
                    p,
                )
                .when(ready && !sending, |button| {
                    button.on_click(cx.listener(move |app, _, _, cx| app.save_secret(&save, cx)))
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(5.25))
                            .child(crate::icons::feed("checkmark.shield", 13., p.tertiary))
                            .child(small(self.local(note), p.muted).flex_1().min_w_0()),
                    )
                    .child(
                        pill(
                            "decline-secret",
                            self.local("Decline"),
                            Tone::Text,
                            !sending,
                            p,
                        )
                        .when(!sending, |button| {
                            button.on_click(cx.listener(move |app, _, _, cx| {
                                app.send_secret(&decline, json!({"type": "decline"}), cx)
                            }))
                        }),
                    ),
            )
    }

    fn reveal(&self, blank: &Blank, cx: &Context<Self>) -> Stateful<Div> {
        let masked = blank.input.read(cx).is_masked();
        let label = self.local(if masked { "Show secret" } else { "Hide secret" });
        reveal_button(blank.input.clone(), masked, label)
    }

    fn choose_source(&mut self, item: &str, source: Option<Source>, cx: &mut Context<Self>) {
        let Some(form) = self.panels.asks.get_mut(item) else {
            return;
        };
        let Kind::Secret(blanks) = &mut form.kind else {
            return;
        };
        if let Some(source) = &source {
            blanks.reference.update(cx, |input, cx| {
                input.set_placeholder(source.placeholder(), cx)
            });
        }
        blanks.source = source.map(|source| source.id);
        form.error = None;
        self.remeasure_row(item);
        cx.notify();
    }

    pub(super) fn ask_error(&self, item: &str, p: Palette) -> Option<Div> {
        let error = self.panels.asks.get(item)?.error.clone()?;
        Some(refused(error, p))
    }

    fn part_open(&self, item: &str, part: Part) -> bool {
        self.panels.parts.contains(&(item.to_owned(), part))
    }

    fn toggles_part(
        &self,
        item: &str,
        part: Part,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
        let key = (item.to_owned(), part);
        cx.listener(move |app, _, _, cx| {
            if !app.panels.parts.remove(&key) {
                app.panels.parts.insert(key.clone());
            }
            app.remeasure_row(&key.0);
            cx.notify();
        })
    }

    fn settled_feedback(&self, ask: &Ask, feedback: &Feedback, cx: &Context<Self>) -> Div {
        let (icon, text) = self.settled_ask(ask);
        let open = self.part_open(&ask.item, Part::Report);
        column(7.)
            .child(
                self.settled_row(icon, text.clone())
                    .id("feedback-row")
                    .debug_selector(|| "feedback-row".into())
                    .role(gpui::Role::Button)
                    .aria_label(text)
                    .aria_expanded(open)
                    .on_click(self.toggles_part(&ask.item, Part::Report, cx)),
            )
            .when(open, |row| {
                row.child(
                    div()
                        .px(px(3.5))
                        .child(self.feedback_report(&ask.item, feedback, false, cx)),
                )
            })
    }

    fn feedback_card(&self, item: &str, feedback: &Feedback, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let included = self.part_open(item, Part::Conversation);
        let enabled = self.panel_operates() && !self.busy(item);
        let reply = |answer: &'static str| {
            let id = item.to_owned();
            cx.listener(move |app, _: &gpui::ClickEvent, _, cx| {
                app.answer_feedback(&id, answer, cx)
            })
        };
        let error = self.ask_error(item, p);
        ask_frame(p)
            .child(
                column(3.5)
                    .child(title(self.local("Send this report to the T3 team?"), p))
                    .child(small(
                        self.local("This is everything that leaves your machine. Nothing is sent unless you tap Send."),
                        p.muted,
                    )),
            )
            .children(feedback.conversation.as_ref().map(|trace| {
                let label = self.local("Include the conversation");
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.5))
                    .child(
                        column(1.75)
                            .flex_1()
                            .child(note_text(label.clone(), p.text))
                            .child(small(self.conversation_hint(trace), p.muted)),
                    )
                    .child(
                        div()
                            .id("include-conversation")
                            .debug_selector(|| "include-conversation".into())
                            .role(gpui::Role::Switch)
                            .aria_label(label)
                            .aria_toggled(included.into())
                            .child(controls::switch_track(included, p.accent))
                            .when(!enabled, |switch| switch.opacity(0.5))
                            .when(enabled, |switch| {
                                switch.on_click(self.toggles_part(item, Part::Conversation, cx))
                            }),
                    )
            }))
            .child(self.feedback_report(item, feedback, included, cx))
            .map(|card| match error {
                Some(error) => card.child(error),
                None if !self.panel_operates() => card.child(small(
                    self.local("Only someone who can run agents on this machine can send or decline it."),
                    p.muted,
                )),
                None => card,
            })
            .child(
                action("send-feedback".into(), self.local("Send"), Tone::Primary, enabled, p)
                    .when(enabled, |button| button.on_click(reply("send"))),
            )
            .child(
                action("decline-feedback".into(), self.local("Don't send"), Tone::Text, enabled, p)
                    .w_auto()
                    .self_start()
                    .when(enabled, |button| button.on_click(reply("decline"))),
            )
    }

    fn answer_feedback(&mut self, item: &str, answer: &'static str, cx: &mut Context<Self>) {
        let Some((owner, _)) = self.panel_target().filter(|_| !self.busy(item)) else {
            return;
        };
        let included = self.part_open(item, Part::Conversation);
        let payload = self.ask_payload(
            item,
            json!({"answer": answer, "includeConversation": included}),
        );
        self.fail_ask(item, None, cx);
        let id = item.to_owned();
        self.run(
            item,
            (owner, Method::AnswerFeedback, payload),
            cx,
            move |app, answer, _, cx| {
                if let Err(failure) = answer {
                    let error = match failure.known(&["AgentFeedbackRequestError"]) {
                        Some(message) => message.to_owned(),
                        None => app.local("Could not send your answer. Try again."),
                    };
                    app.fail_ask(&id, Some(error), cx);
                }
            },
        );
    }

    fn feedback_report(
        &self,
        item: &str,
        feedback: &Feedback,
        with_conversation: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let fields = [
            ("Kind", self.local(feedback.kind)),
            ("About", feedback.subject.clone()),
            ("Expected", feedback.expected.clone()),
            ("Happened", feedback.actual.clone()),
            ("Did instead", feedback.workaround.clone()),
        ];
        let open = self.part_open(item, Part::Outline);
        column(7.)
            .children(
                fields
                    .into_iter()
                    .filter(|(_, value)| !value.is_empty())
                    .map(|(label, value)| {
                        column(1.75)
                            .child(small(self.local(label), p.muted))
                            .child(note_text(value, p.text))
                    }),
            )
            .children(feedback.trace(with_conversation).map(|trace| {
                let action = self.local(if open { "Hide" } else { "Show" });
                let summary = format!("{} · {action}", self.outline_summary(trace));
                column(3.5)
                    .child(
                        div()
                            .id("feedback-outline")
                            .debug_selector(|| "feedback-outline".into())
                            .role(gpui::Role::Button)
                            .aria_label(summary.clone())
                            .aria_expanded(open)
                            .child(small(summary, p.muted))
                            .on_click(self.toggles_part(item, Part::Outline, cx)),
                    )
                    .when(open, |outline| {
                        outline.children(trace.entries.iter().map(|entry| {
                            column(1.75)
                                .font_family(self.settings.prefs.appearance.mono())
                                .child(small(self.outline_line(entry), p.muted))
                                .children(entry.text.clone().map(|text| small(text, p.text)))
                        }))
                    })
            }))
    }

    fn outline_line(&self, entry: &Entry) -> String {
        let spoke = |speaker: &str, length: u64| {
            self.local_count("{speaker} · {count} characters", length as i64)
                .replace("{speaker}", &self.local(speaker))
        };
        let what = match &entry.what {
            What::Tool(line) => line.clone(),
            What::User(length) => spoke("You", *length),
            What::Agent(length) => spoke("Agent", *length),
        };
        self.local("Turn {turn} · {what}")
            .replace("{turn}", &entry.turn.to_string())
            .replace("{what}", &what)
    }

    /// Joined from three phrases: the translations' own message holds two plurals and a choice.
    fn outline_summary(&self, trace: &Trace) -> String {
        let outline = if trace.turns == 1 {
            "Outline of {turns} recent turn, "
        } else {
            "Outline of {turns} recent turns, "
        };
        let turns = trace.text_turns();
        let text = match turns {
            0 => "no message text",
            1 => "message text of the last turn",
            _ => "message text of the last {textTurns} turns",
        };
        let short = if trace.truncated {
            self.local(", shortened to fit")
        } else {
            String::new()
        };
        let outline = self
            .local(outline)
            .replace("{turns}", &trace.turns.to_string());
        let text = self.local(text).replace("{textTurns}", &turns.to_string());
        format!("{outline}{text}{short}")
    }

    fn conversation_hint(&self, trace: &Trace) -> String {
        let turns = trace.text_turns();
        self.local_count(
            "Adds the text of your messages and the agent's replies in the last {textTurns} turns.",
            turns as i64,
        )
        .replace("{textTurns}", &turns.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use gpui::EntityInputHandler as _;

    #[gpui::test]
    fn a_secret_stays_hidden_and_returns_only_when_it_was_not_taken(cx: &mut gpui::TestAppContext) {
        let (commands, requests) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(1, "https://one.test".into());
            env.access = Access {
                read: true,
                operate: true,
                ..Default::default()
            };
            env.status = Status::Connected;
            app.environments.push(env);
            app.open(1, "a".into(), "Test".into(), cx);
            app
        });
        let frame = json!({"kind":"snapshot","snapshotSequence":1,"projection":{
            "runs":[{"id":"r","ordinal":1,"status":"running","startedAt":"2026-03-14T15:00:00Z"}],
            "visibleTurnItems":[{"visibility":"local","item":{"id":"i","type":"secret_request",
                "runId":"r","status":"completed","ordinal":1,"threadId":"a","label":"Deploy key",
                "reason":"Signs the build","secretStatus":"pending"}}]}});
        let mut thread = crate::thread::ThreadState::default();
        crate::net::transcript::apply(&mut thread, frame.clone());
        let media = crate::net::transcript::Media::read(&frame).unwrap();
        view.update(cx, |app, cx| {
            app.apply(1, Update::Media("a".into(), media), cx);
            app.apply(1, Update::Transcript("a".into(), thread.entries()), cx);
        });
        draw(cx);
        let input = view.read_with(cx, |app, _| {
            app.secret_form("i").unwrap().fields[0].input.clone()
        });
        let sent = || {
            std::iter::from_fn(|| requests.try_recv().ok())
                .find_map(|(_, command)| match command {
                    Command::ThreadCall(request) if request.method == Method::AnswerSecret => {
                        Some(request)
                    }
                    _ => None,
                })
                .unwrap()
        };

        tap(cx, "secret-value");
        cx.simulate_input(" hush ");
        let read = cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.text_for_range(0..6, &mut None, window, cx)
            })
        });
        assert_eq!(read.unwrap(), "••••••");
        draw(cx);
        tap(cx, "save-secret");
        let request = sent();
        assert_eq!(
            request.payload,
            json!({"threadId":"a","turnItemId":"i","answer":{"type":"save","secret":"hush"}})
        );
        input.read_with(cx, |input, _| assert_eq!(input.text(), ""));
        request.reply.try_send(Err(Failure::default())).unwrap();
        cx.run_until_parked();
        input.read_with(cx, |input, _| assert_eq!(input.text(), " hush "));

        draw(cx);
        tap(cx, "decline-secret");
        let request = sent();
        assert_eq!(request.payload["answer"], json!({"type":"decline"}));
        request.reply.try_send(Ok(Value::Null)).unwrap();
        cx.run_until_parked();
        input.read_with(cx, |input, _| assert_eq!(input.text(), ""));
    }
}
