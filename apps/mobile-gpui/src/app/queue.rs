use super::*;
use crate::net::queue::{Action, Edit, Request, Row, State};
use gpui::{Div, Stateful};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Editor {
    pub(super) state: Option<Arc<State>>,
    pub(super) sheet: Option<queue_sheet::Sheet>,
    pub(super) edit: Option<Draft>,
    pub(super) pending: bool,
}

pub(super) struct Draft {
    pub(super) id: String,
    pub(super) field: Entity<TextInput>,
    pub(super) model: Option<Model>,
    pub(super) files: crate::net::uploads::Files,
    pub(super) removed: Vec<String>,
    pub(super) picking: bool,
}

pub(super) struct Allowed {
    pub(super) send: bool,
    pub(super) edit: bool,
    pub(super) remove: bool,
}

impl Editor {
    pub(super) fn busy(&self) -> bool {
        self.pending || self.edit.is_some()
    }
    pub(super) fn disconnected(&mut self) {
        self.pending = false;
        self.edit = None;
        self.sheet = None;
    }
    pub(super) fn row(&self, run: &str) -> Option<&Row> {
        self.state.as_ref()?.rows.iter().find(|row| row.id == run)
    }
    pub(super) fn edited(&self) -> Option<(&Row, &Draft)> {
        let draft = self.edit.as_ref()?;
        Some((self.row(&draft.id)?, draft))
    }
    /// A question must be answered before a queued message can change.
    pub(super) fn asks(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| !state.requests.inputs.is_empty())
    }
    pub(super) fn waits(&self) -> bool {
        self.state.as_ref().is_some_and(|state| {
            (state.held || state.continuation.is_some()) && !state.blocked && state.active.is_none()
        })
    }
    /// Returns the model picked for a message that left the queue while it was edited.
    pub(super) fn receive(&mut self, state: Arc<State>) -> Option<Model> {
        let mut left = None;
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
            left = self
                .edit
                .take()
                .filter(|draft| !state.rows.iter().any(|row| row.id == draft.id))
                .and_then(|draft| draft.model);
        }
        self.state = Some(state);
        left
    }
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
        let title = self.thread_detail().map_or_else(
            || match &self.screen {
                Screen::Thread { title, .. } => title.clone(),
                _ => String::new(),
            },
            |detail| detail.facts.title.clone(),
        );
        let answer = self.ask(
            &self.local("Stop agent?"),
            &self.local("Stop {label}?").replace("{label}", &title),
            &self.local("Stop"),
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await {
                let _ = this.update_in(cx, |app, window, cx| {
                    app.control_queue(Action::Stop, window, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn control_queue(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edits = matches!(action, Action::Edit(_));
        let resumes = matches!(action, Action::Resume);
        let asked = self.request_queue(
            action,
            move |app, done, cx| {
                if !done && resumes {
                    let title = app.local("Could not resume thread");
                    app.report(title, app.local("Try again."), cx);
                } else if !done {
                    app.send_error = Some(
                        app.local("Could not update the queue. Check the thread before retrying."),
                    );
                } else if edits {
                    app.queue.edit = None;
                }
            },
            cx,
        );
        if asked {
            window.blur(cx);
            window.dismiss_virtual_keyboard();
            self.send_error = None;
        }
        cx.notify();
    }

    /// Returns whether the request went out. One runs at a time.
    pub(super) fn request_queue(
        &mut self,
        action: Action,
        done: impl FnOnce(&mut App, bool, &mut Context<App>) + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        let Screen::Thread { id, .. } = &self.screen else {
            return false;
        };
        let Ok((owner, epoch, _)) = self.destination(false) else {
            return false;
        };
        let Some(state) = self.queue.state.clone() else {
            return false;
        };
        if self.queue.pending || self.pending.is_some() {
            return false;
        }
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
            return false;
        }
        self.queue.pending = true;
        cx.spawn(async move |this, cx| {
            let success = rx.recv().await == Ok(true);
            let _ = this.update(cx, |app, cx| {
                if app.input.entity_id() != editor || !app.queue.pending {
                    return;
                }
                app.queue.pending = false;
                done(app, success, cx);
                app.save_staged_model(cx);
                app.check_thread_settings();
                cx.notify();
            });
        })
        .detach();
        true
    }

    pub(super) fn can_send_queued(&self, row: &Row) -> bool {
        self.workspace_missing().is_none()
            && self
                .queue
                .state
                .as_ref()
                .is_some_and(|state| state.active.is_none() || (state.promote && !row.own_turn))
    }

    pub(super) fn queue_allowed(&self, row: &Row) -> Allowed {
        let free = !self.queue.pending && self.destination(false).is_ok();
        let editing = self.queue.edit.as_ref().is_some_and(|d| d.id == row.id);
        Allowed {
            send: free && !editing && self.can_send_queued(row),
            edit: free && !editing && row.editable && !self.queue.asks(),
            remove: free,
        }
    }

    pub(super) fn send_queued(&mut self, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.queue.state else {
            return;
        };
        let action = if state.active.is_none() {
            Action::Start(run.into())
        } else {
            Action::Promote(run.into())
        };
        crate::phone::selection_tick();
        self.control_queue(action, window, cx);
    }

    pub(super) fn edit_queued(&mut self, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.queue.row(run) else {
            return;
        };
        if !self.queue_allowed(row).edit {
            return;
        }
        let text = if row.text == crate::net::uploads::ONLY_FILES {
            String::new()
        } else {
            row.text.clone()
        };
        let prompt = self.reply_prompt();
        let field = cx.new(|cx| {
            TextInput::new(&prompt, &text, cx)
                .prose()
                .multiline(px(23.), px(92.))
                .inline()
        });
        cx.subscribe(&field, |_, _, _: &Edited, cx| cx.notify())
            .detach();
        crate::phone::selection_tick();
        window.focus(&field.read(cx).focus_handle(cx), cx);
        self.queue.edit = Some(Draft {
            id: run.into(),
            field,
            model: None,
            removed: vec![],
            files: vec![],
            picking: false,
        });
        self.send_error = None;
        self.close_queue(cx);
        cx.notify();
    }

    fn cancel_queue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.blur(cx);
        window.dismiss_virtual_keyboard();
        self.queue.edit = None;
        self.send_error = None;
        cx.notify();
    }

    pub(super) fn queue_edit_ready(&self, cx: &Context<Self>) -> bool {
        self.queue.edited().is_some_and(|(row, draft)| {
            !self.queue.pending
                && !draft.picking
                && (!draft.field.read(cx).text().trim().is_empty()
                    || !draft.files.is_empty()
                    || row.attachments.len() > draft.removed.len())
        })
    }

    pub(super) fn save_queue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.queue_edit_ready(cx) {
            return;
        }
        let Some((row, draft)) = self.queue.edited() else {
            return;
        };
        let edit = Edit {
            id: draft.id.clone(),
            text: draft.field.read(cx).text(),
            model: draft.model.clone(),
            removed: draft.removed.clone(),
            files: draft.files.clone(),
            uploaded: vec![],
        };
        if self.refuses_side_edit(&edit.text, window, cx) {
            return;
        }
        if row.edited(&edit).is_none() {
            self.send_error = Some(self.local("Check the queued message and its attachments."));
            cx.notify();
            return;
        }
        self.control_queue(Action::Edit(edit), window, cx);
    }

    pub(super) fn queued_model(&self, row: &Row) -> Option<Model> {
        let instance = row.model["instanceId"].as_str()?;
        let slug = row.model["model"].as_str()?;
        let options = row.model["options"].as_array().cloned().unwrap_or_default();
        Some(self.named_model(instance, slug, options))
    }

    pub(super) fn queue_edit_banner(&self, cx: &Context<Self>) -> Option<Div> {
        let (_, _) = self.queue.edited()?;
        let p = self.settings.prefs.appearance.palette();
        let saving = self.queue.pending;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .pl(px(2.))
                .pr(px(16.))
                .pb(px(20.))
                .text_size(px(13.))
                .line_height(px(17.))
                .child(crate::icons::feed("pencil", 12., p.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(p.muted))
                        .child(self.local("Editing queued message")),
                )
                .child(
                    div()
                        .id("cancel-queue-edit")
                        .debug_selector(|| "cancel-queue-edit".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Cancel editing queued message"))
                        .px(px(7.))
                        .py(px(6.))
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(p.accent))
                        .child(self.local("Cancel"))
                        .when(saving, |d| d.opacity(0.4))
                        .when(!saving, |d| {
                            d.on_click(cx.listener(|app, _, window, cx| {
                                app.cancel_queue_edit(window, cx);
                            }))
                        }),
                ),
        )
    }

    pub(super) fn queue_edit_files(&self, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let Some((row, draft)) = self.queue.edited() else {
            return vec![];
        };
        let mut chips = vec![];
        for (i, file) in row.attachments.iter().enumerate() {
            let Some(id) = file["id"].as_str().map(String::from) else {
                continue;
            };
            if draft.removed.contains(&id) {
                continue;
            }
            let refs: Vec<_> = row.context["records"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["attachmentId"] == id)
                .filter_map(|r| r["contextId"].as_str().map(String::from))
                .collect();
            let name = file["name"].as_str().unwrap_or("Attachment").to_owned();
            let image = file["mimeType"]
                .as_str()
                .is_some_and(|mime| mime.starts_with("image/"));
            let remove = cx.listener(move |app, _: &gpui::ClickEvent, window, cx| {
                if let Some(draft) = &mut app.queue.edit {
                    draft.removed.push(id.clone());
                    for key in &refs {
                        draft.field.update(cx, |field, cx| {
                            field.remove_reference(key, window, cx);
                        });
                    }
                    cx.notify();
                }
            });
            chips.push(self.queue_file(format!("queue-remove-file-{i}"), name, image, remove));
        }
        let added: Vec<_> = draft
            .files
            .iter()
            .enumerate()
            .map(|(i, file)| {
                let picked = file.clone();
                self.removable(
                    self.tile(file, format!("queue-new-{i}"), false, cx),
                    format!("queue-remove-new-{i}"),
                    &file.name,
                    cx.listener(move |app, _, _, cx| {
                        if let Some(draft) = &mut app.queue.edit {
                            draft.files.retain(|file| !Arc::ptr_eq(file, &picked));
                            cx.notify();
                        }
                    }),
                )
            })
            .collect();
        let kept = (!chips.is_empty()).then(|| {
            div()
                .id("queue-edit-files")
                .overflow_x_scroll()
                .flex()
                .gap(px(7.))
                .children(chips)
        });
        let added = (!added.is_empty()).then(|| tiles::strip("queue-new-files".into(), added));
        kept.into_iter().chain(added).collect()
    }

    pub(super) fn queue_file(
        &self,
        id: String,
        name: String,
        image: bool,
        remove: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let symbol = if image { "photo" } else { "doc" };
        div()
            .flex_none()
            .max_w(px(180.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(10.5))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.card))
            .py(px(3.5))
            .pl(px(3.5))
            .pr(px(7.))
            .child(
                div()
                    .size(px(21.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(rgb(p.subtle))
                    .child(crate::icons::feed(symbol, 12., p.tertiary)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .child(name.clone()),
            )
            .child(
                div()
                    .id(id.clone())
                    .debug_selector(|| id)
                    .role(gpui::Role::Button)
                    .aria_label(self.local("Remove {name}").replace("{name}", &name))
                    .flex_none()
                    .py(px(4.))
                    .child(crate::icons::feed("xmark.circle.fill", 14., p.tertiary))
                    .on_click(remove),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{advance_motion, draw, tap};
    #[gpui::test]
    fn editing_a_queued_row_keeps_the_reply_intact_on_failure_and_retry(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, requests) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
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
                sender: None,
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
        advance_motion(cx, 400);
        draw(cx);
        tap(cx, "edit-queued-0");
        advance_motion(cx, 400);
        draw(cx);
        assert!(cx.debug_bounds("queue-sheet").is_none());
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
