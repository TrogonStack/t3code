//! What the whole screen says when the open thread cannot be shown.
use super::*;
use gpui::{Div, Stateful};
use std::time::Duration;

const SETTLE: Duration = Duration::from_secs(1);
const TITLE: (f32, f32) = (21., 28.);

#[derive(Debug, PartialEq)]
pub(super) enum Page {
    NotAdded,
    Missing(String),
    Waiting { machine: String, retrying: bool },
}

impl Page {
    pub(super) fn machine(&self) -> &str {
        match self {
            Self::NotAdded => "",
            Self::Missing(machine) | Self::Waiting { machine, .. } => machine,
        }
    }
}

impl App {
    pub(super) fn thread_page(&self) -> Option<Page> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        let Some(env) = self.environments.iter().find(|env| env.id == *owner) else {
            return Some(Page::NotAdded);
        };
        if self.transcript.is_some() {
            return None;
        }
        let machine = draft::machine_name(env);
        if env.status != Status::Connected {
            return self.open_thread.waited.then_some(Page::Waiting {
                machine,
                retrying: !matches!(env.status, Status::Failed(_)),
            });
        }
        let gone = self.conversation.missing && !env.rows.iter().any(|row| row.id == *id);
        gone.then_some(Page::Missing(machine))
    }

    /// Nothing is known about the thread yet, not even its row in the list.
    pub(super) fn opening_unlisted(&self) -> bool {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return false;
        };
        self.transcript.is_none()
            && !self.starting()
            && !self
                .environments
                .iter()
                .any(|env| env.id == *owner && env.rows.iter().any(|row| row.id == *id))
    }

    /// A failed attempt holds for a moment, so a quick reconnect never flashes the waiting page.
    pub(super) fn wait_for_connection(&mut self, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let open = (*owner, id.clone());
        if self.transcript.is_some() || self.open_thread.waited {
            return;
        }
        let timer = cx.background_executor().timer(SETTLE);
        self.open_thread.settle = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |app, cx| {
                let here = matches!(&app.screen, Screen::Thread { owner, id, .. }
                    if *owner == open.0 && *id == open.1);
                if here && app.transcript.is_none() && !app.online(open.0) {
                    app.open_thread.waited = true;
                    cx.notify();
                }
            });
        }));
    }

    /// The environment deleted the open thread: its unsent message moves to a new draft.
    pub(super) fn thread_deleted(&mut self, owner: Owner, thread: &str, cx: &mut Context<Self>) {
        if !matches!(&self.screen, Screen::Thread { owner: known, id, .. } if *known == owner && id == thread)
        {
            return;
        }
        let project = self
            .environments
            .iter()
            .find(|env| env.id == owner)
            .and_then(|env| env.projects.first())
            .map(|project| project.id.clone())
            .filter(|_| self.transcript.is_some());
        self.reset_transcript();
        self.open_thread.reopened();
        self.conversation.missing = true;
        let text = self.input.read(cx).text();
        let context = self.reply_context(&text);
        let files = self.draft.attachments.clone();
        if project.is_some_and(|project| self.begin_fresh_thread(owner, project, cx)) {
            self.visit = Default::default();
            let _ = self.commands.try_send((owner, Command::Close));
            if !text.trim().is_empty() || !files.is_empty() {
                self.edit_again(text, files, context, cx);
            }
        }
    }

    pub(super) fn reconnect_thread(&mut self, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let (owner, id) = (*owner, id.clone());
        let Some(env) = self.environments.iter_mut().find(|env| env.id == owner) else {
            return;
        };
        let target = Target {
            base: env.base.clone(),
            token: None,
        };
        env.status = Status::Connecting;
        self.conversation.missing = false;
        self.thread_error = None;
        let _ = self.commands.try_send((owner, Command::Connect(target)));
        let _ = self.commands.try_send((owner, Command::Open(id)));
        cx.notify();
    }

    pub(super) fn thread_page_view(&self, page: &Page, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let named =
            |label: &str, machine: &str| self.local(label).replace("{environment}", machine);
        let (title, detail) = match page {
            Page::NotAdded => (
                self.local("Environment not added"),
                self.local("Add it to open this thread."),
            ),
            Page::Missing(machine) => (
                self.local("Thread not found"),
                named("It may be deleted or not on {environment}.", machine),
            ),
            Page::Waiting { machine, retrying } => (
                named(
                    if *retrying {
                        "Connecting to {environment}"
                    } else {
                        "Can't reach {environment}"
                    },
                    machine,
                ),
                self.local("The thread opens once it connects."),
            ),
        };
        let button = |id: &'static str, label: &str, primary: bool| -> Stateful<Div> {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::Role::Button)
                .aria_label(self.local(label))
                .flex_1()
                .min_w_0()
                .min_h(px(44.))
                .px(px(10.5))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .text_size(px(14.))
                .line_height(px(19.))
                .font_weight(FontWeight::BOLD)
                .map(|d| {
                    if primary {
                        d.bg(rgb(p.accent)).text_color(rgb(p.on_primary))
                    } else {
                        d.border_1()
                            .border_color(appearance::tint(p.text, 0.15))
                            .text_color(rgb(p.text))
                    }
                })
        };
        let name = |label: &str| div().min_w_0().truncate().child(self.local(label));
        let connections = || {
            button("thread-connections", "Connections", false)
                .child(name("Connections"))
                .on_click(cx.listener(|app, _, window, cx| {
                    let page = Screen::SettingsPage(settings::Page::Environments);
                    app.leave_thread(cx);
                    app.navigate(page, window, cx);
                }))
        };
        let reconnect = |label: &'static str| {
            button("thread-reconnect", label, true)
                .child(name(label))
                .on_click(cx.listener(|app, _, _, cx| app.reconnect_thread(cx)))
        };
        let buttons = match page {
            Page::NotAdded => vec![
                button("thread-add-environment", "Add environment", true)
                    .child(name("Add environment"))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.leave_thread(cx);
                        app.add_environment(window, cx);
                    })),
            ],
            Page::Missing(_) => vec![reconnect("Reconnect"), connections()],
            Page::Waiting { retrying: true, .. } => vec![
                button("thread-reconnect", "Retrying…", true)
                    .opacity(0.55)
                    .child(self.spinner(14., p.on_primary, cx))
                    .child(name("Retrying…")),
                connections(),
            ],
            Page::Waiting { .. } => vec![reconnect("Retry"), connections()],
        };
        div()
            .debug_selector(|| "thread-page".into())
            .size_full()
            .px(px(28.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .mb(px(84.))
                    .w(px(256.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .child(
                        div()
                            .w_full()
                            .text_size(px(TITLE.0))
                            .line_height(px(TITLE.1))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(p.text))
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .mt(px(5.25))
                            .text_size(px(16.))
                            .line_height(px(24.))
                            .text_color(rgb(p.muted))
                            .child(detail),
                    )
                    .child(
                        div()
                            .w_full()
                            .mt(px(21.))
                            .flex()
                            .justify_center()
                            .gap(px(7.))
                            .children(buttons),
                    ),
            )
    }

    fn leave_thread(&mut self, cx: &mut Context<Self>) {
        let Screen::Thread { owner, .. } = self.screen else {
            return;
        };
        self.stash_reply(cx);
        self.draft_voice = None;
        self.draft.clear();
        self.visit = Default::default();
        self.reset_transcript();
        let _ = self.commands.try_send((owner, Command::Close));
    }
}
