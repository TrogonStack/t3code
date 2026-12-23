//! `/side` and `/btw` ask their question in a fork that stays below the thread.
use super::*;
use crate::{
    compose::LaunchOptions,
    net::uploads::Files,
    outbox::{Reply, Slot, Snapshot},
    shell_model::ThreadRow,
};
use std::time::Duration;

type Thread = (Owner, String);

#[derive(Default)]
pub(super) struct State {
    asking: Option<Thread>,
    /// Forks that may exist without an answer, so asking again uses the same one.
    unanswered: HashMap<Thread, Fork>,
}

#[derive(Clone)]
struct Fork {
    command: String,
    target: String,
}

struct Question {
    source: Thread,
    typed: String,
    slot: Slot,
    draft: Option<Slot>,
    reply: Reply,
    snapshot: Snapshot,
}

fn blank(c: char) -> bool {
    c.is_whitespace() && c != '\n'
}

/// The question in `/side question`, or `None` when the text is not that command.
fn question(text: &str) -> Option<&str> {
    fn after<'a>(text: &'a str, name: &str) -> Option<&'a str> {
        let rest = text.get(name.len()..)?;
        let named = text.get(..name.len())?.eq_ignore_ascii_case(name);
        (named && (rest.is_empty() || rest.starts_with(char::is_whitespace))).then_some(rest)
    }
    let text = text.trim();
    if let Some(rest) = after(text, "/side") {
        return Some(rest.trim());
    }
    let mut rest = after(text, "/btw")?;
    while let Some(next) = after(rest.trim_start_matches(blank), "/btw") {
        rest = next;
    }
    Some(rest.trim())
}

fn refusal(
    row: Option<&ThreadRow>,
    supported: Option<bool>,
    preparing: bool,
) -> Option<&'static str> {
    match (row, supported) {
        (Some(row), _) if row.side_chat => Some("Side chats cannot start side chats."),
        (Some(row), _) if row.subagent => Some("Subagent threads cannot start side chats."),
        (None, _) | (_, None) => Some("Side chats are not ready yet. Try again in a moment."),
        (_, Some(false)) => Some("Update this environment's {product} server to use side chats."),
        (Some(row), _) if preparing && row.worktree.is_none() => {
            Some("Available once the thread's worktree is set up.")
        }
        _ => None,
    }
}

impl App {
    fn side_chat_refusal(&self) -> Option<&'static str> {
        let queue = self.queue.state.as_ref();
        refusal(
            self.open_row(),
            self.features().map(|features| features.side_chats),
            queue.is_some_and(|state| state.preparing_worktree),
        )
    }

    pub(in crate::app) fn offers_side_chat(&self) -> bool {
        self.opened().is_some_and(|opened| opened.operate)
            && self.queue.edited().is_none()
            && self.queue.state.as_ref().is_none_or(|state| {
                state.requests.approvals.is_empty() && state.requests.inputs.is_empty()
            })
            && self.side_chat_refusal().is_none()
    }

    /// A message that already waits cannot move to another thread.
    pub(in crate::app) fn refuses_side_edit(
        &self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if question(text).is_none() {
            return false;
        }
        let message = self
            .local("A queued message can't move to a side chat. Remove {side} or {btw} to save it.")
            .replace("{side}", "/side")
            .replace("{btw}", "/btw");
        let title = self.local("Queued message not updated");
        self.alert_text(&title, &message, window, cx);
        true
    }

    /// Handles the message as a question for a side chat, if it is one.
    pub(in crate::app) fn ask_aside(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return false;
        };
        let source = (*owner, id.clone());
        let asking = &self.panels.commands.side_chats.asking;
        if asking.as_ref() == Some(&source) {
            return true;
        }
        let typed = self.input.read(cx).text();
        // Sending answers a waiting approval, so the command is plain text there.
        if !self.approvals().is_empty() {
            return false;
        }
        let Some(prompt) = question(&typed) else {
            return false;
        };
        if asking.is_some() {
            return true;
        }
        if let Some(reason) = self.side_chat_refusal() {
            let title = self.local("Side chat not started");
            let reason = self.local(reason).replace("{product}", "T3 Code");
            self.alert_text(&title, &reason, window, cx);
            return true;
        }
        let context = self.reply_context(prompt);
        let files: Files = self.draft.attachments.clone();
        if prompt.is_empty() && files.is_empty() && context.is_empty() {
            let title = self.local("Ask a side question");
            let message = self
                .local("Type the question after {command}, then send it.")
                .replace("{command}", "/side");
            self.alert_text(&title, &message, window, cx);
            return true;
        }
        if let Some(refusal) = self.model_refusal() {
            self.send_error = Some(refusal);
            cx.notify();
            return true;
        }
        let env = self.environments.iter().find(|env| env.id == source.0);
        let slot = env
            .filter(|env| env.session_saved)
            .and_then(|env| Slot::for_queued_reply(&env.base).ok().flatten());
        let environment = self.opened().and_then(|opened| opened.environment.clone());
        let known = self.panels.commands.side_chats.unanswered.get(&source);
        let fork = known.cloned().or_else(|| {
            Some(Fork {
                command: crate::compose::new_id().ok()?,
                target: crate::compose::new_id().ok()?,
            })
        });
        let (Some(slot), Some(environment), Some(fork)) = (slot, environment, fork) else {
            self.send_error = Some(self.local("Could not start a side chat."));
            cx.notify();
            return true;
        };
        let (model, runtime) = self.staged_choices(source.0, &source.1);
        let question = Question {
            reply: Reply {
                environment,
                thread: fork.target.clone(),
                queue: false,
                fresh: false,
                compact: false,
                created_ms: now_ms(),
                runtime,
            },
            snapshot: Snapshot {
                text: prompt.to_owned(),
                options: LaunchOptions {
                    context,
                    ..Default::default()
                },
                model,
                files,
            },
            draft: self.draft.reply_slot.clone(),
            source,
            typed,
            slot,
        };
        self.send_error = None;
        self.start_side_chat(fork, question, window, cx);
        true
    }

    fn start_side_chat(
        &mut self,
        fork: Fork,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = question.source.clone();
        let title = self.local("Side chat");
        let command = json!({
            "type": "thread.fork",
            "commandId": fork.command,
            "createdBy": "user",
            "creationSource": "mobile",
            "sourceThreadId": source.1,
            "targetThreadId": fork.target,
            "sourcePoint": {"type": "latest_stable"},
            "sideChat": true,
            "title": title,
        });
        let rx = self.call_on(source.0, Method::Dispatch, command);
        let side_chats = &mut self.panels.commands.side_chats;
        side_chats.asking = Some(source.clone());
        side_chats.unanswered.insert(source.clone(), fork.clone());
        let window = window.window_handle();
        cx.spawn(async move |this, cx| {
            let answer = match rx {
                Some(rx) => rx.recv().await.unwrap_or_else(|_| Err(Failure::default())),
                None => Err(Failure::default()),
            };
            let mut arrived = false;
            if answer.is_ok() {
                for _ in 0..50 {
                    arrived = this
                        .update(cx, |app, _| {
                            app.environments.iter().any(|env| {
                                env.id == source.0
                                    && env.rows.iter().any(|row| row.id == fork.target)
                            })
                        })
                        .unwrap_or(true);
                    if arrived {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(40))
                        .await;
                }
            }
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |app, cx| {
                    let side_chats = &mut app.panels.commands.side_chats;
                    side_chats.asking = None;
                    let failure =
                        match &answer {
                            Ok(_) if arrived => None,
                            Ok(_) => Some(app.local(
                                "The side chat was created, but it did not reach this device.",
                            )),
                            Err(error) => {
                                if error.text().is_some() {
                                    side_chats.unanswered.remove(&source);
                                }
                                Some(app.local("Could not start a side chat."))
                            }
                        };
                    match failure {
                        Some(failure) => app.side_chat_failed(&source, failure, window, cx),
                        None => app.move_aside(question, title, window, cx),
                    }
                })
            });
        })
        .detach();
        cx.notify();
    }

    fn side_chat_failed(
        &mut self,
        (owner, thread): &Thread,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.screen.shows(*owner, thread) {
            self.send_error = Some(message);
            cx.notify();
        } else {
            let title = self.local("Side chat not started");
            self.alert_text(&title, &message, window, cx);
        }
    }

    fn move_aside(
        &mut self,
        question: Question,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (owner, source) = &question.source;
        let (owner, target) = (*owner, question.reply.thread.clone());
        let here = self.screen.shows(owner, source);
        if !self.keep_reply(owner, &question.slot, question.reply, question.snapshot) {
            let failure = self.local("Could not save the draft on this device.");
            return self.side_chat_failed(&question.source, failure, window, cx);
        }
        let side_chats = &mut self.panels.commands.side_chats;
        side_chats.unanswered.remove(&question.source);
        if !here {
            let saved = question.draft.as_ref();
            let left = saved.and_then(|slot| Some((slot, slot.restore().ok()??)));
            if let Some((slot, _)) = left.filter(|(_, left)| left.draft.text == question.typed)
                && slot.remove_moved_draft().is_err()
            {
                self.save_warning = Some("Could not remove the saved draft.".into());
            }
        } else if self.input.read(cx).text() == question.typed {
            self.discard_draft_uploads();
            self.resolve_draft(&Ok(None));
            window.dismiss_virtual_keyboard();
            window.blur(cx);
            self.reset_input(cx);
            self.prepare_next_reply();
        }
        self.resume_outbox(owner, cx);
        if here {
            self.open(owner, target, title, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_leading_command_asks_aside() {
        assert_eq!(question(" /side why now? "), Some("why now?"));
        assert_eq!(question("/BTW\nwhy\nnow"), Some("why\nnow"));
        assert_eq!(question("/btw /btw  /btw why"), Some("why"));
        assert_eq!(question("/btw\n/btw why"), Some("/btw why"));
        assert_eq!(question("/side"), Some(""));
        assert_eq!(question("/sideways"), None);
        assert_eq!(question("ask /side why"), None);
        assert_eq!(question("/sidé"), None);
    }

    #[test]
    fn nested_and_unsupported_side_chats_are_refused() {
        let row = ThreadRow::default();
        assert_eq!(refusal(Some(&row), Some(true), false), None);
        assert!(refusal(Some(&row), Some(true), true).is_some());
        assert!(refusal(Some(&row), Some(false), false).is_some());
        assert!(refusal(Some(&row), None, false).is_some());
        let ready = ThreadRow {
            worktree: Some("/w".into()),
            ..ThreadRow::default()
        };
        assert_eq!(refusal(Some(&ready), Some(true), true), None);
        for row in [
            ThreadRow {
                side_chat: true,
                ..ThreadRow::default()
            },
            ThreadRow {
                subagent: true,
                ..ThreadRow::default()
            },
        ] {
            assert!(refusal(Some(&row), Some(true), false).is_some());
        }
    }
}
