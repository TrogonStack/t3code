use super::{outgoing::Route, *};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct FollowUp {
    choosing: bool,
    last_tick: Option<Instant>,
    stream: Option<Mark>,
}

#[derive(Debug, PartialEq)]
struct Mark {
    id: String,
    length: usize,
}

fn tick_due(old: Option<&Mark>, new: Option<&Mark>, elapsed: Option<Duration>) -> bool {
    let Some(new) = new else { return false };
    match old {
        Some(previous) if previous.id == new.id => {
            new.length > previous.length && elapsed.is_none_or(|d| d >= Duration::from_millis(320))
        }
        _ => true,
    }
}

impl App {
    pub(super) fn running_turn(&self) -> bool {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return false;
        };
        self.environments
            .iter()
            .find(|env| env.id == *owner)
            .is_some_and(|env| env.rows.iter().any(|row| row.id == *id && row.running))
    }

    pub(super) fn observe_stream(&mut self, entries: &[Entry], just_opened: bool) {
        let latest = entries.iter().rev().find_map(|entry| {
            let meta = self.media.rows.get(&entry.id)?;
            (entry.kind == Kind::Assistant && meta.streaming).then(|| Mark {
                id: meta.message.clone().unwrap_or_else(|| entry.id.clone()),
                length: entry.text.encode_utf16().count(),
            })
        });
        if just_opened {
            self.follow_up = FollowUp {
                stream: latest,
                ..Default::default()
            };
            return;
        }
        let now = Instant::now();
        let due = tick_due(
            self.follow_up.stream.as_ref(),
            latest.as_ref(),
            self.follow_up
                .last_tick
                .map(|last| now.duration_since(last)),
        );
        self.follow_up.stream = latest;
        if due && self.active && self.settings.prefs.streaming_haptics {
            self.follow_up.last_tick = Some(now);
            crate::phone::selection_tick();
        }
    }

    pub(super) fn reset_input(&mut self, cx: &mut Context<Self>) {
        self.follow_up.choosing = false;
        let new = matches!(self.screen, Screen::New { .. });
        let prompt = if new {
            self.local("Ask anything")
        } else {
            self.reply_prompt()
        };
        self.input = cx.new(|cx| {
            TextInput::new(&prompt, "", cx)
                .multiline(px(23.), px(92.))
                .inline()
        });
        self.send_error = None;
        self.draft_voice = None;
        self.draft.clear();
        cx.subscribe(
            &self.input,
            |app, input, edit: &crate::input::BeforeEdit, _| {
                if app.input == input {
                    app.record_field_change(edit);
                }
            },
        )
        .detach();
        cx.subscribe(&self.input, |this, input, _: &Edited, cx| {
            if this.input != input {
                return;
            }
            this.prune_attachment_refs(cx);
            this.defer_save_draft(cx);
            this.follow_up.choosing = false;
            this.send_error = None;
            cx.notify();
        })
        .detach();
    }

    pub(super) fn begin_thread(&mut self, owner: Owner, project: String, cx: &mut Context<Self>) {
        self.begin_selected_thread(owner, project, None, cx);
    }

    pub(super) fn begin_fresh_thread(
        &mut self,
        owner: Owner,
        project: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let Ok(slot) = self.fresh_slot(owner, &project) else {
            self.send_error = Some("Could not save the draft on this device.".into());
            cx.notify();
            return false;
        };
        self.begin_selected_thread(owner, project.clone(), slot.clone(), cx);
        self.active_slot() == slot
            && matches!(&self.screen,Screen::New{owner:current,project:id} if *current==owner && id==&project)
    }

    pub(super) fn begin_selected_thread(
        &mut self,
        owner: Owner,
        project: String,
        slot: Option<crate::outbox::Slot>,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() {
            return;
        }
        let Some(e) = self.environments.iter().find(|e| e.id == owner) else {
            return;
        };
        if !e.access.operate || !e.access.read {
            return;
        }
        let Some(target) = e.projects.iter().find(|p| p.id == project) else {
            return;
        };
        let selected_model = target
            .default_model
            .as_ref()
            .and_then(|(instance, slug)| {
                e.models
                    .iter()
                    .find(|m| &m.instance_id == instance && &m.slug == slug)
            })
            .or_else(|| e.models.first())
            .cloned();
        if self.screen == Screen::Usage {
            self.close_usage();
        }
        self.save_draft(cx);
        self.discard_draft_uploads();
        self.model = selected_model;
        self.show_screen(Screen::New { owner, project }, cx);
        self.reset_input(cx);
        self.load_draft(cx);
        self.select_slot(slot);
        self.recover_draft(cx);
        self.remember_focused_project(cx);
        cx.notify();
    }

    pub(super) fn destination(
        &self,
        queue: bool,
    ) -> Result<(Owner, u64, Destination), &'static str> {
        let owner = match self.screen {
            Screen::Thread { owner, .. } | Screen::New { owner, .. } => owner,
            _ => return Err("Choose a thread."),
        };
        let e = self
            .environments
            .iter()
            .find(|e| e.id == owner)
            .ok_or("Unavailable environment")?;
        if !matches!(e.status, Status::Connected) {
            return Err("Environment offline");
        }
        if e.draining.is_some() || self.outgoing.sending(owner) {
            return Err("Sending…");
        }
        if !e.access.read || !e.access.operate {
            return Err("Read-only");
        }
        let destination = match &self.screen {
            Screen::New { project, .. } => {
                if !e.projects.iter().any(|p| p.id == *project) {
                    return Err("This project is no longer available.");
                }
                let model = self
                    .model
                    .as_ref()
                    .filter(|m| e.models.contains(m))
                    .ok_or("Choose model")?;
                if self.has_failed_upload() {
                    return Err("Retry or remove the failed attachment");
                }
                Destination::New {
                    ticket: None,
                    files: self.draft.attachments.clone(),
                    options: Box::new(self.draft_options(e, project, model)?),
                    project: project.clone(),
                    model: model.clone(),
                }
            }
            Screen::Thread { id, .. } => {
                if !e.rows.iter().any(|row| row.id == *id && row.writable) {
                    return Err("This thread is read only.");
                }
                if self.transcript.is_none() || self.thread_error.is_some() {
                    return Err("Waiting for the thread.");
                }
                if queue {
                    Destination::Queue(id.clone())
                } else {
                    Destination::Thread(id.clone())
                }
            }
            _ => unreachable!(),
        };
        Ok((owner, e.access.epoch, destination))
    }

    pub(super) fn send(&mut self, queue: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.draft_voice.is_some() || self.draft.picking {
            return;
        }
        let queue = if matches!(self.screen, Screen::Thread { .. }) {
            if self.queue.busy() || self.decline_with_message(window, cx) {
                return;
            }
            queue || self.must_queue()
        } else {
            queue
        };
        match self.route(queue) {
            Route::Live => self.deliver(queue, window, cx),
            Route::Outbox => self.hold_reply(queue, window, cx),
            Route::Blocked(_) => {}
        }
    }

    pub(super) fn deliver(&mut self, queue: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Ok((owner, epoch, mut destination)) = self.destination(queue) else {
            return;
        };
        let text = self.input.read(cx).text();
        if text.trim().is_empty() && self.draft.attachments.is_empty() {
            return;
        }
        if let Destination::Thread(id) | Destination::Queue(id) = &destination {
            let context = self.reply_context(&text);
            if !self.draft.attachments.is_empty() || !context.is_empty() {
                if self.has_failed_upload() || self.composer_env().is_none() {
                    return;
                }
                destination = Destination::Reply {
                    id: id.clone(),
                    queue,
                    files: self.draft.attachments.clone(),
                    context,
                    ticket: None,
                };
            }
        }
        if let Err(message) = self.stage_draft(&mut destination, &text) {
            self.send_error = Some(message);
            cx.notify();
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.follow_up.choosing = false;
        self.send_error = None;
        if self
            .commands
            .try_send((
                owner,
                Command::Send {
                    epoch,
                    destination,
                    text,
                },
            ))
            .is_err()
        {
            self.resolve_draft(&Err("Environment offline".into()));
            self.send_error = Some("Environment offline".into());
        } else {
            self.pending = Some(owner);
        }
        cx.notify();
    }

    pub(super) fn composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.settings.prefs.appearance.palette();
        let mut bar = div()
            .flex_none()
            .px(px(12.))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap_2();
        let Screen::Thread { owner, .. } = self.screen else {
            return bar;
        };
        let Some(env) = self.environments.iter().find(|e| e.id == owner) else {
            return bar;
        };
        if let Some(menu) = self.thread_composer_picker(cx) {
            return div().flex_1().min_h_0().flex().flex_col().child(menu);
        }
        let problem = self.send_error.clone().or_else(|| {
            self.has_failed_upload()
                .then(|| self.local("Retry or remove the failed attachment"))
        });
        let queue = self.settings.prefs.queue;
        if let Some(controls) = self.queue_panel(cx) {
            bar = bar.child(controls);
        }
        bar = bar.children(problem.map(|text| {
            div()
                .debug_selector(|| "composer-error".into())
                .px(px(14.))
                .py(px(3.))
                .rounded(px(12.))
                .bg(appearance::tint(palette.bg, 0.92))
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(rgb(palette.danger))
                .child(text)
        }));
        if self.queue.edit.is_some() {
            return bar;
        }
        if self.follow_up.choosing
            && self.running_turn()
            && !self.must_queue()
            && self.composer_ready(cx)
        {
            let mut menu = div()
                .flex()
                .flex_col()
                .rounded(px(20.))
                .bg(rgb(palette.panel))
                .text_color(rgb(palette.text));
            for queued in [queue, !queue] {
                let (id, title, detail) = if queued {
                    ("send-queue", "Queue", "Run after the current turn")
                } else {
                    ("send-steer", "Steer", "Interrupt what the agent is doing")
                };
                let title = self.local(title);
                menu = menu.child(
                    controls::row_button(id, title.clone().into())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(title)
                                .child(
                                    div()
                                        .text_color(rgb(palette.muted))
                                        .text_size(px(14.))
                                        .child(self.local(detail)),
                                ),
                        )
                        .when(queue == queued, |d| {
                            d.child(crate::icons::checkmark(palette.accent))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.running_turn() && this.follow_up.choosing {
                                this.send(queued, window, cx);
                            }
                        })),
                );
            }
            let cancel = self.local("Cancel");
            bar = bar.child(
                menu.child(
                    controls::row_button("cancel-follow-up", cancel.clone().into())
                        .child(cancel)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.follow_up.choosing = false;
                            cx.notify();
                        })),
                ),
            );
        }
        bar.child(self.thread_editor(env, cx))
            .children(match self.route(queue) {
                Route::Blocked(note) => Some(
                    div()
                        .debug_selector(|| "composer-note".into())
                        .px(px(14.))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(rgb(palette.muted))
                        .child(self.local(note)),
                ),
                _ => None,
            })
    }

    pub(super) fn with_follow_up_choice(
        &self,
        button: gpui::Stateful<gpui::Div>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let choose = cx.listener(|app, _: &(), _, cx| {
            app.follow_up.choosing = true;
            cx.notify();
        });
        button
            .relative()
            .aria_description(self.local("Choose how to send this message"))
            .child(
                gpui::canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, Default::default()),
                    move |_, hit, window, _| {
                        window.on_mouse_event(
                            move |event: &gpui::LongPressEvent, phase, window, cx| {
                                if phase == gpui::DispatchPhase::Bubble
                                    && event.phase == gpui::TouchPhase::Started
                                    && hit.is_hovered_at(event.start_position, window)
                                {
                                    window.prevent_default();
                                    choose(&(), window, cx);
                                }
                            },
                        );
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};

    #[test]
    fn assistant_ticks_require_growth_or_a_new_stream() {
        let a = Mark {
            id: "a".into(),
            length: 5,
        };
        let b = Mark {
            id: "a".into(),
            length: 6,
        };
        let c = Mark {
            id: "b".into(),
            length: 1,
        };
        assert!(!tick_due(
            Some(&a),
            Some(&b),
            Some(Duration::from_millis(319))
        ));
        assert!(tick_due(
            Some(&a),
            Some(&b),
            Some(Duration::from_millis(320))
        ));
        assert!(!tick_due(Some(&a), Some(&a), None));
        assert!(!tick_due(Some(&b), Some(&a), None));
        assert!(tick_due(Some(&a), Some(&c), Some(Duration::ZERO)));
        assert!(!tick_due(Some(&a), None, None));
    }

    #[gpui::test]
    fn reply_editor_keeps_unsent_files_scoped_and_recovers_after_failure(
        cx: &mut gpui::TestAppContext,
    ) {
        use serde_json::json;
        let (commands, rx) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window,cx| {
            window.resize(gpui::size(px(390.),px(844.)));
            let mut app = App::new(commands,window,cx);
            let mut shell = crate::shell_model::Shell::default();
            shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Example","workspaceRoot":"/project"}],"threads":[]}}));
            for owner in [1,2] {
                let mut env = Environment::new(owner, format!("https://{owner}.test"));
                env.status = Status::Connected;
                env.access = Access {read:true, operate:true, epoch:owner, ..Default::default()};
                env.projects = shell.projects();
                env.rows.push(ThreadRow { id:"same".into(), project_id:"p".into(), writable:true, ..Default::default() });
                app.environments.push(env);
            }
            app.open(2, "same".into(), "Test".into(), cx);
            app.apply(2, Update::Transcript("same".into(), vec![]),cx);
            app
        });
        draw(cx);
        tap(cx, "draft-options");
        assert!(cx.debug_bounds("draft-attach-library").is_some());
        assert!(cx.debug_bounds("pick-model").is_none());
        tap(cx, "close-draft-menu");
        tap(cx, "message-input");
        cx.simulate_input(
            "first
second",
        );
        draw(cx);
        let file = std::sync::Arc::new(crate::net::uploads::Picked {
            reference: None,
            name: "photo.png".into(),
            path: std::env::temp_dir().join(crate::compose::new_id().unwrap()),
            mime: "image/png".into(),
            size: 4,
            is_pasted_text: false,
        });
        view.update(cx, |app, cx| {
            assert_eq!(
                app.input.read(cx).text(),
                "first
second"
            );
            app.draft.attachments.push(file.clone());
            app.sync_draft_uploads();
            app.open(1, "same".into(), "Other".into(), cx);
            assert!(app.input.read(cx).text().is_empty());
            assert!(app.draft.attachments.is_empty());
            app.open(2, "same".into(), "Test".into(), cx);
            app.apply(2, Update::Transcript("same".into(), vec![]), cx);
            assert_eq!(
                app.input.read(cx).text(),
                "first
second"
            );
            app.input.update(cx, |field, cx| field.reset("", cx));
            app.apply(
                1,
                Update::Upload(crate::net::uploads::Change {
                    epoch: 1,
                    file: file.clone(),
                    status: crate::net::uploads::Status::Failed,
                }),
                cx,
            );
            assert!(!app.has_failed_upload());
        });
        draw(cx);
        tap(cx, "send");
        let mut sent = false;
        while let Ok((owner, cmd)) = rx.try_recv() {
            match cmd {
                Command::DraftUploads(_) => assert_eq!(owner, 2),
                Command::Send {
                    destination: Destination::Reply { id, files, .. },
                    text,
                    epoch,
                } => {
                    assert_eq!((owner, epoch), (2, 2));
                    assert_eq!(id, "same");
                    assert!(text.is_empty());
                    assert!(std::sync::Arc::ptr_eq(&files[0], &file));
                    sent = true;
                }
                Command::Send { .. } => panic!("expected rich reply"),
                _ => {}
            }
        }
        assert!(sent);
        view.update(cx, |app, cx| {
            app.apply(2, Update::Sent(Err("Retry".into())), cx);
            assert_eq!(app.draft.attachments.len(), 1);
            app.environments[1].rows[0].writable = false;
            cx.notify();
        });
        draw(cx);
        assert!(cx.debug_bounds("message-input").is_some());
        while rx.try_recv().is_ok() {}
        tap(cx, "send");
        assert!(rx.is_empty());
    }

    #[gpui::test]
    fn long_press_selects_queue_for_one_message_only(cx: &mut gpui::TestAppContext) {
        let (commands, requests) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(800.)));
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(1, "https://one.test".into());
            env.access = Access {
                read: true,
                operate: true,
                epoch: 3,
                ..Default::default()
            };
            env.status = Status::Connected;
            env.rows.push(ThreadRow {
                id: "a".into(),
                writable: true,
                running: true,
                ..Default::default()
            });
            app.environments.push(env);
            app.screen = Screen::Thread {
                owner: 1,
                id: "a".into(),
                title: "Test".into(),
            };
            app.transcript = Some(vec![]);
            app.reset_input(cx);
            app
        });
        draw(cx);
        tap(cx, "message-input");
        cx.simulate_input("next");
        draw(cx);
        let position = cx.debug_bounds("send").unwrap().center();
        cx.simulate_event(gpui::LongPressEvent {
            phase: gpui::TouchPhase::Started,
            start_position: position,
            position,
        });
        draw(cx);
        assert!(requests.is_empty());
        tap(cx, "send-queue");
        assert!(
            matches!(requests.try_recv(),Ok((1,Command::Send{destination:Destination::Queue(id),..})) if id=="a")
        );
        view.update(cx, |app, cx| {
            assert!(!app.settings.prefs.queue);
            app.apply(1, Update::Sent(Ok(None)), cx);
        });
        draw(cx);
        tap(cx, "message-input");
        cx.simulate_input("again");
        draw(cx);
        tap(cx, "send");
        assert!(
            matches!(requests.try_recv(),Ok((1,Command::Send{destination:Destination::Thread(id),..})) if id=="a")
        );
    }
}

#[cfg(test)]
#[gpui::test]
fn stream_marks_follow_message_state_even_when_shell_is_idle(cx: &mut gpui::TestAppContext) {
    use crate::net::transcript::Media;
    use serde_json::json;
    let (tx, _rx) = async_channel::unbounded();
    let (view, cx) = cx.add_window_view(|window, cx| App::new(tx, window, cx));
    view.update(cx,|app,_|{
        app.active=true;
        app.settings.prefs.streaming_haptics=true;
        let mut entries=vec![Entry{id:"r".into(),kind:Kind::Assistant,text:"hello".into()}];
        let frame=|streaming|Media::read(&json!({"kind":"event","event":{"type":"turn-item.updated","payload":{"type":"assistant_message","id":"r","messageId":"m","streaming":streaming}}})).unwrap();
        app.media.receive(frame(true));
        app.observe_stream(&entries,true);
        assert!(app.follow_up.last_tick.is_none());
        entries[0].text="hello😀".into();
        app.observe_stream(&entries,false);
        assert!(app.follow_up.last_tick.is_some());
        assert_eq!(app.follow_up.stream.as_ref().unwrap().length,7);
        app.media.receive(frame(false));
        app.follow_up.last_tick=None;
        entries[0].text="settled message".into();
        app.observe_stream(&entries,false);
        assert!(app.follow_up.last_tick.is_none() && app.follow_up.stream.is_none());
    });
}
