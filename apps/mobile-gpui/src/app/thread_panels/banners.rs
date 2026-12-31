//! What stands around the composer without being part of the conversation: the state of the
//! thread, its guest link, its side chats, and the requests of the threads below it.
use super::*;
use crate::app::{
    appearance::rows::wake_time,
    conversation::{BUBBLE_PART, bubble_measure},
    message_files::{Place, Source},
    popup::Kind,
    user_message::guest_color,
};
use crate::net::notices::{ChildApprovals, GuestMessage};
use crate::shell_model::{open_thread::Ask, timestamp_ms};

const STATUS: &str = "status";
const SHARE: &str = "guest-share";
const GUEST: &str = "guest-message";
const CHILD: &str = "child-approval";
const DELETE: &str = "delete-side-chat";
const FOREVER_MS: i64 = 253_402_300_799_000;
const STOP_WAIT_MS: i64 = 10_000;
const MINUTE_MS: i64 = 60_000;

#[derive(Clone, Copy, PartialEq)]
enum Change {
    Stop,
    Wake,
    Unsettle,
    Dismiss,
}

struct Line {
    id: &'static str,
    icon: &'static str,
    label: String,
    /// What the line says to a screen reader when it opens something.
    opens: Option<String>,
    change: Change,
    verb: String,
    spoken: String,
}

impl App {
    fn status_pending(&self) -> bool {
        self.busy(STATUS) || self.panels.stopped.is_some()
    }

    /// Whether the usage limit card shows the snooze of this thread instead of its own line.
    pub(super) fn limit_snoozes(&self) -> bool {
        let notices = &self.panels.notices;
        let (Some(limit), Some(recovery)) = (&notices.limit, &notices.recovery) else {
            return false;
        };
        let reset = timestamp_ms(&recovery.reset_at);
        let same = |at: &Option<String>| at.as_deref().and_then(timestamp_ms) == reset;
        recovery.snooze
            && reset.is_some()
            && recovery.run == limit.run
            && same(&limit.reset_at)
            && same(&notices.snoozed_until)
    }

    fn lifecycle(&self, now: i64) -> Option<Change> {
        self.panel_env()?.info.as_ref()?;
        let row = &self.panels.notices.row;
        if !self.panels.notices.known {
            None
        } else if row.snoozed(now) && !self.limit_snoozes() {
            Some(Change::Wake)
        } else if row.placement.settled {
            Some(Change::Unsettle)
        } else {
            let unseen = row.shows_woke(now) && row.woke_ms(now) > row.completed_ms;
            unseen.then_some(Change::Dismiss)
        }
    }

    fn lifecycle_line(&self, now: i64) -> Option<Line> {
        let change = self.lifecycle(now)?;
        let pending = self.status_pending();
        let (icon, label, verb, doing) = match change {
            Change::Wake => {
                let until = self.panels.notices.row.snoozed_until_ms;
                let label = match until.filter(|until| *until < FOREVER_MS) {
                    Some(until) => self
                        .local("Snoozed, {time} left")
                        .replace("{time}", &wake_time(until, now)),
                    None => self.local("Snoozed"),
                };
                ("alarm", label, "Wake now", "Waking...")
            }
            Change::Unsettle => (
                "checkmark.circle",
                self.local("Settled"),
                "Un-settle",
                "Un-settling...",
            ),
            _ => (
                "alarm",
                self.local("Woke from snooze"),
                "Dismiss",
                "Dismissing...",
            ),
        };
        Some(Line {
            id: "thread-lifecycle",
            icon,
            label,
            opens: None,
            change,
            verb: self.local(if pending { doing } else { verb }),
            spoken: self.local(verb),
        })
    }

    fn status_lines(&self) -> Vec<Line> {
        if self.transcript.is_none() {
            return vec![];
        }
        let background = self.background_title().map(|(waiting, title)| Line {
            id: "background-work",
            icon: if waiting { "person.2" } else { "terminal" },
            opens: Some(self.background_label(&title)),
            label: title,
            change: Change::Stop,
            verb: self.local(if self.status_pending() {
                "Stopping..."
            } else {
                "Stop"
            }),
            spoken: self.local("Stop background work"),
        });
        background
            .into_iter()
            .chain(self.lifecycle_line(now_ms()))
            .collect()
    }

    fn status_line(&self, line: Line, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let enabled = self.panel_operates() && !self.status_pending();
        let change = line.change;
        let label = div()
            .id(line.id)
            .debug_selector(|| line.id.into())
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(5.25))
            .child(crate::icons::feed(line.icon, 13., p.muted))
            .child(small(line.label, p.muted).min_w_0().truncate())
            .when_some(line.opens, |label, spoken| {
                label
                    .role(gpui::Role::Button)
                    .aria_label(spoken)
                    .on_click(cx.listener(|app, _, window, cx| {
                        window.dismiss_virtual_keyboard();
                        app.open_work(window, cx);
                    }))
            });
        let id = format!("{}-action", line.id);
        div()
            .mb(px(10.5))
            .px(px(3.5))
            .py(px(3.5))
            .flex()
            .items_center()
            .gap(px(5.25))
            .font_weight(crate::MEDIUM)
            .child(label)
            .child(small("·".into(), p.muted).flex_none())
            .child(
                small(line.verb, p.text)
                    .flex_none()
                    .id(id.clone())
                    .debug_selector(|| id)
                    .role(gpui::Role::Button)
                    .aria_label(line.spoken)
                    .when(!enabled, |action| action.opacity(0.5))
                    .when(enabled, |action| {
                        action.on_click(cx.listener(move |app, _, _, cx| {
                            app.change_status(change, cx);
                        }))
                    }),
            )
    }

    fn change_status(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some((owner, thread)) = self.panel_target() else {
            return;
        };
        if self.status_pending() || !self.panel_operates() {
            return;
        }
        let now = now_ms();
        let notices = self.panels.notices.clone();
        let command = match change {
            Change::Stop if self.features().is_some_and(|f| f.stops_threads) => {
                json!({"type": "thread.stop", "threadId": thread})
            }
            Change::Stop => {
                json!({"type": "run.interrupt", "threadId": thread, "runId": notices.active_run})
            }
            Change::Wake => match &notices.recovery {
                Some(recovery)
                    if recovery.snooze
                        && notices.latest_run.as_ref() == Some(&recovery.run)
                        && notices.snoozed_until.as_deref().and_then(timestamp_ms)
                            == timestamp_ms(&recovery.reset_at) =>
                {
                    json!({
                        "type": "thread.metadata.update",
                        "threadId": thread,
                        "limitRecovery": {
                            "runId": recovery.run,
                            "resetAt": recovery.reset_at,
                            "snooze": false,
                        },
                    })
                }
                _ => json!({"type": "thread.unsnooze", "threadId": thread, "reason": "user"}),
            },
            Change::Unsettle => {
                json!({"type": "thread.unsettle", "threadId": thread, "reason": "user"})
            }
            Change::Dismiss => {
                let seen = crate::usage_data::iso_from_ms(notices.row.woke_ms(now).unwrap_or(now));
                json!({"type": "thread.visit", "threadId": thread, "visitedAt": seen})
            }
        };
        let tasks: Vec<_> = notices.tasks.iter().map(|task| task.id.clone()).collect();
        let call = (owner, Method::Dispatch, command);
        self.run(
            STATUS,
            call,
            cx,
            move |app, answer, window, cx| match answer {
                Err(error) => app.complain("Could not update thread", &error, window, cx),
                Ok(_) if change == Change::Stop => {
                    app.panels.stopped = Some((tasks, now_ms() + STOP_WAIT_MS));
                    app.forget_stopped();
                    app.set_clock(cx);
                }
                Ok(_) => {}
            },
        );
    }

    /// Stop answers before the work ends, so the button stays busy until the work it stopped
    /// is gone or has had its time.
    pub(super) fn forget_stopped(&mut self) {
        let now = now_ms();
        let tasks = &self.panels.notices.tasks;
        if self.panels.stopped.as_ref().is_some_and(|(ids, until)| {
            *until <= now || !tasks.iter().any(|task| ids.contains(&task.id))
        }) {
            self.panels.stopped = None;
        }
    }

    /// Wakes the screen when one of the texts that depend on the time is due to change.
    pub(super) fn set_clock(&mut self, cx: &mut Context<Self>) {
        let now = now_ms();
        let notices = &self.panels.notices;
        let until = notices.row.snoozed_until_ms;
        let minute = notices
            .row
            .snoozed(now)
            .then_some(now + MINUTE_MS)
            .filter(|_| until.is_some_and(|until| until < FOREVER_MS));
        let reset = notices
            .limit
            .as_ref()
            .and_then(|limit| limit.reset_at.as_deref());
        let next = [
            minute,
            until.map(|until| until + 50),
            reset.and_then(timestamp_ms),
            notices.guest.as_ref().and_then(|guest| guest.expires_ms),
            self.panels.stopped.as_ref().map(|(_, until)| *until),
        ]
        .into_iter()
        .flatten()
        .filter(|at| *at > now)
        .min();
        self.panels.clock = next.map(|at| {
            let wait = (at - now).clamp(1, 60 * MINUTE_MS) as u64;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(wait))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.forget_stopped();
                    app.remeasure_tail();
                    app.set_clock(cx);
                    cx.notify();
                });
            })
        });
    }

    pub(in crate::app) fn has_feed_tail(&self) -> bool {
        let notices = &self.panels.notices;
        let guests = notices.guest.as_ref();
        guests.is_some_and(|guest| !guest.waiting.is_empty())
            || self.workspace_missing().is_some()
            || self.transcript.is_some()
                && (!notices.tasks.is_empty() || self.lifecycle(now_ms()).is_some())
    }

    /// What follows the last message in the conversation itself.
    pub(in crate::app) fn feed_tail(&mut self, width: f32, cx: &Context<Self>) -> Vec<Div> {
        let guest = self.panels.notices.guest.clone();
        let mut rows = Vec::new();
        if let Some(guest) = guest {
            let name = guest.name.unwrap_or_else(|| self.local("Guest"));
            for message in &guest.waiting {
                rows.push(self.guest_message(&name, message, width, cx));
            }
        }
        rows.extend(self.pending_handoff(cx));
        let lines = self.status_lines();
        rows.extend(lines.into_iter().map(|line| self.status_line(line, cx)));
        rows.extend(self.missing_workspace(cx));
        rows
    }

    fn guest_message(
        &mut self,
        name: &str,
        message: &GuestMessage,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let edge = if p.light {
            tint(0xe12afb, 0.5)
        } else {
            tint(guest_color(false), 0.4)
        };
        let files = message.files.iter().cloned().map(Source::Sent).collect();
        let row = SharedString::from(message.id.clone());
        let text = (!message.text.trim().is_empty()).then(|| {
            div()
                .text_size(px(16.))
                .line_height(px(23.))
                .text_color(rgb(p.text))
                .child(message.text.clone())
        });
        let place = Place::Reply(bubble_measure(width));
        let (files, text) = self.with_files(files, text, &row, place, cx);
        let bubble = div()
            .debug_selector(|| "guest-message".into())
            .max_w(gpui::relative(BUBBLE_PART))
            .px(px(12.25))
            .py(px(8.75))
            .rounded(px(20.))
            .border_1()
            .border_dashed()
            .border_color(edge)
            .children(text)
            .children(files.map(|files| files.mt(px(5.25))));
        let busy = self.busy(GUEST);
        let button = |id: &str, label: &str, spoken: &str, tone, send: bool| {
            let message = message.id.clone();
            compact(id, self.local(label), tone, !busy, p)
                .aria_label(self.local(spoken).replace("{guestName}", name))
                .when(!busy, |button| {
                    button.on_click(cx.listener(move |app, _, _, cx| {
                        app.answer_guest(&message, send, cx);
                    }))
                })
        };
        div()
            .pb(px(17.5))
            .flex()
            .flex_col()
            .items_end()
            .child(
                div()
                    .id("guest-name")
                    .aria_label(self.local("{name} (guest)").replace("{name}", name))
                    .mb(px(3.5))
                    .pr(px(3.5))
                    .max_w_full()
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(crate::MEDIUM)
                    .text_color(rgb(guest_color(p.light)))
                    .child(name.to_owned()),
            )
            .child(bubble)
            .when(self.panel_operates(), |row| {
                row.child(
                    div()
                        .mt(px(5.25))
                        .flex()
                        .gap(px(7.))
                        .child(button(
                            "dismiss-guest-message",
                            "Dismiss",
                            "Dismiss message from {guestName}",
                            Tone::Secondary,
                            false,
                        ))
                        .child(button(
                            "send-guest-message",
                            "Send",
                            "Send message from {guestName}",
                            Tone::Primary,
                            true,
                        )),
                )
            })
    }

    fn answer_guest(&mut self, message: &str, send: bool, cx: &mut Context<Self>) {
        let Some((_, thread)) = self.panel_target() else {
            return;
        };
        if !send {
            let command = json!({
                "type": "thread.guest-message.dismiss",
                "threadId": thread,
                "guestMessageId": message,
            });
            return self.dispatch(GUEST, command, "Could not dismiss guest message", cx);
        }
        let Ok(id) = crate::compose::new_id() else {
            return;
        };
        let command = json!({
            "type": "message.dispatch",
            "commandId": id,
            "messageId": id,
            "threadId": thread,
            "guestMessageId": message,
            "text": "",
            "attachments": [],
            "dispatchMode": {"type": "queue_after_active"},
            "createdBy": "user",
            "creationSource": "mobile",
        });
        self.dispatch(GUEST, command, "Could not send guest message", cx);
    }

    /// The banners between the conversation and the composer, in the order they are stacked.
    pub(in crate::app) fn thread_banners(
        &self,
        room: f32,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let plain =
            |id: &'static str, banner: Option<Div>| banner.map(|banner| banner.flex_none().id(id));
        [
            plain("handoff-banner", self.handoff_banner(cx)),
            plain("limit-banner", self.limit_banner(cx)),
            self.child_approvals(room, cx),
            plain("guest-bar", self.guest_bar(cx)),
            plain("side-chats-bar", self.side_chats_bar(cx)),
        ]
        .into_iter()
        .flatten()
        .chain(self.command_notices(room, cx))
        .collect()
    }

    fn child_approvals(&self, room: f32, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let below = &self.panels.notices.approvals;
        if below.iter().all(|child| child.requests.is_empty()) {
            return None;
        }
        let cards = below
            .iter()
            .flat_map(|child| child.requests.iter().map(move |request| (child, request)));
        Some(
            div()
                .id("child-approvals")
                .debug_selector(|| "child-approvals".into())
                .min_h_0()
                .max_h(px((room / 2.).min(320.)))
                .overflow_y_scroll()
                .children(cards.map(|(child, request)| self.child_approval(child, request, cx))),
        )
    }

    fn child_approval(
        &self,
        child: &ChildApprovals,
        request: &crate::net::requests::Approval,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let refusal = self.panels.refusal.as_ref();
        let error = refusal.filter(|(id, _)| *id == request.id);
        column(7.)
            .mx(px(12.25))
            .my(px(7.))
            .child(
                note_text(
                    self.local("Approval from {title}")
                        .replace("{title}", &child.title),
                    p.text,
                )
                .font_weight(gpui::FontWeight::BOLD),
            )
            .child(self.approval_card(request, Some(&child.thread), cx))
            .children(error.map(|(_, message)| refused(message.clone(), p)))
            .id(SharedString::from(request.id.clone()))
    }

    /// Whether the approval of a thread below this one can be answered now.
    pub(in crate::app) fn may_answer_below(&self) -> bool {
        self.panel_operates() && !self.busy(CHILD)
    }

    pub(in crate::app) fn answer_below(
        &mut self,
        thread: &str,
        request: &str,
        decision: &str,
        cx: &mut Context<Self>,
    ) {
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        if !self.may_answer_below() {
            return;
        }
        self.panels.refusal = None;
        let request = request.to_owned();
        let command = json!({
            "type": "runtime-request.respond",
            "threadId": thread,
            "requestId": request,
            "decision": decision,
        });
        let call = (owner, Method::Dispatch, command);
        self.run(CHILD, call, cx, move |app, answer, _, _| {
            if let Err(error) = answer {
                let message = match error.text() {
                    Some(text) => text.to_owned(),
                    None => app.local("Failed to submit approval decision."),
                };
                app.panels.refusal = Some((request, message));
            }
        });
    }

    fn guest_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let guest = self.panels.notices.guest.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let label = if guest.expires_ms.is_some_and(|at| at <= now_ms()) {
            self.local("Guest link expired")
        } else {
            match &guest.name {
                Some(name) => self
                    .local("{guestName} is a guest")
                    .replace("{guestName}", name),
                None => self.local("Guest link active"),
            }
        };
        let enabled = self.panel_operates() && !self.busy(SHARE);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(14.))
                .pb(px(7.))
                .child(
                    div()
                        .id("guest-bar")
                        .debug_selector(|| "guest-bar".into())
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(crate::icons::feed("person.2", 12., p.muted))
                        .child(small(label.clone(), p.muted).flex_1().min_w_0().truncate())
                        .when(self.shares_with_guests(), |bar| {
                            bar.role(gpui::Role::Button).aria_label(label).on_click(
                                cx.listener(|app, _, window, cx| app.open_guest_share(window, cx)),
                            )
                        }),
                )
                .child(
                    compact(
                        "stop-sharing",
                        self.local("Stop sharing"),
                        Tone::Text,
                        enabled,
                        p,
                    )
                    .when(enabled, |button| {
                        button.on_click(
                            cx.listener(|app, _, window, cx| app.stop_sharing(window, cx)),
                        )
                    }),
                ),
        )
    }

    fn stop_sharing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, thread)) = self.panel_target() else {
            return;
        };
        let title = self.local("Stop sharing?");
        let message = self.local("The guest loses access and the link stops working.");
        let accept = self.local("Stop sharing");
        self.confirm(
            (&title, &message),
            &accept,
            window,
            cx,
            move |app, _, cx| {
                let command = json!({"type": "thread.guest-share.close", "threadId": thread});
                app.dispatch(SHARE, command, "Could not stop sharing", cx);
            },
        );
    }

    fn side_chats_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let chats = &self.panels.notices.side_chats;
        if chats.is_empty() {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let pills = chats.iter().map(|chat| {
            let dot = match chat.ask {
                Some(Ask::Approval) => Some(p.warning),
                Some(Ask::Input) => Some(if p.light { 0x4f39f6 } else { 0xa3b3ff }),
                None => None,
            };
            let spoken = match chat.ask {
                Some(Ask::Approval) => "Open side chat {title}, needs approval",
                Some(Ask::Input) => "Open side chat {title}, needs input",
                None => "Open side chat {title}",
            };
            let (id, title) = (chat.id.clone(), chat.title.clone());
            let name = format!("side-chat-{id}");
            let pill = div()
                .id(name.clone())
                .debug_selector(|| name)
                .role(gpui::Role::Button)
                .aria_label(self.local(spoken).replace("{title}", &title))
                .flex_none()
                .max_w(px(168.))
                .flex()
                .items_center()
                .gap(px(5.25))
                .px(px(8.75))
                .py(px(3.5))
                .rounded_full()
                .bg(rgb(p.subtle))
                .children(dot.map(|color| {
                    div()
                        .flex_none()
                        .size(px(5.25))
                        .rounded_full()
                        .bg(rgb(color))
                }))
                .child(small(title.clone(), p.text).min_w_0().truncate())
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.open_here(id.clone(), title.clone(), cx);
                }));
            self.opens_popup(pill, Kind::SideChat(chat.id.clone()), true, cx)
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .py(px(7.))
                .pl(px(14.))
                .bg(rgb(p.bg))
                .child(crate::icons::feed(
                    "bubble.left.and.bubble.right",
                    12.,
                    p.muted,
                ))
                .child(small(self.local("Side chats"), p.muted).flex_none())
                .child(
                    div()
                        .id("side-chats")
                        .flex_1()
                        .min_w_0()
                        .overflow_x_scroll()
                        .flex()
                        .gap(px(3.5))
                        .pr(px(14.))
                        .children(pills),
                ),
        )
    }

    pub(in crate::app) fn delete_side_chat(
        &mut self,
        chat: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let failure = "Could not delete thread";
        if !self.panel_operates() {
            let message = self.local("This connection cannot change threads.");
            return self.alert_text(&self.local(failure), &message, window, cx);
        }
        let chats = &self.panels.notices.side_chats;
        let Some(chat) = chats.iter().find(|shown| shown.id == chat).cloned() else {
            return;
        };
        let title = self.local("Delete thread?");
        let message = self
            .local("“{title}” will be permanently deleted, including its terminal history.")
            .replace("{title}", &chat.title);
        let accept = self.local("Delete");
        self.confirm(
            (&title, &message),
            &accept,
            window,
            cx,
            move |app, _, cx| {
                let command = json!({"type": "thread.delete", "threadId": chat.id});
                app.dispatch(DELETE, command, failure, cx);
            },
        );
    }
}
