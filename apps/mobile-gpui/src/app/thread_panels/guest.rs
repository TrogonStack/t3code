//! The sheet that makes a one-time link for a guest of the thread.
use super::sheet::Content;
use super::*;

const CREATE: &str = "guest-link";
const COPIED: std::time::Duration = std::time::Duration::from_millis(1200);
const WAITING: &str =
    "Send or dismiss pending guest messages in the thread before creating a new link.";

#[derive(Default)]
pub(super) struct Share {
    _watch: Option<gpui::Task<()>>,
    /// Unset until the thread was read: a link it may already have is unknown before that.
    current: Option<Option<notices::Guest>>,
    unread: Option<String>,
    deleted: bool,
    made: Option<Made>,
    error: Option<String>,
    copied: Option<gpui::Task<()>>,
}

struct Made {
    url: String,
    guest: notices::Guest,
    /// The thread itself has said it is shared by this link, so its word counts from now on.
    known: bool,
}

impl Share {
    fn read(&mut self, guest: Option<notices::Guest>) {
        if let Some(made) = &mut self.made {
            let same = guest.as_ref().is_some_and(|now| now.id == made.guest.id);
            made.known |= same;
            if made.known && (!same || guest.as_ref().is_some_and(|now| now.name.is_some())) {
                self.made = None;
            }
        }
        self.current = Some(guest);
    }

    fn active(&self, now: i64) -> Option<&notices::Guest> {
        let guest = self.current.as_ref()?.as_ref()?;
        (!guest.expires_ms.is_some_and(|at| at <= now)).then_some(guest)
    }

    fn waits(&self) -> bool {
        let guest = self.current.as_ref().and_then(Option::as_ref);
        guest.is_some_and(|guest| !guest.waiting.is_empty())
    }
}

/// The server names only a reason, the words are the client's.
fn refusal(failure: &Failure) -> Option<&str> {
    match failure.reason.as_deref() {
        Some("disabled") => Some("Guest links are off. Turn them on in Settings > Labs."),
        Some("connect_unavailable") => Some("Guest links need a running T3 Connect tunnel."),
        Some("thread_unavailable") => Some("This thread cannot be shared."),
        Some("read_failed") => Some("Failed to read the shared thread."),
        Some("changed") => Some("The guest link changed while it was being created."),
        _ => failure.text(),
    }
}

impl App {
    pub(super) fn creating_guest_link(&self) -> bool {
        self.busy(CREATE)
    }

    pub(super) fn shares_with_guests(&self) -> bool {
        self.panel_allows(|access| access.access_write)
            && self.features().is_some_and(|f| f.shares_with_guests)
    }

    pub(super) fn open_guest_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((owner, thread)) = self.panel_target() else {
            return;
        };
        let call = json!({"threadId": thread, "acceptBoundedSnapshot": true});
        let rx = self.call_on(owner, Method::Thread, call);
        let watch = cx.spawn(async move |this, cx| {
            let mut feed = notices::GuestFeed::default();
            loop {
                let answer = match &rx {
                    Some(rx) => rx.recv().await.ok(),
                    None => None,
                };
                let more = this.update(cx, |app, cx| {
                    let share = &mut app.panels.guest;
                    match answer {
                        Some(Ok(frame)) if frame["event"]["type"] == "thread.deleted" => {
                            share.deleted = true;
                            share.current = None;
                            share.made = None;
                            cx.notify();
                            return false;
                        }
                        Some(Ok(frame)) => {
                            if let Some(guest) = feed.read(&frame) {
                                share.read(guest);
                                cx.notify();
                            }
                            return true;
                        }
                        Some(Err(failure)) => {
                            share.unread = Some(failure.text().unwrap_or_default().to_owned());
                        }
                        None => share.unread = Some(String::new()),
                    }
                    cx.notify();
                    false
                });
                if !matches!(more, Ok(true)) {
                    return;
                }
            }
        });
        self.panels.guest = Share {
            _watch: Some(watch),
            ..Default::default()
        };
        self.open_sheet(Content::Guest, window, cx);
    }

    fn create_guest_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((owner, thread)) = self.panel_target() else {
            return;
        };
        if self.panels.guest.waits() {
            return self.alert_text(
                &self.local("Guest messages are waiting"),
                &self.local(WAITING),
                window,
                cx,
            );
        }
        self.panels.guest.error = None;
        let call = (owner, Method::GuestShare, json!({"threadId": thread}));
        self.run(CREATE, call, cx, |app, answer, _, _| {
            let fallback = app.local("Could not create a guest link.");
            let share = &mut app.panels.guest;
            let made = answer.map(|mut answer| {
                let guest = notices::Guest::read(&answer["share"])?;
                match answer["url"].take() {
                    Value::String(url) => Some((url, guest)),
                    _ => None,
                }
            });
            match made {
                Ok(Some((url, guest))) => {
                    let now = share.current.as_ref().and_then(Option::as_ref);
                    let known = now.is_some_and(|now| now.id == guest.id);
                    share.made = Some(Made { url, guest, known });
                }
                Ok(None) => share.error = Some(fallback),
                Err(failure) => {
                    share.error = Some(refusal(&failure).map_or(fallback, str::to_owned));
                }
            }
        });
    }

    fn copy_guest_link(&mut self, cx: &mut Context<Self>) {
        let Some(made) = &self.panels.guest.made else {
            return;
        };
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            gpui::ClipboardItem::new_string(made.url.clone()),
        );
        crate::phone::outcome(true);
        self.panels.guest.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = this.update(cx, |app, cx| {
                app.panels.guest.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn guest_link(&self, made: &Made, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let copied = self.panels.guest.copied.is_some();
        let button = |id: &str, label: &str, icon, tone, color| {
            action(id.into(), self.local(label), tone, true, p)
                .w_auto()
                .flex_1()
                .flex_row_reverse()
                .gap(px(7.))
                .child(crate::icons::feed(icon, 16., color))
        };
        column(17.5)
            .child(
                column(7.)
                    .child(
                        div()
                            .debug_selector(|| "guest-url".into())
                            .rounded(px(14.))
                            .border_1()
                            .border_color(rgb(p.input_border))
                            .bg(rgb(p.card))
                            .px(px(12.25))
                            .py(px(10.5))
                            .child(
                                note_text(made.url.clone(), p.text)
                                    .line_clamp(3)
                                    .text_ellipsis(),
                            ),
                    )
                    .child(
                        small(
                            self.local(
                                "Send it to one person. It works once and expires in 24 hours.",
                            ),
                            p.muted,
                        )
                        .px(px(3.5)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.5))
                    .child(
                        button(
                            "copy-guest-link",
                            if copied { "Copied" } else { "Copy" },
                            if copied { "checkmark" } else { "doc.on.doc" },
                            Tone::Secondary,
                            p.text,
                        )
                        .on_click(cx.listener(|app, _, _, cx| app.copy_guest_link(cx))),
                    )
                    .child(
                        button(
                            "send-guest-link",
                            "Share",
                            "square.and.arrow.up",
                            Tone::Primary,
                            p.on_accent(),
                        )
                        .on_click(cx.listener(|app, _, window, _| {
                            if let Some(made) = &app.panels.guest.made {
                                crate::app::message_footer::share(window, &made.url);
                            }
                        })),
                    ),
            )
    }

    fn guest_state(&self) -> (String, bool) {
        let share = &self.panels.guest;
        if share.deleted {
            return (self.local("This thread was deleted."), false);
        }
        if share.current.is_none() {
            let text = match share.unread.as_deref() {
                Some("") => self.local("Could not synchronize the thread."),
                Some(error) => error.to_owned(),
                None => self.local("Checking for an active link…"),
            };
            return (text, false);
        }
        let text = match share.active(now_ms()).map(|guest| &guest.name) {
            Some(Some(name)) => self
                .local("{name} is a guest. A new link ends their access.")
                .replace("{name}", name),
            Some(None) => self.local("A guest link is active. A new link ends the current one."),
            None => self.local("The link works once and expires in 24 hours."),
        };
        (text, true)
    }

    pub(super) fn guest_sheet(&self, cx: &Context<Self>) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let share = &self.panels.guest;
        let now = now_ms();
        let title = self.local("Share with guest");
        let sheet = column(17.5).px(px(17.5)).pt(px(14.));
        let made = share
            .made
            .as_ref()
            .filter(|made| !made.guest.expires_ms.is_some_and(|at| at <= now));
        if let Some(made) = made {
            return (title, sheet.child(self.guest_link(made, cx)));
        }
        let (state, loaded) = self.guest_state();
        let (busy, waits) = (self.creating_guest_link(), share.waits());
        let enabled = !busy && loaded && !waits && self.shares_with_guests();
        let label = self.local(if busy {
            "Creating link…"
        } else if share.error.is_some() {
            "Try again"
        } else if share.active(now).is_some() {
            "Create new link"
        } else {
            "Create link"
        });
        let button = action("create-guest-link".into(), label, Tone::Primary, enabled, p);
        let sheet = sheet
            .child(
                div()
                    .flex()
                    .gap(px(10.5))
                    .child(
                        div()
                            .size(px(35.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(p.line))
                            .bg(rgb(p.card))
                            .child(crate::icons::feed("person.badge.plus", 18., p.text)),
                    )
                    .child(
                        note_text(
                            self.local("The guest sees the thread as you do, including command output and the agent's reasoning. Each message they send waits for you."),
                            p.secondary_label(),
                        )
                        .flex_1()
                        .min_w_0(),
                    ),
            )
            .child(
                column(5.25)
                    .child(
                        note_text(state, if loaded { p.text } else { p.muted })
                            .debug_selector(|| "guest-state".into()),
                    )
                    .when(waits, |lines| {
                        lines.child(note_text(self.local(WAITING), p.muted))
                    })
                    .children(share.error.clone().map(|error| refused(error, p))),
            )
            .child(self.loading(button, busy, cx).when(enabled, |button| {
                button.on_click(
                    cx.listener(|app, _, window, cx| app.create_guest_link(window, cx)),
                )
            }));
        (title, sheet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest(id: &str, name: Option<&str>) -> Option<notices::Guest> {
        notices::Guest::read(&json!({
            "id": id, "guestName": name, "expiresAt": "2099-01-01T00:00:00.000Z", "messages": []
        }))
    }

    #[test]
    fn a_made_link_shows_until_someone_uses_or_replaces_it() {
        let shown = |frames: Vec<Option<notices::Guest>>| {
            let mut share = Share::default();
            share.read(guest("old", Some("Ada")));
            share.made = Some(Made {
                url: "https://example.test".into(),
                guest: guest("new", None).unwrap(),
                known: false,
            });
            for frame in frames {
                share.read(frame);
            }
            share.made.is_some()
        };
        assert!(shown(vec![guest("old", Some("Ada"))]));
        assert!(shown(vec![guest("new", None)]));
        assert!(!shown(vec![guest("new", Some("Bo"))]));
        assert!(!shown(vec![guest("new", None), None]));
        assert!(!shown(vec![guest("new", None), guest("other", None)]));
    }
}
