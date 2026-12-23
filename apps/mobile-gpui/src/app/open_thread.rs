//! What the open thread's own screen knows and has asked for, beyond its messages.
use super::*;
use crate::net::thread_actions::{Action, Done, Reply, Request};
use crate::net::thread_detail::{Detail, Stop};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct State {
    thread: Option<(Owner, String)>,
    detail: Option<Arc<Detail>>,
    calls: Vec<(Owner, Request)>,
    pub(super) sheet: Option<thread_sheet::Sheet>,
    pub(super) waited: bool,
    pub(super) settle: Option<gpui::Task<()>>,
    pub(super) git: thread_git::State,
    pub(super) files: thread_files::State,
}

impl State {
    pub(super) fn reopened(&mut self) {
        self.thread = None;
        self.detail = None;
        self.sheet = None;
        self.waited = false;
        self.settle = None;
        self.git.reopened();
        self.files = Default::default();
    }

    pub(super) fn disconnected(&mut self, owner: Owner) {
        self.calls.retain(|(known, _)| *known != owner);
        if self
            .thread
            .as_ref()
            .is_some_and(|(known, _)| *known == owner)
        {
            self.files.disconnected();
        }
    }
}

impl App {
    pub(super) fn receive_detail(
        &mut self,
        owner: Owner,
        id: String,
        detail: Arc<Detail>,
        cx: &mut Context<Self>,
    ) {
        if matches!(&self.screen, Screen::Thread {owner: known, id: open, ..} if *known == owner && *open == id)
        {
            self.open_thread.thread = Some((owner, id));
            let goal = detail.facts.goal.is_some();
            self.open_thread.detail = Some(detail);
            if !goal && self.shows_thread_sheet(thread_sheet::Kind::Goal) {
                self.open_thread.sheet = None;
            }
            self.follow_review(cx);
            self.arrange_review(cx);
        }
    }

    pub(super) fn thread_detail(&self) -> Option<&Arc<Detail>> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        let (known, thread) = self.open_thread.thread.as_ref()?;
        self.open_thread
            .detail
            .as_ref()
            .filter(|_| known == owner && thread == id)
    }

    /// The open thread's environment while it is connected.
    pub(super) fn thread_env(&self) -> Option<&Environment> {
        let Screen::Thread { owner, .. } = &self.screen else {
            return None;
        };
        self.environments
            .iter()
            .find(|env| env.id == *owner && env.status == Status::Connected)
    }

    pub(super) fn operates_thread(&self) -> bool {
        self.thread_env()
            .is_some_and(|env| env.access.read && env.access.operate)
    }

    pub(super) fn waits_for(&self, action: impl Fn(&Action) -> bool) -> bool {
        self.open_thread
            .calls
            .iter()
            .any(|(_, request)| action(&request.action))
    }

    pub(super) fn ask_thread(&mut self, action: Action, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let (owner, thread) = (*owner, id.clone());
        let Some(env) = self.thread_env().filter(|_| self.operates_thread()) else {
            return;
        };
        let request = Request {
            epoch: env.access.epoch,
            thread,
            ends_threads: env.info.as_ref().is_some_and(|info| info.ends_threads),
            action,
        };
        if self.open_thread.calls.iter().any(|(_, r)| *r == request) {
            return;
        }
        let command = Command::ThreadAction(request.clone());
        if self.commands.try_send((owner, command)).is_ok() {
            self.open_thread.calls.push((owner, request));
        } else {
            self.thread_action_failed(&request.action, String::new(), cx);
        }
        cx.notify();
    }

    pub(super) fn receive_thread_action(
        &mut self,
        owner: Owner,
        reply: Reply,
        cx: &mut Context<Self>,
    ) {
        let calls = &mut self.open_thread.calls;
        let Some(index) = calls
            .iter()
            .position(|(known, request)| *known == owner && *request == reply.request)
        else {
            return;
        };
        calls.swap_remove(index);
        let request = reply.request;
        let done = match reply.result {
            Ok(done) => done,
            Err(message) => return self.thread_action_failed(&request.action, message, cx),
        };
        match (request.action, done) {
            (Action::MergeBack { target, .. }, _) => {
                let here = matches!(&self.screen, Screen::Thread {owner: known, id, ..}
                    if *known == owner && *id == request.thread);
                if here {
                    let title = self.thread_title(owner, &target);
                    self.open(owner, target, title, cx);
                }
            }
            (Action::ForceStop { .. }, Done::Releasing) => self.report(
                self.local("Turn stopped; the agent is still shutting down"),
                String::new(),
                cx,
            ),
            (Action::ForceStop { .. }, Done::Shared(count)) => {
                let message = if count == 0 {
                    self.local("It is shared with other working threads. Stop those to free it.")
                } else {
                    self.local_count(
                        "It is shared with {count} working threads. Stop those to free it.",
                        count as i64,
                    )
                };
                let title = self.local("Turn stopped; the agent process kept running");
                self.report(title, message, cx);
            }
            _ => {}
        }
    }

    pub(super) fn thread_title(&self, owner: Owner, id: &str) -> String {
        self.environments
            .iter()
            .filter(|env| env.id == owner)
            .flat_map(|env| &env.rows)
            .find(|row| row.id == id)
            .map(|row| row.title.clone())
            .unwrap_or_default()
    }

    fn thread_action_failed(&self, action: &Action, message: String, cx: &mut Context<Self>) {
        let message = match action {
            Action::Goal { .. }
            | Action::LinkRequest(_)
            | Action::UnlinkRequest(_)
            | Action::WatchRequest { .. }
                if message.is_empty() =>
            {
                self.local("Try again.")
            }
            _ => message,
        };
        let (title, message) = match action {
            Action::MergeBack { .. } => return,
            Action::Stop(Stop::Workflow { .. }) => ("Could not stop workflow", String::new()),
            Action::Stop(_) => ("Could not stop agent", String::new()),
            Action::ForceStop { .. } => ("Could not force stop the agent", String::new()),
            Action::OpenEditor { .. } => {
                let title = self.local("Open in {editor}").replace("{editor}", "Devin");
                return self.report(title, message, cx);
            }
            Action::Goal { .. } => ("Could not update goal", message),
            Action::LinkRequest(_) => (
                self.project_term().pick([
                    "Couldn't link this pull request",
                    "Couldn't link this merge request",
                    "Couldn't link this change request",
                ]),
                message,
            ),
            Action::UnlinkRequest(_) => (
                self.project_term().pick([
                    "Couldn't unlink this pull request",
                    "Couldn't unlink this merge request",
                    "Couldn't unlink this change request",
                ]),
                message,
            ),
            Action::WatchRequest { .. } => ("Couldn't change watching", message),
        };
        self.report(self.local(title), message, cx);
    }

    pub(super) fn stop_agent(
        &mut self,
        stop: Stop,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, message) = if matches!(stop, Stop::Workflow { .. }) {
            ("Stop workflow?", "Every running agent in {label} stops.")
        } else {
            ("Stop agent?", "Stop {label}?")
        };
        let answer = self.ask(
            &self.local(title),
            &self.local(message).replace("{label}", label),
            &self.local("Stop"),
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await {
                let _ = this.update(cx, |app, cx| app.ask_thread(Action::Stop(stop), cx));
            }
        })
        .detach();
    }

    pub(super) fn force_stop(&mut self, run: String, window: &mut Window, cx: &mut Context<Self>) {
        let answer = self.ask(
            &self.local("Force stop the agent?"),
            &self.local("It has not answered Stop. Force stop ends the turn and kills the agent's processes, unless other working threads share them."),
            &self.local("Force stop"),
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await {
                let _ = this.update(cx, |app, cx| app.ask_thread(Action::ForceStop { run }, cx));
            }
        })
        .detach();
    }
}
