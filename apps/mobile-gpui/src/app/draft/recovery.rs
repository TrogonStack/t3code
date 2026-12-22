use super::*;
use crate::outbox::{Slot, Snapshot, Ticket};

#[derive(Default)]
pub(super) struct Recovery {
    requested: Option<Slot>,
    entries: Vec<crate::outbox::Entry>,
    confirming: Option<usize>,
    offline: Option<LaunchOptions>,
    slot: Option<Slot>,
    deferred: Option<gpui::Task<()>>,
    ticket: Option<Ticket>,
}

impl App {
    pub(super) fn retarget_draft(&mut self, owner: Owner, id: String, cx: &mut Context<Self>) {
        if self.draft.recovery.ticket.is_some() {
            return;
        }
        let old = self.active_slot();
        let text = self.input.read(cx).text();
        let files = self.draft.attachments.clone();
        let model = self.model.clone();
        let context = self
            .draft
            .options
            .as_ref()
            .map(|o| o.context.clone())
            .unwrap_or_default();
        if !self.begin_fresh_thread(owner, id, cx) {
            return;
        }
        self.input.update(cx, |input, cx| input.reset(&text, cx));
        if let Some((env, _)) = self.draft_env()
            && let Some(chosen) = model.and_then(|m| {
                env.models
                    .iter()
                    .find(|candidate| {
                        candidate.instance_id == m.instance_id && candidate.slug == m.slug
                    })
                    .cloned()
            })
        {
            self.model = Some(chosen);
        }
        if !context.is_empty() {
            let mut options = match (self.draft_env(), self.model.as_ref()) {
                (Some((env, project)), Some(model)) => self.options(env, &project.id, model),
                _ => LaunchOptions::default(),
            };
            options.context = context;
            self.draft.options = Some(options);
        }
        // Upload handles belong to the old environment. Only carry local bytes.
        if !files.is_empty() {
            self.draft.attachments = files;
            self.load_thumbnails(0, cx);
            self.sync_draft_uploads();
        }
        if self.save_draft_checked(cx)
            && let Some(old) = old
            && old.remove_moved_draft().is_err()
        {
            self.send_error = Some("Could not save the draft on this device.".into());
        }
    }

    pub(super) fn refresh_saved_drafts(&mut self, cx: &mut Context<Self>) {
        self.draft.recovery.deferred = None;
        self.save_draft(cx);
        let Some((env, p)) = self.draft_env() else {
            return;
        };
        let Some(key) = Self::project_key(env, p) else {
            return;
        };
        let Ok(mut entries) = Slot::list(&env.base) else {
            self.send_error = Some("Could not restore the draft on this device.".into());
            self.draft.menu = None;
            return;
        };
        entries.retain(|e| e.slot.belongs_to(&key));
        entries.reverse();
        self.draft.recovery.entries = entries;
        self.draft.recovery.confirming = None;
    }

    pub(super) fn saved_drafts(
        &self,
        env: &Environment,
        project: &Project,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let owner = env.id;
        let project = project.id.clone();
        let create = project.clone();
        let mut list = column().gap_2().child(
            controls::row_button("draft-new", self.local("New thread").into())
                .rounded(px(12.))
                .bg(rgb(p.panel))
                .child(Icon::Plus.sized_symbol("plus", 18., p.accent))
                .child(self.local("New thread"))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.begin_fresh_thread(owner, create.clone(), cx);
                })),
        );
        for (i, entry) in self.draft.recovery.entries.iter().enumerate() {
            let slot = entry.slot.clone();
            let selected = self.draft.recovery.slot.as_ref() == Some(&slot);
            let title = entry.title.clone();
            let sending = env
                .draining
                .as_ref()
                .is_some_and(|t| entry.queued.as_ref() == Some(&t.thread));
            let subtitle = if sending {
                Some("Sending…")
            } else if entry.dispatched {
                Some("No confirmation. Check the thread before retrying.")
            } else if entry.queued.is_some() {
                Some("Queued")
            } else {
                None
            };
            let target = project.clone();
            let open = controls::row_button(format!("open-draft-{i}"), title.clone().into())
                .min_w_0()
                .flex_1()
                .child(
                    column()
                        .flex_1()
                        .child(div().truncate().child(title))
                        .when_some(subtitle, |d, s| {
                            d.child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(p.muted))
                                    .child(self.local(s)),
                            )
                        }),
                )
                .when(selected, |d| d.child(icons::checkmark(p.accent)))
                .when(!sending, |d| {
                    d.on_click(cx.listener(move |app, _, _, cx| {
                        app.begin_selected_thread(owner, target.clone(), Some(slot.clone()), cx);
                    }))
                });
            let mut item = row().bg(rgb(p.panel)).rounded(px(12.)).child(open);
            if !sending {
                item = item.child(
                    button(format!("remove-draft-{i}"), self.local("Delete draft"))
                        .w(px(44.))
                        .child(Icon::Close.sized_symbol("trash", 17., p.danger))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.draft.recovery.confirming = Some(i);
                            cx.notify();
                        })),
                );
            }
            list = list.child(item);
            if !sending && self.draft.recovery.confirming == Some(i) {
                let target = project.clone();
                list = list.child(
                    column()
                        .px_3()
                        .rounded(px(12.))
                        .bg(rgb(p.panel))
                        .child(self.local("Delete this draft?"))
                        .child(
                            row()
                                .gap_3()
                                .child(
                                    button("cancel-delete-draft", self.local("Cancel"))
                                        .child(self.local("Cancel"))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.draft.recovery.confirming = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    button("confirm-delete-draft", self.local("Delete"))
                                        .child(self.local("Delete"))
                                        .text_color(rgb(p.danger))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            let Some(entry) = app.draft.recovery.entries.get(i)
                                            else {
                                                return;
                                            };
                                            if entry.slot.delete(entry).is_err() {
                                                app.send_error = Some(
                                                    "Could not save the draft on this device."
                                                        .into(),
                                                );
                                                app.draft.menu = None;
                                            } else if selected {
                                                app.draft.recovery = Recovery::default();
                                                app.begin_fresh_thread(owner, target.clone(), cx);
                                            } else {
                                                app.refresh_saved_drafts(cx);
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            }
        }
        list
    }

    pub(in crate::app) fn draft_is_offline(&self) -> bool {
        self.draft.recovery.offline.is_some()
    }
    pub(in crate::app) fn suspend_draft(&mut self, cx: &mut Context<Self>) {
        self.save_draft(cx);
        if self.draft.recovery.offline.is_some() {
            return;
        }
        let options = self.draft_env().and_then(|(env, project)| {
            self.draft_options(env, &project.id, self.model.as_ref()?)
                .ok()
        });
        let slot = self.draft_slot();
        let files = std::mem::take(&mut self.draft.attachments);
        let ticket = self.draft.recovery.ticket.take();
        self.draft.clear();
        if slot.is_some() && options.is_some() {
            self.draft.recovery = Recovery {
                slot,
                offline: options,
                ticket,
                ..Default::default()
            };
            self.draft.attachments = files;
            self.load_thumbnails(0, cx);
        }
    }

    pub(super) fn offline_editor(&self, cx: &Context<Self>) -> Option<Div> {
        self.draft.recovery.offline.as_ref()?;
        let mut body = column().flex_1().justify_end().p_3().gap_2();
        if self.draft.recovery.ticket.is_some() {
            return Some(body.child(self.local(self.send_error.as_deref().unwrap_or("Queued"))));
        }
        if !self.draft.attachments.is_empty() {
            body = body.child(self.attachment_chips(cx));
        }
        let label = self.local("Queue");
        let p = self.settings.prefs.appearance.palette();
        Some(
            body.child(self.local(self.send_error.as_deref().unwrap_or("Environment offline")))
                .child(
                    row()
                        .rounded(px(22.))
                        .bg(rgb(p.panel))
                        .px_3()
                        .child(div().flex_1().min_w_0().child(self.input.clone()))
                        .child(
                            button("queue-offline", label.clone())
                                .child(label)
                                .text_color(rgb(p.accent))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    let r = &app.draft.recovery;
                                    let (Some(slot), Some(options)) = (&r.slot, &r.offline) else {
                                        return;
                                    };
                                    let text = app.input.read(cx).text();
                                    if r.ticket.is_some()
                                        || (text.trim().is_empty()
                                            && app.draft.attachments.is_empty())
                                    {
                                        return;
                                    }
                                    let draft = Snapshot {
                                        text,
                                        model: app.model.clone(),
                                        options: options.clone(),
                                        files: app.draft.attachments.clone(),
                                    };
                                    match slot.save(draft, true) {
                                        Ok(ticket) => {
                                            app.draft.recovery.ticket = ticket;
                                            app.draft.recovery.deferred = None;
                                            app.send_error = None;
                                            window.dismiss_virtual_keyboard();
                                            window.blur(cx);
                                        }
                                        Err(_) => {
                                            app.send_error = Some(
                                                "Could not save the draft on this device.".into(),
                                            )
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                ),
        )
    }

    pub(in crate::app) fn resume_outbox(&mut self, owner: Owner, cx: &mut Context<Self>) {
        if self.pending == Some(owner) {
            return;
        }
        self.resume_replies(owner, cx);
        if self.outgoing.sending(owner) {
            return;
        }
        let Some(env) = self.environments.iter_mut().find(|env| env.id == owner) else {
            return;
        };
        if env.draining.is_some()
            || !env.session_saved
            || env.status != Status::Connected
            || env.projects.is_empty()
            || env.models.is_empty()
            || !env.access.read
            || !env.access.operate
        {
            return;
        }
        let Some(environment) = env.info.as_ref().and_then(|i| i.environment_id.as_deref()) else {
            return;
        };
        if env.queued_drafts.is_none() {
            let Ok(mut list) = Slot::list(&env.base) else {
                return;
            };
            list.retain(|e| e.queued.is_some());
            env.queued_drafts = Some(list);
        }
        let queue = env.queued_drafts.as_mut().unwrap();
        if queue.is_empty() {
            return;
        }
        // Reconcile ambiguous launches against the shell before considering unsent work.
        queue.retain(|entry| {
            if let Some(thread) = entry.queued.as_ref()
                && env.rows.iter().any(|r| r.id == *thread)
                && env.projects.iter().any(|p| {
                    Slot::for_project(&env.base, environment, &p.id, &p.root)
                        .is_some_and(|key| entry.slot.belongs_to(&key))
                })
            {
                let _ = entry.slot.delete(entry);
                return false;
            }
            true
        });
        for (index, entry) in queue.iter().enumerate() {
            if entry.dispatched {
                continue;
            }
            let Some(project) = env.projects.iter().find(|p| {
                Slot::for_project(&env.base, environment, &p.id, &p.root)
                    .is_some_and(|key| entry.slot.belongs_to(&key))
            }) else {
                continue;
            };
            let Ok(Some(restored)) = entry.slot.restore() else {
                continue;
            };
            let Some(ticket) = restored.ticket else {
                continue;
            };
            if restored.dispatched || entry.queued.as_ref() != Some(&ticket.thread) {
                continue;
            }
            let draft = restored.draft;
            let Some(model) = draft
                .model
                .as_ref()
                .and_then(|saved| {
                    env.models
                        .iter()
                        .find(|m| m.instance_id == saved.instance_id && m.slug == saved.slug)
                })
                .cloned()
            else {
                continue;
            };
            let destination = Destination::New {
                ticket: Some(Box::new(ticket.clone())),
                files: draft.files,
                options: Box::new(draft.options),
                project: project.id.clone(),
                model,
            };
            if self
                .commands
                .try_send((
                    owner,
                    Command::Send {
                        epoch: env.access.epoch,
                        destination,
                        text: draft.text,
                    },
                ))
                .is_ok()
            {
                if self
                    .draft
                    .recovery
                    .ticket
                    .as_ref()
                    .is_some_and(|t| t.thread == ticket.thread)
                {
                    self.pending = Some(owner);
                }
                queue.remove(index);
                env.draining = Some(ticket);
                cx.notify();
            }
            return;
        }
    }

    pub(in crate::app) fn finish_queued(
        &mut self,
        owner: Owner,
        result: Result<Option<String>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(ticket) = self
            .environments
            .iter_mut()
            .find(|env| env.id == owner)
            .and_then(|env| env.draining.take())
        else {
            return;
        };
        let current = self
            .draft
            .recovery
            .ticket
            .as_ref()
            .is_some_and(|t| t.thread == ticket.thread);
        if current {
            self.pending = None;
            self.resolve_draft(&result);
        }
        match result {
            Ok(Some(thread)) if thread == ticket.thread => {
                if current {
                    self.open(owner, thread, "New thread".into(), cx);
                } else {
                    ticket.finish(true);
                }
            }
            other => {
                let message = other
                    .err()
                    .unwrap_or_else(|| "No confirmation. Check the thread before retrying.".into());
                if !current && !message.contains("Check the thread") {
                    ticket.finish(false);
                }
                if current {
                    self.send_error = Some(message);
                } else {
                    self.save_warning = Some(self.local(&message));
                }
            }
        }
        if matches!(self.screen,Screen::New{owner:id,..} if id==owner)
            && !self.draft.attachments.is_empty()
            && self.draft.recovery.ticket.is_none()
        {
            self.sync_draft_uploads();
        }
    }

    pub(in crate::app) fn active_slot(&self) -> Option<Slot> {
        self.draft.recovery.slot.clone()
    }

    pub(in crate::app) fn select_slot(&mut self, slot: Option<Slot>) {
        self.draft.recovery.requested = slot;
    }

    fn project_key(env: &Environment, p: &Project) -> Option<Slot> {
        if !env.session_saved || !env.access.read || !env.access.operate {
            return None;
        }
        Slot::for_project(
            &env.base,
            env.info.as_ref()?.environment_id.as_deref()?,
            &p.id,
            &p.root,
        )
    }

    pub(in crate::app) fn fresh_slot(
        &self,
        owner: Owner,
        id: &str,
    ) -> std::io::Result<Option<Slot>> {
        let key = self
            .environments
            .iter()
            .find(|env| env.id == owner)
            .and_then(|env| Self::project_key(env, env.projects.iter().find(|p| p.id == id)?));
        key.map(|k| k.fresh()).transpose()
    }

    fn draft_slot(&self) -> Option<Slot> {
        let (env, p) = self.draft_env()?;
        let key = Self::project_key(env, p)?;
        self.active_slot().filter(|slot| slot.belongs_to(&key))
    }

    pub(in crate::app) fn defer_save_draft(&mut self, cx: &mut Context<Self>) {
        if (self.draft.recovery.slot.is_none() && self.draft.reply_slot.is_none())
            || self.pending.is_some()
        {
            return;
        }
        if let Some(ticket) = self.draft.recovery.ticket.take() {
            // A pending send must stop being eligible before the next acknowledgement drains the queue.
            ticket.finish(false);
        }
        self.draft.recovery.deferred = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |app, cx| app.save_draft(cx));
        }));
    }

    pub(in crate::app) fn save_draft(&mut self, cx: &mut Context<Self>) {
        self.save_draft_checked(cx);
    }

    pub(in crate::app) fn save_draft_checked(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pending.is_some() || self.draft.recovery.ticket.is_some() {
            return false;
        }
        if matches!(self.screen, Screen::Thread { .. }) {
            if self.draft.reply_slot.is_none() {
                return false;
            }
            if let Err(error) = self.save_reply(self.input.read(cx).text()) {
                self.send_error = Some(error);
                cx.notify();
                return false;
            }
            return true;
        }
        let Some(slot) = self.draft.recovery.slot.as_ref() else {
            return false;
        };
        let options = if let Some(options) = &self.draft.recovery.offline {
            options.clone()
        } else if let Some((env, p)) = self.draft_env() {
            self.model
                .as_ref()
                .map(|m| self.options(env, &p.id, m))
                .unwrap_or_default()
        } else {
            return false;
        };
        let draft = Snapshot {
            text: self.input.read(cx).text(),
            model: self.model.clone(),
            options,
            files: self.draft.attachments.clone(),
        };
        if slot.save(draft, false).is_err() {
            self.send_error = Some("Could not save the draft on this device.".into());
            cx.notify();
            return false;
        }
        true
    }

    fn save_reply(&self, text: String) -> Result<(), String> {
        let Some(slot) = self.draft.reply_slot.as_ref() else {
            return Ok(());
        };
        let snapshot = Snapshot {
            options: LaunchOptions {
                context: self.reply_context(&text),
                ..Default::default()
            },
            model: None,
            files: self.draft.attachments.clone(),
            text,
        };
        slot.save(snapshot, false)
            .map(|_| ())
            .map_err(|_| "Could not save the draft on this device.".into())
    }

    pub(in crate::app) fn stage_draft(
        &mut self,
        destination: &mut Destination,
        text: &str,
    ) -> Result<(), String> {
        let Destination::New {
            ticket,
            model,
            options,
            files,
            ..
        } = destination
        else {
            self.draft.recovery.deferred = None;
            return self.save_reply(text.to_owned());
        };
        let Some(slot) = self.draft_slot() else {
            return Ok(());
        };
        self.draft.recovery.deferred = None;
        let snapshot = Snapshot {
            text: text.to_owned(),
            model: Some(model.clone()),
            options: options.as_ref().clone(),
            files: files.clone(),
        };
        self.draft.recovery.ticket = slot
            .save(snapshot, true)
            .map_err(|_| "Could not save the draft on this device.")?;
        *ticket = self.draft.recovery.ticket.clone().map(Box::new);
        Ok(())
    }

    pub(in crate::app) fn resolve_draft(&mut self, result: &Result<Option<String>, String>) {
        if matches!(result, Ok(None))
            && let Some(slot) = &self.draft.reply_slot
            && slot.remove_moved_draft().is_err()
        {
            self.save_warning = Some("Could not remove the saved draft.".into());
        }
        if let Some(ticket) = self.draft.recovery.ticket.take() {
            match result {
                Ok(Some(id)) if id == &ticket.thread => ticket.finish(true),
                Err(message) if !message.contains("Check the thread") => ticket.finish(false),
                _ => self.draft.recovery.ticket = Some(ticket),
            }
        }
    }

    pub(in crate::app) fn recover_draft(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.draft_is_offline() {
            return;
        }
        let Some((env, p)) = self.draft_env() else {
            return;
        };
        let Some(key) = Self::project_key(env, p) else {
            return;
        };
        if self
            .draft
            .recovery
            .slot
            .as_ref()
            .is_some_and(|s| s.belongs_to(&key))
        {
            return;
        }
        let requested = self
            .draft
            .recovery
            .requested
            .as_ref()
            .filter(|s| s.belongs_to(&key))
            .cloned();
        let slot = if let Some(slot) = requested {
            slot
        } else {
            let Ok(entries) = Slot::list(&env.base) else {
                self.send_error = Some("Could not restore the draft on this device.".into());
                return;
            };
            let existing = entries
                .into_iter()
                .rev()
                .find(|e| e.slot.belongs_to(&key) && e.queued.is_none());
            match existing.map(|e| e.slot).or_else(|| key.fresh().ok()) {
                Some(slot) => slot,
                None => {
                    self.send_error = Some("Could not save the draft on this device.".into());
                    return;
                }
            }
        };
        self.draft.recovery.requested = None;
        let restored = match slot.restore() {
            Ok(value) => value,
            Err(_) => {
                self.send_error = Some("Could not restore the draft on this device.".into());
                return;
            }
        };
        self.draft.recovery.slot = Some(slot);
        let Some(restored) = restored else {
            return;
        };
        self.send_error = None;
        let Some((env, _)) = self.draft_env() else {
            return;
        };
        let owner = env.id;
        if let Some(ticket) = &restored.ticket
            && env.rows.iter().any(|r| r.id == ticket.thread)
        {
            ticket.finish(true);
            self.open(owner, ticket.thread.clone(), "New thread".into(), cx);
            return;
        }
        let draft = restored.draft;
        let model = draft
            .model
            .as_ref()
            .and_then(|model| {
                env.models
                    .iter()
                    .find(|m| m.instance_id == model.instance_id && m.slug == model.slug)
            })
            .cloned();
        self.input
            .update(cx, |field, cx| field.reset(&draft.text, cx));
        self.draft.workspace_chosen = true;
        self.draft.options = Some(draft.options.clone());
        self.draft.attachments = draft.files;
        self.load_thumbnails(0, cx);
        self.model = model;
        if restored.dispatched {
            self.send_error = Some("No confirmation. Check the thread before retrying.".into());
            self.draft.recovery.ticket = restored.ticket;
            return;
        }
        if let Some(ticket) = restored.ticket {
            self.draft.recovery.ticket = Some(ticket);
            self.send_error = Some("Queued".into());
            self.resume_outbox(owner, cx);
        } else if !self.draft.attachments.is_empty() {
            self.sync_draft_uploads();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_model::Shell;
    use serde_json::json;

    #[gpui::test]
    fn reply_survives_restart_but_never_enters_the_launch_queue(cx: &mut gpui::TestAppContext) {
        let base = format!("outbox-test:{}", crate::compose::new_id().unwrap());
        let slot = Slot::for_reply(&base, "env", "thread").unwrap();
        let info = |name: &str| {
            Some(Box::new(crate::environment_settings::Info::decode(
                &json!({"environment":{"environmentId":name}}),
            )))
        };
        let server = |owner| {
            let mut env = Environment::new(owner, base.clone());
            env.status = Status::Connected;
            env.access = Access {
                read: true,
                operate: true,
                epoch: owner,
                ..Default::default()
            };
            env.rows.push(ThreadRow {
                id: "thread".into(),
                writable: true,
                ..Default::default()
            });
            env
        };
        let text = "draft\n[log](t3-context://v1/terminal/log)";
        let (commands, requests) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut app = App::new(commands, window, cx);
            let mut env = server(1);
            env.info = info("env");
            app.environments.push(env);
            app.open(1, "thread".into(), "Chat".into(), cx);
            app.input.update(cx, |input, cx| input.reset(text, cx));
            app.draft.options = Some(LaunchOptions {
                context: vec![json!({"kind":"terminal","contextId":"log","text":"output"})],
                ..Default::default()
            });
            let path = std::env::temp_dir().join(crate::compose::new_id().unwrap());
            std::fs::write(&path, b"data").unwrap();
            app.draft
                .attachments
                .push(std::sync::Arc::new(crate::net::uploads::Picked {
                    name: "example.txt".into(),
                    mime: "text/plain".into(),
                    path,
                    reference: None,
                    size: 4,
                    is_pasted_text: false,
                }));
            app.defer_save_draft(cx);
            app
        });
        cx.run_until_parked();
        cx.read(|app| app.background_executor().clone())
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        assert!(slot.restore().unwrap().is_some());
        assert!(Slot::list(&base).unwrap().is_empty());
        assert!(
            Slot::for_reply(&base, "env", "other")
                .unwrap()
                .restore()
                .unwrap()
                .is_none()
        );
        view.update(cx, |app, cx| {
            // Recreate all runtime state, including a new connection id and late config.
            app.remove_environment(1, cx);
            app.environments.push(server(2));
            app.open(2, "thread".into(), "Chat".into(), cx);
            assert!(app.input.read(cx).text().is_empty());
            app.apply(2, Update::Models(vec![], info("other")), cx);
            assert!(app.input.read(cx).text().is_empty());
            app.apply(2, Update::Models(vec![], info("env")), cx);
            assert_eq!(app.input.read(cx).text(), text);
            assert_eq!(app.reply_context(text)[0]["text"], "output");
            assert_eq!(
                std::fs::read(&app.draft.attachments[0].path).unwrap(),
                b"data"
            );
            assert!(app.draft.uploads.is_empty());
            while let Ok((_, command)) = requests.try_recv() {
                assert!(!matches!(command, Command::Send { .. }));
            }
            app.pending = Some(2);
            app.apply(2, Update::Sent(Err("Connection lost".into())), cx);
            assert!(slot.restore().unwrap().is_some());
            app.pending = Some(2);
            app.apply(2, Update::Sent(Ok(None)), cx);
            assert!(slot.restore().unwrap().is_none());
            app.input.update(cx, |input, cx| input.reset("second", cx));
            app.save_draft(cx);
            assert_eq!(slot.restore().unwrap().unwrap().draft.text, "second");
            app.servers.forget(&base);
            assert!(slot.restore().unwrap().is_none());
        });
    }

    #[gpui::test]
    fn outbox_runs_in_order_without_stealing_focus_or_replaying_dispatched_work(
        cx: &mut gpui::TestAppContext,
    ) {
        let base = format!("outbox-test:{}", crate::compose::new_id().unwrap());
        let model = Model {
            instance_id: "provider".into(),
            slug: "first".into(),
            label: "First".into(),
        };
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"a","title":"Alpha","workspaceRoot":"/a"},{"id":"b","title":"Beta","workspaceRoot":"/b"}],"threads":[]}}));
        let projects = shell.projects();
        for p in &projects {
            let key = Slot::for_project(&base, "env", &p.id, &p.root).unwrap();
            key.fresh()
                .unwrap()
                .save(
                    Snapshot {
                        text: p.id.clone(),
                        options: LaunchOptions::default(),
                        model: Some(model.clone()),
                        files: vec![],
                    },
                    true,
                )
                .unwrap();
        }
        let expected = Slot::list(&base).unwrap();
        assert_eq!(expected.len(), 2);
        let (commands, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(1, base.clone());
            env.status = Status::Connected;
            env.access = Access {
                epoch: 4,
                read: true,
                operate: true,
                ..Default::default()
            };
            env.projects = projects;
            app.environments.push(env);
            app.screen = Screen::List;
            let info = crate::environment_settings::Info::decode(
                &json!({"environment":{"environmentId":"env"}}),
            );
            app.apply(1, Update::Models(vec![model], Some(Box::new(info))), cx);
            app
        });
        for (i, entry) in expected.iter().enumerate() {
            let (
                1,
                Command::Send {
                    epoch: 4,
                    destination:
                        Destination::New {
                            ticket: Some(ticket),
                            project,
                            ..
                        },
                    text,
                },
            ) = calls.try_recv().unwrap()
            else {
                panic!("queued launch");
            };
            assert_eq!(project, text);
            assert_eq!(entry.title, text);
            assert!(calls.is_empty());
            ticket
                .dispatch(&mut crate::compose::Plan {
                    thread_id: String::new(),
                    payload: json!({"initialMessage":{}}),
                })
                .unwrap();
            view.update(cx, |app, cx| {
                assert!(app.screen == Screen::List);
                let result = if i == 0 {
                    Err("No confirmation. Check the thread before retrying.".into())
                } else {
                    Ok(Some(ticket.thread.clone()))
                };
                app.apply(1, Update::Sent(result), cx);
            });
        }
        view.update(cx, |app, cx| {
            app.environments[0].queued_drafts = None;
            app.resume_outbox(1, cx);
            assert!(app.screen == Screen::List);
        });
        assert!(calls.is_empty());
        let remaining = Slot::list(&base).unwrap();
        assert_eq!(remaining.len(), 1);
        assert!(remaining[0].dispatched);
        Slot::forget(&base);
    }
}
