use super::*;
use crate::net::lifecycle::{Action, Reply, Request};
use conversation::{meta_button, meta_row};
use gpui::Div;
use std::time::Duration;

/// A fork that the server was asked for.
pub(super) struct Fork {
    run: String,
    window: gpui::AnyWindowHandle,
}

impl App {
    pub(super) fn run_failed(&self, id: &str) -> bool {
        let run = self.media.rows.get(id).and_then(|e| e.run.as_ref());
        run.and_then(|run| self.media.runs.get(run))
            .is_some_and(|run| run.status == "failed")
    }

    /// The time of a message of the user, with how it reached the agent.
    pub(super) fn user_meta(
        &self,
        entry: &Entry,
        link: Option<gpui::Stateful<Div>>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let extras = self.media.rows.get(&entry.id);
        let time = extras.and_then(|extras| extras.created_ms);
        let copy = !entry.text.trim().is_empty() && extras.is_none_or(|e| !e.only_files);
        if time.is_none() && !copy && link.is_none() {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let badge = extras.filter(|extras| extras.steer).map(|extras| {
            if extras.promoted {
                (
                    "Steer",
                    "Originally queued, then promoted to steer the active turn",
                )
            } else if extras.pending {
                ("Steer · waiting to be read", "Steer · waiting to be read")
            } else {
                ("Steer", "Steered the active turn")
            }
        });
        let badged = badge.is_some();
        Some(
            meta_row(true, p)
                .children(link)
                .when_some(badge, |d, (label, spoken)| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("intent-{}", entry.id)))
                            .debug_selector(|| format!("intent-{}", entry.id))
                            .aria_label(self.local(spoken))
                            .flex()
                            .items_center()
                            .gap(px(3.5))
                            .child(crate::icons::feed("arrow.uturn.forward", 12., p.tertiary))
                            .child(self.local(label)),
                    )
                })
                .when(badged && time.is_some(), |d| d.child("·"))
                .children(time.map(|at| self.sent_at(entry, at)))
                .when(copy, |d| {
                    let button = self.copy_text(entry.id.clone(), entry.text.to_string(), cx);
                    let (text, app) = (entry.text.clone(), cx.weak_entity());
                    d.child(link_menu::on_hold_first(
                        div().child(button),
                        move |bounds, window, cx| {
                            let target = link_menu::Target::Prompt(text.to_string());
                            app.update(cx, |app, cx| app.hold(target, bounds, window, cx))
                                .unwrap_or(false)
                        },
                    ))
                }),
        )
    }

    pub(super) fn reply_footer(&self, entry: &Entry, cx: &Context<Self>) -> Option<Div> {
        let extras = self.media.rows.get(&entry.id)?;
        let p = self.settings.prefs.appearance.palette();
        let text = entry.text.to_string();
        let copy = !text.trim().is_empty() && !extras.only_files;
        Some(
            meta_row(false, p)
                .when(copy, |d| {
                    d.child(self.copy_text(entry.id.clone(), text.clone(), cx))
                        .child(self.share_button(&entry.id, text, cx))
                })
                .children(
                    extras
                        .run
                        .as_ref()
                        .and_then(|run| self.fork_button(&entry.id, run, cx)),
                )
                .children(copy.then(|| self.read_button(&entry.id, cx)).flatten())
                .children(extras.updated_ms.map(|at| self.sent_at(entry, at))),
        )
    }

    fn sent_at(&self, entry: &Entry, at: i64) -> Div {
        div()
            .debug_selector(|| format!("time-{}", entry.id))
            .child(self.sent_label(at, now_ms()))
    }

    pub(super) fn is_copied(&self, id: &str) -> bool {
        self.conversation.copied.as_deref() == Some(id)
    }

    pub(super) fn copy_as(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            gpui::ClipboardItem::new_string(text),
        );
        self.conversation.copied = Some(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.is_copied(&id) {
                    app.conversation.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn copy_text(
        &self,
        id: String,
        text: String,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let copied = self.is_copied(&id);
        meta_button(
            format!("copy-{id}"),
            self.local(if copied { "Copied" } else { "Copy message" }),
            if copied {
                crate::icons::Icon::Projects.sized_symbol("checkmark", 13., p.tertiary)
            } else {
                crate::icons::copy(13., p.tertiary)
            },
        )
        .on_click(cx.listener(move |app, _, _, cx| app.copy_as(id.clone(), text.clone(), cx)))
    }

    fn share_button(&self, id: &str, text: String, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        meta_button(
            format!("share-{id}"),
            self.local("Share response"),
            crate::icons::feed("square.and.arrow.up", 13., p.tertiary),
        )
        .size(px(24.5))
        .on_click(cx.listener(move |_, _, window, _| {
            crate::phone::selection_tick();
            share(window, &text);
        }))
    }

    fn fork_button(&self, id: &str, run: &str, cx: &Context<Self>) -> Option<gpui::Stateful<Div>> {
        if self.queue.state.as_ref().is_some_and(|s| s.no_fork) || !self.opened()?.operate {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let busy = self
            .conversation
            .fork
            .as_ref()
            .is_some_and(|fork| fork.run == run);
        let icon = if busy {
            self.spinner(16., p.muted, cx)
        } else {
            crate::icons::feed("arrow.triangle.branch", 13., p.tertiary)
        };
        let run = run.to_owned();
        Some(
            meta_button(
                format!("fork-{id}"),
                self.local("Fork from this response"),
                icon,
            )
            .size(px(24.5))
            .when(busy, |d| d.opacity(0.4))
            .on_click(cx.listener(move |app, _, window, cx| app.fork_from(&run, window, cx))),
        )
    }

    fn fork_from(&mut self, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.fork.is_some() {
            return;
        }
        let Some((owner, thread, title)) = self
            .opened()
            .map(|o| (o.owner, o.id.clone(), o.row.title.clone()))
        else {
            return;
        };
        let epoch = self.environments.iter().find(|e| e.id == owner);
        let Some(epoch) = epoch.map(|env| env.access.epoch) else {
            return;
        };
        let Ok(target) = crate::compose::new_id() else {
            return;
        };
        crate::phone::selection_tick();
        let title = self.local("{title} fork").replace("{title}", &title);
        let request = Request {
            epoch,
            thread,
            action: Action::Fork {
                run: run.to_owned(),
                target: target.clone(),
                title: title.clone(),
            },
        };
        if self
            .commands
            .try_send((owner, Command::Lifecycle(request)))
            .is_ok()
        {
            self.conversation.fork = Some(Fork {
                run: run.to_owned(),
                window: window.window_handle(),
            });
        }
        cx.notify();
    }

    /// Opens the new thread once this client has it, unless the user moved on.
    pub(super) fn forked(&mut self, owner: Owner, reply: Reply, cx: &mut Context<Self>) {
        let Some(Fork { window, .. }) = self.conversation.fork.take() else {
            return;
        };
        cx.notify();
        let Action::Fork { target, title, .. } = reply.request.action else {
            return;
        };
        if !reply.saved {
            self.tell(
                window,
                "Could not confirm fork",
                "Reconnect and check the thread list before trying again.",
                cx,
            );
            return;
        }
        let source = reply.request.thread;
        cx.spawn(async move |this, cx| {
            for _ in 0..50 {
                let done = this.update(cx, |app, cx| {
                    let here = app.screen.shows(owner, &source);
                    let env = app.environments.iter().find(|env| env.id == owner);
                    let ready = env.is_some_and(|env| env.rows.iter().any(|row| row.id == target));
                    if ready && here {
                        app.open(owner, target.clone(), title.clone(), cx);
                    }
                    ready || !here
                });
                if done.unwrap_or(true) {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
            }
            let _ = this.update(cx, |app, cx| {
                app.tell(
                    window,
                    "Fork created",
                    "Its thread data did not reach this client. Reconnect and try opening it from the thread list.",
                    cx,
                )
            });
        })
        .detach();
    }

    pub(super) fn tell(
        &self,
        window: gpui::AnyWindowHandle,
        title: &str,
        detail: &str,
        cx: &mut Context<Self>,
    ) {
        let (title, detail, ok) = (self.local(title), self.local(detail), self.local("OK"));
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    &title,
                    (!detail.is_empty()).then_some(detail.as_str()),
                    &[ok.as_str()],
                    cx,
                );
            });
        });
    }
}

#[cfg(all(target_os = "ios", not(test)))]
pub(super) fn share(window: &gpui::Window, text: &str) {
    if let Some(host) = glass::native::host(window) {
        crate::phone::share(host, text);
    }
}

#[cfg(not(all(target_os = "ios", not(test))))]
pub(super) fn share(_: &gpui::Window, _: &str) {}
