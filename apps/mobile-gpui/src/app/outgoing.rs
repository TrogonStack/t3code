use super::*;
use crate::{
    compose::LaunchOptions,
    net::uploads::Files,
    outbox::{Reply, Slot, Snapshot, Ticket},
};
use gpui::Div;
use message_files::{Place, Source};

#[derive(Default)]
pub(super) struct State {
    loaded: std::collections::HashSet<Owner>,
    messages: Vec<Waiting>,
    // Threads whose next message starts a session without the earlier conversation.
    fresh: std::collections::HashSet<(Owner, String)>,
    // Threads whose next message goes out without a compaction before it.
    uncompacted: std::collections::HashSet<(Owner, String)>,
}

struct Waiting {
    owner: Owner,
    reply: Reply,
    ticket: Ticket,
    text: String,
    files: Files,
    context: Vec<serde_json::Value>,
    model: Option<Model>,
    blocks: std::rc::Rc<[transcript::Block]>,
    // The server may already have it, so only the same message may go out again.
    sent: bool,
    progress: Progress,
}

#[derive(PartialEq)]
enum Progress {
    Pending,
    Sending,
    Failed(String),
}

pub(super) const FOLDER_MISSING: &str = "Workspace folder missing";

pub(super) enum Route {
    Live,
    Outbox,
    Blocked(&'static str),
}

impl State {
    pub(super) fn sending(&self, owner: Owner) -> bool {
        self.messages
            .iter()
            .any(|m| m.owner == owner && m.progress == Progress::Sending)
    }

    pub(super) fn disconnected(&mut self, owner: Owner) {
        for message in self.messages.iter_mut().filter(|m| m.owner == owner) {
            if message.progress == Progress::Sending {
                message.progress = Progress::Pending;
                message.sent = true;
            }
        }
    }

    pub(super) fn forget(&mut self, owner: Owner) {
        self.loaded.remove(&owner);
        self.fresh.retain(|(known, _)| *known != owner);
        self.uncompacted.retain(|(known, _)| *known != owner);
        self.messages.retain(|m| m.owner != owner);
    }
}

impl App {
    pub(super) fn route(&self, queue: bool) -> Route {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return Route::Live;
        };
        let env = self.environments.iter().find(|e| e.id == *owner);
        if env
            .is_some_and(|e| e.status == Status::Connected && !(e.access.read && e.access.operate))
        {
            return Route::Blocked(
                "This connection cannot control this task. You can still edit your draft.",
            );
        }
        if self.open_row().is_none_or(|row| !row.writable) {
            return Route::Blocked("This thread is read only.");
        }
        if self.queue.edited().is_none() && self.workspace_missing().is_some() {
            return Route::Blocked(FOLDER_MISSING);
        }
        let held = self
            .outgoing
            .messages
            .iter()
            .any(|m| m.owner == *owner && m.reply.thread == *id);
        if !held && self.destination(queue).is_ok() {
            Route::Live
        } else {
            Route::Outbox
        }
    }

    fn open_thread(&self) -> Option<(Owner, String)> {
        match &self.screen {
            Screen::Thread { owner, id, .. } => Some((*owner, id.clone())),
            _ => None,
        }
    }

    pub(super) fn starts_fresh(&self) -> bool {
        self.open_thread()
            .is_some_and(|thread| self.outgoing.fresh.contains(&thread))
    }

    pub(super) fn start_fresh(&mut self) {
        self.outgoing.fresh.extend(self.open_thread());
    }

    pub(super) fn keep_session(&mut self) {
        if let Some(thread) = self.open_thread() {
            self.outgoing.fresh.remove(&thread);
        }
    }

    pub(super) fn keeps_history(&self) -> bool {
        self.open_thread()
            .is_some_and(|thread| self.outgoing.uncompacted.contains(&thread))
    }

    pub(super) fn keep_history(&mut self, keep: bool) {
        let Some(thread) = self.open_thread() else {
            return;
        };
        if keep {
            self.outgoing.uncompacted.insert(thread);
        } else {
            self.outgoing.uncompacted.remove(&thread);
        }
    }

    /// The tokens a send of `text` would compact first, unless the reader keeps them all.
    pub(super) fn idle_tokens(&self, text: &str) -> Option<u64> {
        let resting = self.queue.state.as_ref()?.resting.as_ref()?;
        if self.starts_fresh() || self.running_turn() || self.has_waiting() {
            return None;
        }
        let (env, _) = self.composer_env()?;
        let model = self.chosen_model(env)?;
        let providers = &env.info.as_ref()?.providers;
        (env.status == Status::Connected)
            .then(|| resting.compacts(&model.instance_id, providers, text, now_ms()))?
    }

    pub(super) fn compacts_first(&self, text: &str) -> bool {
        !self.keeps_history() && self.idle_tokens(text).is_some()
    }

    pub(super) fn hold_reply(&mut self, queue: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let (owner, id) = (*owner, id.clone());
        let text = self.input.read(cx).text();
        if text.trim().is_empty() && self.draft.attachments.is_empty() {
            return;
        }
        let context = self.reply_context(&text);
        let files = self.draft.attachments.clone();
        let environment = self.opened().and_then(|o| o.environment.clone());
        let base = self
            .environments
            .iter()
            .find(|e| e.id == owner && e.session_saved)
            .map(|e| e.base.clone());
        let slot = base.as_deref().map_or(Ok(None), Slot::for_queued_reply);
        let (Some(environment), Ok(Some(slot))) = (environment, slot) else {
            let reason = self.destination(queue).err().unwrap_or("Sending…");
            self.send_error = Some(self.local(reason));
            cx.notify();
            return;
        };
        self.load_waiting(owner);
        let (model, runtime) = self.staged_choices(owner, &id);
        let reply = Reply {
            environment,
            thread: id,
            queue,
            fresh: self.starts_fresh(),
            compact: self.compacts_first(&text),
            created_ms: now_ms(),
            runtime,
        };
        let snapshot = Snapshot {
            text,
            options: LaunchOptions {
                context,
                ..Default::default()
            },
            model,
            files,
        };
        let first = self.transcript.as_ref().is_some_and(Vec::is_empty) && !self.has_waiting();
        if !self.keep_reply(owner, &slot, reply, snapshot) {
            self.send_error = Some(self.local("Could not save the draft on this device."));
            cx.notify();
            return;
        }
        if first {
            self.start_at_top();
        }
        self.follow_end();
        self.keep_session();
        self.keep_history(false);
        self.discard_draft_uploads();
        self.resolve_draft(&Ok(None));
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.reset_input(cx);
        self.prepare_next_reply();
        self.scroll.set_follow_mode(gpui::FollowMode::Tail);
        self.scroll.scroll_to_end();
        self.remeasure_tail();
        self.resume_outbox(owner, cx);
        cx.notify();
    }

    /// Queues a message that was not written in the composer, whose draft stays as it is.
    pub(super) fn queue_text(
        &mut self,
        owner: Owner,
        thread: String,
        text: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let env = self
            .environments
            .iter()
            .find(|e| e.id == owner && e.session_saved);
        let opened = self.opened().filter(|o| o.owner == owner && o.id == thread);
        let environment = opened.and_then(|o| o.environment.clone());
        let slot = env.map(|env| Slot::for_queued_reply(&env.base));
        let (Some(environment), Some(Ok(Some(slot)))) = (environment, slot) else {
            return false;
        };
        let reply = Reply {
            environment,
            thread,
            queue: true,
            fresh: false,
            compact: false,
            created_ms: now_ms(),
            runtime: None,
        };
        let snapshot = Snapshot {
            text,
            options: Default::default(),
            model: None,
            files: Default::default(),
        };
        if !self.keep_reply(owner, &slot, reply, snapshot) {
            return false;
        }
        self.remeasure_tail();
        self.resume_outbox(owner, cx);
        cx.notify();
        true
    }

    /// Saves a reply on this device, where it waits for its turn to go out.
    pub(super) fn keep_reply(
        &mut self,
        owner: Owner,
        slot: &Slot,
        reply: Reply,
        snapshot: Snapshot,
    ) -> bool {
        self.load_waiting(owner);
        let text = snapshot.text.clone();
        let context = snapshot.options.context.clone();
        let (model, files) = (snapshot.model.clone(), snapshot.files.clone());
        let Ok(Some(ticket)) = slot.queue_reply(snapshot, reply.clone()) else {
            return false;
        };
        self.outgoing.messages.push(Waiting {
            owner,
            reply,
            ticket,
            blocks: self.waiting_blocks(&text, &context, &files),
            text,
            files,
            context,
            model,
            sent: false,
            progress: Progress::Pending,
        });
        true
    }

    fn load_waiting(&mut self, owner: Owner) {
        let Some(env) = self
            .environments
            .iter()
            .find(|e| e.id == owner && e.session_saved)
        else {
            return;
        };
        if self.outgoing.loaded.contains(&owner) {
            return;
        }
        let Ok(slots) = Slot::queued_replies(&env.base) else {
            return;
        };
        self.outgoing.loaded.insert(owner);
        for slot in slots {
            let Ok(Some(saved)) = slot.restore() else {
                continue;
            };
            let (Some(reply), Some(ticket)) = (saved.reply, saved.ticket) else {
                continue;
            };
            let blocks = self.waiting_blocks(
                &saved.draft.text,
                &saved.draft.options.context,
                &saved.draft.files,
            );
            self.outgoing.messages.push(Waiting {
                owner,
                reply,
                ticket,
                blocks,
                text: saved.draft.text,
                files: saved.draft.files,
                context: saved.draft.options.context,
                model: saved.draft.model,
                sent: saved.dispatched,
                progress: Progress::Pending,
            });
        }
        self.outgoing.messages.sort_by_key(|m| m.reply.created_ms);
        self.remeasure_tail();
    }

    pub(super) fn resume_replies(&mut self, owner: Owner, cx: &mut Context<Self>) {
        if self.outgoing.sending(owner) {
            return;
        }
        let Some(env) = self.environments.iter().find(|env| env.id == owner) else {
            return;
        };
        if env.draining.is_some()
            || env.status != Status::Connected
            || !env.access.read
            || !env.access.operate
            || (env.rows.is_empty() && env.projects.is_empty())
        {
            return;
        }
        let Some(environment) = env.info.as_ref().and_then(|i| i.environment_id.clone()) else {
            return;
        };
        self.load_waiting(owner);
        let Some(env) = self.environments.iter().find(|env| env.id == owner) else {
            return;
        };
        let mut blocked = std::collections::HashSet::new();
        for message in &mut self.outgoing.messages {
            if message.owner != owner || message.reply.environment != environment {
                continue;
            }
            // Later messages may build on an earlier one, so they wait behind it.
            if message.progress != Progress::Pending || blocked.contains(&message.reply.thread) {
                blocked.insert(message.reply.thread.clone());
                continue;
            }
            let row = env.rows.iter().find(|row| row.id == message.reply.thread);
            if row.is_none_or(|row| !row.writable) {
                message.progress =
                    Progress::Failed("This thread is no longer available for messages.".into());
                blocked.insert(message.reply.thread.clone());
                continue;
            }
            let destination = Destination::Reply {
                id: message.reply.thread.clone(),
                queue: message.reply.queue,
                fresh: message.reply.fresh,
                compact: message.reply.compact,
                files: message.files.clone(),
                context: message.context.clone(),
                model: message.model.clone(),
                runtime: message
                    .reply
                    .runtime
                    .clone()
                    .filter(|mode| row.is_some_and(|row| row.runtime != *mode)),
                ticket: Some(Box::new(message.ticket.clone())),
            };
            let command = Command::Send {
                epoch: env.access.epoch,
                destination,
                text: message.text.clone(),
            };
            if self.commands.try_send((owner, command)).is_ok() {
                message.progress = Progress::Sending;
            }
            break;
        }
        self.remeasure_tail();
        cx.notify();
    }

    pub(super) fn finish_reply(
        &mut self,
        owner: Owner,
        result: Result<Option<String>, String>,
        cx: &mut Context<Self>,
    ) {
        let messages = &mut self.outgoing.messages;
        let Some(index) = messages
            .iter()
            .position(|m| m.owner == owner && m.progress == Progress::Sending)
        else {
            return;
        };
        match result {
            Ok(_) => messages.remove(index).ticket.finish(true),
            Err(error) => {
                messages[index].sent = error.contains("Check the thread");
                messages[index].progress = Progress::Failed(error);
            }
        }
        self.remeasure_tail();
        cx.notify();
    }

    // A message whose delivery was never confirmed is settled once it shows up
    // in the conversation under its own id.
    pub(super) fn settle_replies(&mut self) {
        let rows = &self.media.rows;
        self.outgoing.messages.retain(|m| {
            let delivered = m.progress != Progress::Sending
                && m.sent
                && self.screen.shows(m.owner, &m.reply.thread)
                && rows
                    .values()
                    .any(|row| row.message.as_deref() == Some(&m.ticket.message_id()));
            if delivered {
                m.ticket.finish(true);
            }
            !delivered
        });
    }

    fn waiting(&self, index: usize) -> Option<&Waiting> {
        self.outgoing
            .messages
            .iter()
            .filter(|m| self.screen.shows(m.owner, &m.reply.thread))
            .nth(index)
    }

    pub(super) fn has_waiting(&self) -> bool {
        self.waiting(0).is_some()
    }

    pub(super) fn waits_in(&self, owner: Owner, thread: &str) -> bool {
        let messages = &self.outgoing.messages;
        messages
            .iter()
            .any(|m| m.owner == owner && m.reply.thread == thread)
    }

    fn retry_reply(&mut self, ticket: &str, cx: &mut Context<Self>) {
        let Some(message) = self
            .outgoing
            .messages
            .iter_mut()
            .find(|m| m.ticket.thread == ticket && m.progress != Progress::Sending)
        else {
            return;
        };
        if !message.sent {
            let Ok(ticket) = message.ticket.slot().requeue() else {
                self.send_error = Some(self.local("Could not save the draft on this device."));
                cx.notify();
                return;
            };
            message.ticket = ticket;
        }
        message.progress = Progress::Pending;
        let owner = message.owner;
        self.remeasure_tail();
        self.resume_outbox(owner, cx);
        cx.notify();
    }

    fn edit_reply(&mut self, ticket: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.draft_voice.is_some() || self.draft.picking {
            return;
        }
        let Some(index) = self
            .outgoing
            .messages
            .iter()
            .position(|m| m.ticket.thread == ticket && m.progress != Progress::Sending)
        else {
            return;
        };
        let message = &self.outgoing.messages[index];
        let (text, files, context) = (
            message.text.clone(),
            message.files.clone(),
            message.context.clone(),
        );
        // Taking the message out of the queue before the draft has it could lose it.
        if !self.edit_again(text, files, context, cx) {
            self.alert("Could not edit message", "Please try again.", window, cx);
            return;
        }
        let message = self.outgoing.messages.remove(index);
        message.ticket.finish(true);
        let Reply {
            thread, runtime, ..
        } = message.reply;
        self.restage(message.owner, &thread, message.model, runtime);
        self.remeasure_tail();
        cx.notify();
    }

    pub(super) fn waiting_messages(&mut self, width: f32, cx: &Context<Self>) -> Vec<Div> {
        let p = self.settings.prefs.appearance.palette();
        let mut list = Vec::new();
        let mut starts = false;
        for index in 0.. {
            let Some(message) = self.waiting(index) else {
                break;
            };
            let blocks = message.blocks.clone();
            let id = message.ticket.thread.clone();
            let text = message.text.clone();
            let files = message.files.iter().cloned().map(Source::Waiting).collect();
            let failure = match &message.progress {
                Progress::Failed(error) => Some(self.local(error)),
                _ => None,
            };
            let sending = message.progress == Progress::Sending;
            starts = failure.is_none() && text.trim() != "/compact";
            let editable = !sending && (failure.is_some() || !message.sent);
            let measure = conversation::bubble_measure(width);
            let row = SharedString::from(id.clone());
            let body = (!text.trim().is_empty()).then(|| {
                transcript::message(&blocks, self, &Default::default(), true, measure, cx)
            });
            let place = Place::Above(width * conversation::BUBBLE_PART);
            let (files, body) = self.with_files(files, body, &row, place, cx);
            let above = body.is_some();
            let status = if failure.is_some() {
                "Not sent"
            } else if sending {
                "Sending…"
            } else {
                "Pending"
            };
            let mut meta = conversation::meta_row(true, p).child(
                div()
                    .debug_selector(|| "message-pending".into())
                    .when(failure.is_some(), |d| d.text_color(rgb(p.danger)))
                    .child(self.local(status)),
            );
            if failure.is_some() {
                let ticket = id.clone();
                let label = self.local("Retry");
                meta = meta.child(
                    div()
                        .id("retry-message")
                        .debug_selector(|| "retry-message".into())
                        .role(gpui::Role::Button)
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .text_color(rgb(p.accent))
                        .child(label)
                        .on_click(cx.listener(move |app, _, _, cx| app.retry_reply(&ticket, cx))),
                );
            }
            if editable {
                let ticket = id.clone();
                meta = meta.child(
                    conversation::meta_button(
                        format!("edit-{id}"),
                        self.local("Edit pending message"),
                        crate::icons::pencil(14., p.muted),
                    )
                    .size(px(24.5))
                    .on_click(
                        cx.listener(move |app, _, window, cx| app.edit_reply(&ticket, window, cx)),
                    ),
                );
            }
            if !text.trim().is_empty() {
                meta = meta.child(self.copy_text(id.clone(), text, cx));
            }
            list.push(
                div()
                    .debug_selector(|| "waiting-message".into())
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .items_end()
                    .children(files.map(|d| d.when(above, |d| d.mb(px(7.)))))
                    .children(body.map(|body| conversation::user_bubble(body, p)))
                    .child(meta)
                    .children(failure.map(|error| {
                        div()
                            .max_w(gpui::relative(0.87))
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(rgb(p.danger))
                            .child(error)
                    })),
            );
        }
        list.extend(self.pending_turn(cx).filter(|_| starts));
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use serde_json::json;

    fn connect(app: &mut App, owner: Owner, cx: &mut Context<App>) {
        let env = app.environments.iter_mut().find(|e| e.id == owner).unwrap();
        env.status = Status::Connected;
        env.access = Access {
            read: true,
            operate: true,
            epoch: owner,
            ..Default::default()
        };
        env.rows = vec![ThreadRow {
            id: "a".into(),
            writable: true,
            ..Default::default()
        }];
        let info = crate::environment_settings::Info::decode(
            &json!({"environment":{"environmentId":"env"}}),
        );
        app.apply(owner, Update::Models(vec![], Some(Box::new(info))), cx);
    }

    #[gpui::test]
    fn offline_replies_survive_restart_and_go_out_once_in_order(cx: &mut gpui::TestAppContext) {
        let base = format!("outbox-test:{}", crate::compose::new_id().unwrap());
        let (commands, requests) = async_channel::unbounded();
        let sent = || {
            let mut sent = Vec::new();
            while let Ok((_, command)) = requests.try_recv() {
                if let Command::Send {
                    destination:
                        Destination::Reply {
                            ticket: Some(ticket),
                            ..
                        },
                    text,
                    ..
                } = command
                {
                    sent.push((text, ticket.message_id()));
                }
            }
            sent
        };
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(800.)));
            let mut app = App::new(commands, window, cx);
            app.environments.push(Environment::new(1, base.clone()));
            connect(&mut app, 1, cx);
            app.open(1, "a".into(), "Chat".into(), cx);
            app.apply(1, Update::Transcript("a".into(), vec![]), cx);
            app.apply(1, Update::Failed("Connection lost".into()), cx);
            app
        });
        for text in ["one", "two"] {
            draw(cx);
            tap(cx, "message-input");
            cx.simulate_input(text);
            draw(cx);
            tap(cx, "send");
        }
        assert!(cx.debug_bounds("waiting-message").is_some());
        assert!(sent().is_empty());

        view.update(cx, |app, cx| {
            app.remove_environment(1, cx);
            app.environments.push(Environment::new(2, base.clone()));
            connect(app, 2, cx);
        });
        let first = sent();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, "one");

        view.update(cx, |app, cx| {
            app.apply(2, Update::Failed("Connection lost".into()), cx);
            connect(app, 2, cx);
        });
        assert_eq!(sent(), first, "the server drops a repeat of the same id");

        view.update(cx, |app, cx| app.apply(2, Update::Sent(Ok(None)), cx));
        let second = sent();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].0, "two");
        assert_ne!(second[0].1, first[0].1);

        view.update(cx, |app, cx| {
            app.apply(2, Update::Sent(Ok(None)), cx);
            app.apply(2, Update::Failed("Connection lost".into()), cx);
            connect(app, 2, cx);
        });
        assert!(sent().is_empty());
        assert!(Slot::queued_replies(&base).unwrap().is_empty());
    }
}
