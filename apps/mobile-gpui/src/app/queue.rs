use super::*;
use crate::net::queue::{Action, Edit, Request, Row, State};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Editor {
    pub(super) state: Option<Arc<State>>,
    expanded: bool,
    pub(super) edit: Option<Draft>,
    pending: bool,
}

pub(super) struct Draft {
    pub(super) id: String,
    pub(super) field: Entity<TextInput>,
    pub(super) model: Option<Model>,
    pub(super) files: crate::net::uploads::Files,
    pub(super) removed: Vec<String>,
    pub(super) picking: bool,
    selecting: bool,
}

impl Editor {
    pub(super) fn busy(&self) -> bool {
        self.pending || self.edit.is_some()
    }
    pub(super) fn disconnected(&mut self) {
        self.pending = false;
        self.edit = None;
    }
    pub(super) fn receive(&mut self, state: Arc<State>) {
        if self.edit.as_ref().is_some_and(|draft| {
            let id = &draft.id;
            let original = self
                .state
                .as_ref()
                .and_then(|s| s.rows.iter().find(|r| r.id == *id));
            !state
                .rows
                .iter()
                .any(|r| r.id == *id && r.editable && Some(r) == original)
        }) {
            self.edit = None;
        }
        if state.rows.is_empty() {
            self.expanded = false;
        }
        self.state = Some(state);
    }
}

fn button(id: impl Into<String>, title: String, color: u32) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Button)
        .aria_label(title.clone())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .min_h(px(44.))
        .min_w(px(44.))
        .px_1()
        .text_size(px(14.))
        .text_color(rgb(color))
        .child(title)
}

impl App {
    pub(super) fn must_queue(&self) -> bool {
        self.queue
            .state
            .as_ref()
            .is_some_and(|s| s.active.is_some() && !s.steer)
    }

    pub(super) fn stoppable(&self) -> bool {
        self.queue
            .state
            .as_ref()
            .is_some_and(|state| state.active.is_some() && !state.stopping)
    }

    pub(super) fn can_stop(&self) -> bool {
        self.stoppable()
            && !self.queue.pending
            && self.pending.is_none()
            && self.destination(false).is_ok()
    }

    pub(super) fn stop_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.control_queue(Action::Stop, window, cx);
    }

    pub(super) fn control_queue(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Thread { id, .. } = &self.screen else {
            return;
        };
        let Ok((owner, epoch, _)) = self.destination(false) else {
            return;
        };
        let Some(state) = self.queue.state.clone() else {
            return;
        };
        if self.queue.pending || self.pending.is_some() {
            return;
        }
        let failure = if matches!(action, Action::Model(_) | Action::Runtime(_)) {
            "Could not change the thread settings. Check the thread before retrying."
        } else {
            "Could not update the queue. Check the thread before retrying."
        };
        let (reply, rx) = async_channel::bounded(1);
        let editor = self.input.entity_id();
        let request = Request {
            thread: id.clone(),
            epoch,
            action,
            state,
            reply,
        };
        if self
            .commands
            .try_send((owner, Command::Queue(request)))
            .is_err()
        {
            self.send_error = Some(self.local("Environment offline"));
        } else {
            window.blur(cx);
            window.dismiss_virtual_keyboard();
            self.send_error = None;
            self.queue.pending = true;
            cx.spawn(async move |this, cx| {
                let success = rx.recv().await == Ok(true);
                let _ = this.update(cx, |app, cx| {
                    if app.input.entity_id() != editor || !app.queue.pending {
                        return;
                    }
                    app.queue.pending = false;
                    if success {
                        app.queue.edit = None;
                    } else {
                        app.send_error = Some(app.local(failure));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn queue_panel(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let state = self.queue.state.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let action = |id: String, label: &str, action: Action| {
            let color = if matches!(action, Action::Remove(_)) {
                p.danger
            } else {
                p.accent
            };
            button(id, self.local(label), color).on_click(
                cx.listener(move |app, _, w, cx| app.control_queue(action.clone(), w, cx)),
            )
        };
        let panel = div()
            .flex_none()
            .rounded(px(16.))
            .px_2()
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .flex()
            .flex_col();
        if self.queue.pending {
            return Some(panel.py_2().child(self.local("Updating…")));
        }
        if let Some(draft) = &self.queue.edit {
            let row = state.rows.iter().find(|row| row.id == draft.id)?;
            return Some(self.queued_editor(panel, row, draft, cx));
        }
        if state.rows.is_empty() && state.continuation.is_none() && !state.held {
            return None;
        }
        let mut header = div().flex().items_center().gap_1();
        if !state.rows.is_empty() {
            let title = if self.queue.expanded {
                "Done"
            } else if state.held {
                "Paused"
            } else {
                "Queued"
            };
            header = header.child(
                button(
                    "show-queue",
                    format!("{} ({})", self.local(title), state.rows.len()),
                    p.accent,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.queue.expanded = !app.queue.expanded;
                    cx.notify();
                })),
            );
        }
        let status = if state.blocked {
            "Waiting for input"
        } else {
            ""
        };
        header = header.child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(14.))
                .text_color(rgb(p.muted))
                .child(self.local(status)),
        );
        if (state.held || state.continuation.is_some()) && !state.blocked && state.active.is_none()
        {
            header = header.child(action("resume-queue".into(), "Resume", Action::Resume));
        }
        let mut panel = panel.child(header);
        if self.queue.expanded {
            let mut list = div().id("queue-list").max_h(px(190.)).overflow_y_scroll();
            for (i, row) in state.rows.iter().enumerate() {
                let id = row.id.clone();
                let mut buttons = div().flex().flex_wrap().items_center().gap_1();
                if state.active.is_none() {
                    buttons = buttons.child(action(
                        format!("start-queued-{i}"),
                        "Send now",
                        Action::Start(id.clone()),
                    ));
                } else if state.promote && !row.own_turn {
                    buttons = buttons.child(action(
                        format!("steer-queued-{i}"),
                        "Steer",
                        Action::Promote(id.clone()),
                    ));
                }
                if row.editable {
                    let run = id.clone();
                    buttons = buttons.child(
                        button(format!("edit-queued-{i}"), self.local("Edit"), p.accent).on_click(
                            cx.listener(move |app, _, window, cx| {
                                let Some(row) = app
                                    .queue
                                    .state
                                    .as_ref()
                                    .and_then(|s| s.rows.iter().find(|r| r.id == run))
                                else {
                                    return;
                                };
                                let field = cx.new(|cx| {
                                    TextInput::new(
                                        "",
                                        if row.text == crate::net::uploads::ONLY_FILES {
                                            ""
                                        } else {
                                            &row.text
                                        },
                                        cx,
                                    )
                                    .multiline(px(23.), px(115.))
                                    .inline()
                                });
                                window.focus(&field.read(cx).focus_handle(cx), cx);
                                app.queue.edit = Some(Draft {
                                    id: run.clone(),
                                    field,
                                    model: None,
                                    removed: vec![],
                                    files: vec![],
                                    picking: false,
                                    selecting: false,
                                });
                                cx.notify();
                            }),
                        ),
                    );
                }
                if i > 0 {
                    buttons = buttons.child(action(
                        format!("up-queued-{i}"),
                        "Up",
                        Action::Move(id.clone(), true),
                    ));
                }
                if i + 1 < state.rows.len() {
                    buttons = buttons.child(action(
                        format!("down-queued-{i}"),
                        "Down",
                        Action::Move(id.clone(), false),
                    ));
                }
                buttons = buttons.child(action(
                    format!("remove-queued-{i}"),
                    "Remove",
                    Action::Remove(id),
                ));
                let title = if row.text == crate::net::uploads::ONLY_FILES || row.text.is_empty() {
                    format!("{} ({})", self.local("Attachments"), row.attachments.len())
                } else {
                    row.text.clone()
                };
                list = list.child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(p.line))
                        .child(div().truncate().child(title))
                        .child(buttons),
                );
            }
            panel = panel.child(list);
        }
        Some(panel)
    }
}

impl App {
    fn queued_editor(
        &self,
        panel: gpui::Div,
        row: &Row,
        draft: &Draft,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let p = self.settings.prefs.appearance.palette();
        let models = self
            .environments
            .iter()
            .find(|env| matches!(self.screen,Screen::Thread{owner,..} if owner==env.id))
            .map(|e| e.models.as_slice())
            .unwrap_or_default();
        let current = if row.follows_thread {
            self.local("Thread default")
        } else {
            models
                .iter()
                .find(|m| row.model["instanceId"] == m.instance_id && row.model["model"] == m.slug)
                .map(|m| m.label.clone())
                .or_else(|| row.model["model"].as_str().map(String::from))
                .unwrap_or_else(|| self.local("Model"))
        };
        let model_button = |i: usize, label: String, model: Option<Model>| {
            controls::row_button(format!("queue-select-model-{i}"), label.clone().into())
                .child(div().truncate().child(label))
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(draft) = &mut app.queue.edit {
                        draft.model = model.clone();
                        draft.selecting = false;
                        cx.notify();
                    }
                }))
        };
        if draft.selecting {
            return panel
                .child(
                    div()
                        .id("queue-model-list")
                        .max_h(px(260.))
                        .overflow_y_scroll()
                        .child(model_button(0, current, None))
                        .children(
                            models
                                .iter()
                                .enumerate()
                                .filter(|(_, m)| {
                                    row.follows_thread
                                        || row.model["instanceId"] != m.instance_id
                                        || row.model["model"] != m.slug
                                })
                                .map(|(i, m)| {
                                    model_button(i + 1, m.label.clone(), Some(m.clone()))
                                }),
                        ),
                )
                .child(
                    button("queue-close-model", self.local("Cancel"), p.muted).on_click(
                        cx.listener(|app, _, _, cx| {
                            if let Some(d) = &mut app.queue.edit {
                                d.selecting = false;
                                cx.notify();
                            }
                        }),
                    ),
                );
        }
        let mut files = div()
            .id("queue-edit-files")
            .max_h(px(100.))
            .overflow_y_scroll();
        let mut count = 0;
        for (i, file) in row.attachments.iter().enumerate() {
            let Some(id) = file["id"].as_str().map(String::from) else {
                continue;
            };
            if draft.removed.contains(&id) {
                continue;
            }
            count += 1;
            let refs: Vec<_> = row.context["records"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["attachmentId"] == id)
                .filter_map(|r| r["contextId"].as_str().map(String::from))
                .collect();
            let name = file["name"].as_str().unwrap_or("Attachment").to_owned();
            files = files.child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().truncate().child(name))
                    .child(
                        button(
                            format!("queue-remove-file-{i}"),
                            self.local("Remove"),
                            p.danger,
                        )
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if let Some(d) = &mut app.queue.edit {
                                d.removed.push(id.clone());
                                for key in &refs {
                                    d.field
                                        .update(cx, |field, cx| field.remove_reference(key, w, cx));
                                }
                                cx.notify();
                            }
                        })),
                    ),
            );
        }
        for (i, file) in draft.files.iter().enumerate() {
            let picked = file.clone();
            files = files.child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().truncate().child(file.name.clone()))
                    .child(
                        button(
                            format!("queue-remove-new-{i}"),
                            self.local("Remove"),
                            p.danger,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(d) = &mut app.queue.edit {
                                d.files.retain(|f| !Arc::ptr_eq(f, &picked));
                                cx.notify();
                            }
                        })),
                    ),
            );
        }
        let title = draft
            .model
            .as_ref()
            .map(|m| m.label.clone())
            .unwrap_or(current);
        panel
            .pt_2()
            .child(self.local("Edit queued message"))
            .child(draft.field.clone())
            .when(count > 0 || !draft.files.is_empty(), |p| p.child(files))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        controls::row_button("queue-model", title.clone().into())
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_color(rgb(p.accent)).child(title))
                            .on_click(cx.listener(|app, _, w, cx| {
                                w.blur(cx);
                                w.dismiss_virtual_keyboard();
                                if let Some(d) = &mut app.queue.edit {
                                    d.selecting = true;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        button("queue-add-files", self.local("Add files"), p.accent).on_click(
                            cx.listener(|app, _, w, cx| {
                                app.pick_queue_files(w, cx);
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        button("cancel-queue-edit", self.local("Cancel"), p.muted).on_click(
                            cx.listener(|app, _, w, cx| {
                                w.blur(cx);
                                w.dismiss_virtual_keyboard();
                                app.queue.edit = None;
                                app.send_error = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        button("save-queue-edit", self.local("Save"), p.accent).on_click(
                            cx.listener(|app, _, w, cx| {
                                let Some(d) = app.queue.edit.as_ref().filter(|d| !d.picking) else {
                                    return;
                                };
                                let edit = Edit {
                                    id: d.id.clone(),
                                    text: d.field.read(cx).text(),
                                    model: d.model.clone(),
                                    removed: d.removed.clone(),
                                    files: d.files.clone(),
                                    uploaded: vec![],
                                };
                                let Some(row) = app
                                    .queue
                                    .state
                                    .as_ref()
                                    .and_then(|s| s.rows.iter().find(|r| r.id == edit.id))
                                else {
                                    return;
                                };
                                if row.edited(&edit).is_none() {
                                    app.send_error = Some(
                                        app.local("Check the queued message and its attachments."),
                                    );
                                    cx.notify();
                                    return;
                                }
                                app.control_queue(Action::Edit(edit), w, cx);
                            }),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    #[gpui::test]
    fn editing_a_queued_row_keeps_the_reply_intact_on_failure_and_retry(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, requests) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(2, "https://second.test".into());
            env.status = Status::Connected;
            env.access = Access {
                read: true,
                operate: true,
                epoch: 4,
                ..Default::default()
            };
            env.rows.push(ThreadRow {
                id: "t".into(),
                writable: true,
                ..Default::default()
            });
            app.environments.push(env);
            app.open(2, "t".into(), "Thread".into(), cx);
            app.apply(2, Update::Transcript("t".into(), vec![]), cx);
            app.input.update(cx, |field, cx| field.reset("unsent", cx));
            let row = Row {
                id: "q".into(),
                message_id: "m".into(),
                text: "waiting".into(),
                context: Default::default(),
                model: Default::default(),
                attachments: vec![],
                editable: true,
                own_turn: false,
                follows_thread: true,
            };
            app.apply(
                2,
                Update::Queue(
                    "t".into(),
                    Arc::new(State {
                        rows: vec![row],
                        ..Default::default()
                    }),
                ),
                cx,
            );
            app
        });
        draw(cx);
        tap(cx, "show-queue");
        tap(cx, "edit-queued-0");
        cx.simulate_input(" now");
        draw(cx);
        for success in [false, true] {
            tap(cx, "save-queue-edit");
            let (owner, request) = std::iter::from_fn(|| requests.try_recv().ok())
                .find_map(|(owner, cmd)| match cmd {
                    Command::Queue(r) => Some((owner, r)),
                    _ => None,
                })
                .unwrap();
            assert_eq!((owner, request.epoch), (2, 4));
            assert!(
                matches!(request.action,Action::Edit(ref edit) if edit.id=="q" && edit.text.contains("now"))
            );
            request.reply.try_send(success).unwrap();
            cx.run_until_parked();
            draw(cx);
            view.update(cx, |app, cx| {
                assert_eq!(app.input.read(cx).text(), "unsent");
                assert_eq!(app.queue.edit.is_none(), success);
            });
        }
    }
}
