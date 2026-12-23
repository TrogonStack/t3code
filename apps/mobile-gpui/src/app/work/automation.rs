use super::*;
use crate::net::{
    feed::{Answer, Ask},
    transcript::Sender,
};

/// The names of the scheduled tasks that wrote into this thread.
#[derive(Default)]
pub(super) struct State {
    /// The connection that the reader below listens on.
    followed: Option<(Owner, u64)>,
    reader: Option<gpui::Task<()>>,
    titles: HashMap<String, String>,
}

impl App {
    pub(in crate::app) fn task_title(&self, task: &str) -> Option<&str> {
        self.work.automation.titles.get(task).map(String::as_str)
    }

    pub(super) fn follow_automations(&mut self, cx: &mut Context<Self>) {
        let state = &self.work.automation;
        let scope = self
            .media_scope()
            .map(|(env, _)| (env.id, env.access.epoch));
        let unchanged = scope == state.followed;
        let written =
            |x: &crate::net::transcript::Extras| matches!(x.sender, Some(Sender::Automation(_)));
        if unchanged || !self.media.rows.values().any(written) {
            return;
        }
        self.work.automation.followed = scope;
        let (reply, answers) = async_channel::unbounded();
        if !self.ask_feed(Ask::Tasks, reply) {
            return;
        }
        self.work.automation.reader = Some(cx.spawn(async move |this, cx| {
            while let Ok(Answer::Item(value)) = answers.recv().await {
                let tasks = value["tasks"].as_array().into_iter().flatten();
                let titles = tasks
                    .filter_map(|task| {
                        let title = task["title"].as_str()?;
                        Some((task["id"].as_str()?.to_owned(), title.to_owned()))
                    })
                    .collect();
                let told = this.update(cx, |app, cx| {
                    app.work.automation.titles = titles;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        }));
    }
}
