use super::*;

impl App {
    pub(super) fn reset_input(&mut self, cx: &mut Context<Self>) {
        self.input = cx.new(|cx| TextInput::new("Message", "", cx));
        self.send_error = None;
        self.show_models = false;
        cx.subscribe(&self.input, |this, _, _: &Edited, cx| {
            this.send_error = None;
            cx.notify();
        })
        .detach();
    }

    pub(super) fn begin_thread(&mut self, owner: Owner, project: String, cx: &mut Context<Self>) {
        let Some(e) = self.environments.iter().find(|e| e.id == owner) else {
            return;
        };
        if !e.access.operate || !e.access.read {
            return;
        }
        let Some(target) = e.projects.iter().find(|p| p.id == project) else {
            return;
        };
        self.model = target
            .default_model
            .as_ref()
            .and_then(|(instance, slug)| {
                e.models
                    .iter()
                    .find(|m| &m.instance_id == instance && &m.slug == slug)
            })
            .or_else(|| e.models.first())
            .cloned();
        self.reset_input(cx);
        self.show_screen(Screen::New { owner, project }, cx);
        cx.notify();
    }

    fn destination(&self) -> Result<(Owner, u64, Destination), &'static str> {
        let owner = match self.screen {
            Screen::Thread { owner, .. } | Screen::New { owner, .. } => owner,
            _ => return Err("Choose a thread."),
        };
        let e = self
            .environments
            .iter()
            .find(|e| e.id == owner)
            .ok_or("Environment unavailable.")?;
        if !matches!(e.status, Status::Connected) {
            return Err("Waiting for the environment to reconnect.");
        }
        if !e.access.read || !e.access.operate {
            return Err("This connection cannot send messages.");
        }
        let destination = match &self.screen {
            Screen::New { project, .. } => {
                if !e.projects.iter().any(|p| p.id == *project) {
                    return Err("Project no longer available.");
                }
                let model = self
                    .model
                    .as_ref()
                    .filter(|m| e.models.contains(m))
                    .ok_or("Select an available model.")?;
                Destination::New {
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
                if self.settings.prefs.queue {
                    Destination::Queue(id.clone())
                } else {
                    Destination::Thread(id.clone())
                }
            }
            _ => unreachable!(),
        };
        Ok((owner, e.access.epoch, destination))
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Ok((owner, epoch, destination)) = self.destination() else {
            return;
        };
        let text = self.input.read(cx).text();
        if text.trim().is_empty() {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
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
            self.send_error = Some("Connection unavailable.".into());
        } else {
            self.pending = Some(owner);
        }
        cx.notify();
    }

    pub(super) fn composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .flex_none()
            .p_3()
            .border_t_1()
            .border_color(rgb(LINE))
            .flex()
            .flex_col()
            .gap_2();
        if let Some(error) = &self.send_error {
            bar = bar.child(div().text_color(rgb(ERROR)).child(error.clone()));
        }
        if self.pending.is_some() {
            return bar.child(label("Sending…"));
        }
        if let Err(error) = self.destination() {
            return bar.child(label(error));
        }
        let enabled = !self.input.read(cx).text().trim().is_empty();
        bar.on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
            let key = &event.keystroke;
            if key.key != "enter" || !this.input.read(cx).focus_handle(cx).is_focused(window) {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            if key.modifiers.platform || (!key.modifiers.shift && !this.settings.prefs.newline) {
                if !event.is_held {
                    this.send(window, cx);
                }
            } else {
                this.input.update(cx, |input, cx| input.newline(window, cx));
            }
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .debug_selector(|| "message-input".into())
                        .child(self.input.clone()),
                )
                .child(
                    div()
                        .id("send")
                        .debug_selector(|| "send".into())
                        .flex_none()
                        .px_3()
                        .h(px(44.))
                        .flex()
                        .items_center()
                        .rounded_lg()
                        .bg(rgb(if enabled { ACCENT } else { PANEL }))
                        .text_color(rgb(if enabled { TEXT } else { MUTED }))
                        .when(enabled, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                        })
                        .child("Send"),
                ),
        )
    }

    pub(super) fn new_thread_screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Screen::New { owner, project } = &self.screen else {
            unreachable!()
        };
        let e = self.environments.iter().find(|e| e.id == *owner);
        let title = e
            .and_then(|e| e.projects.iter().find(|p| &p.id == project))
            .map(|p| p.title.clone())
            .unwrap_or_default();
        let models = e.map(|e| e.models.as_slice()).unwrap_or_default();
        let selected = self
            .model
            .as_ref()
            .filter(|m| models.contains(m))
            .map(|m| m.label.clone())
            .unwrap_or_else(|| "Choose model".into());
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("cancel-new")
                            .debug_selector(|| "cancel-new".into())
                            .py_3()
                            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
                            .child("Cancel"),
                    )
                    .child(
                        div()
                            .text_size(px(23.))
                            .font_weight(FontWeight::BOLD)
                            .child("New thread"),
                    ),
            )
            .child(
                div()
                    .id("new-options")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .px_4()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .child(e.map(|e| e.base.clone()).unwrap_or_default()),
                    )
                    .child(
                        div()
                            .py_3()
                            .child(label("Project root · Approval required")),
                    )
                    .when(models.is_empty(), |d| {
                        d.child(label("No available models reported by the server."))
                    })
                    .when(!models.is_empty(), |d| {
                        d.child(
                            div()
                                .id("pick-model")
                                .debug_selector(|| "pick-model".into())
                                .p_3()
                                .rounded_lg()
                                .bg(rgb(self.settings.prefs.appearance.palette().panel))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.pending.is_none() {
                                        this.show_models = !this.show_models;
                                        cx.notify();
                                    }
                                }))
                                .child(selected),
                        )
                    })
                    .when(self.show_models, |d| {
                        d.children(models.iter().enumerate().map(|(index, model)| {
                            let model = model.clone();
                            div()
                                .id(("model", index))
                                .debug_selector(|| format!("model-{index}"))
                                .p_3()
                                .border_b_1()
                                .border_color(rgb(LINE))
                                .child(model.label.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.model = Some(model.clone());
                                    this.show_models = false;
                                    cx.notify();
                                }))
                        }))
                    }),
            )
            .child(self.composer(cx))
    }
}
