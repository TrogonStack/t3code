//! Thread pop-out windows: a second native window that shows one thread's transcript and
//! composer. The main window owns the connection and subscriptions; a pop-out is a view of
//! the same `MainView`, so it shares drafts, sends and shell state instead of starting a client.

use super::*;
use gpui::{
    AnyWindowHandle, Bounds, TitlebarOptions, WindowBounds, WindowId, WindowOptions, px, size,
};
use gpui_component::menu::PopupMenuItem;
use gpui_component::{Disableable, Root, TitleBar};

/// Call tokens for pop-out sends. Kept clear of the group, settings and attachment ranges.
const TOKEN_BASE: u64 = 1 << 30;
const TOKEN_LIMIT: u64 = super::group_menu::TOKEN_BASE;
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(TOKEN_BASE);

pub(super) fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

fn next_token() -> u64 {
    NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
}

/// Secondary transcript subscriptions. 0 belongs to the main window's `SelectThread`.
const SUBSCRIPTION_BASE: u64 = 1 << 32;
static NEXT_SUBSCRIPTION: AtomicU64 = AtomicU64::new(SUBSCRIPTION_BASE);

fn next_subscription() -> u64 {
    NEXT_SUBSCRIPTION.fetch_add(1, Ordering::Relaxed)
}

pub(super) struct Popout {
    pub key: u64,
    pub environment: String,
    pub thread_id: String,
    pub title: String,
    pub window: AnyWindowHandle,
    pub transcript: Option<Result<Vec<Entry>, String>>,
    pub list: ListState,
    pub composer: Entity<TextareaState>,
    pub sending: bool,
    pub send_token: Option<u64>,
    pub error: Option<String>,
}

impl MainView {
    pub(super) fn thread_popout_windows_enabled(&self) -> bool {
        self.popout_windows_enabled
    }

    pub(super) fn thread_popout_menu_available_for(&self, environment: &str) -> bool {
        if !self.thread_popout_windows_enabled() {
            return false;
        }
        if self.connected_environment_id() == Some(environment) {
            return true;
        }
        self.environments
            .iter()
            .any(|candidate| candidate.id == environment && candidate.connected)
            && self
                .session_permissions
                .get(environment)
                .is_some_and(|permission| permission.grants(ScopeRequirement::OrchestrationRead))
    }

    /// The attached environment uses the main action channel; a linked environment uses the
    /// connection this app already follows for it. The environment id is the authority, even
    /// while the primary socket is down.
    pub(super) fn popout_environment_is_primary(&self, environment: &str) -> bool {
        self.connected_environment_id() == Some(environment)
            || self.primary_environment_id.as_deref() == Some(environment)
    }

    fn popout_action_sender(&self, environment: &str) -> Option<ActionSender> {
        if self.popout_environment_is_primary(environment) {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn popout_title(&self, environment: &str, thread_id: &str) -> Option<String> {
        let title = if self.popout_environment_is_primary(environment) {
            self.shell().and_then(|shell| {
                shell
                    .rows
                    .iter()
                    .find(|row| row.id == thread_id)
                    .map(|row| row.title.clone())
            })
        } else {
            self.environments
                .iter()
                .find(|candidate| candidate.id == environment)
                .and_then(|candidate| candidate.thread_titles.get(thread_id).cloned())
        };
        title.filter(|title| !title.is_empty())
    }

    pub(super) fn is_thread_popped_out(&self, environment: &str, thread_id: &str) -> bool {
        self.popouts
            .iter()
            .any(|popout| popout.environment == environment && popout.thread_id == thread_id)
    }

    pub(super) fn popout_index_for_window(&self, window: &Window) -> Option<usize> {
        let id = window.window_handle().window_id();
        self.popouts
            .iter()
            .position(|popout| popout.window.window_id() == id)
    }

    pub(super) fn thread_popout_context_menu(
        &self,
        menu: PopupMenu,
        environment: &str,
        thread_id: &str,
        view: Entity<Self>,
    ) -> PopupMenu {
        if !self.thread_popout_menu_available_for(environment) {
            return menu;
        }
        let popped = self.is_thread_popped_out(environment, thread_id);
        let thread = thread_id.to_owned();
        let environment = environment.to_owned();
        menu.item(
            PopupMenuItem::new(if popped {
                "Return to main window"
            } else {
                "Pop out into window"
            })
            .icon(Icon::new(Icons::ExternalLink))
            .on_click(move |_, window, cx| {
                let thread = thread.clone();
                let environment = environment.clone();
                view.update(cx, |this, cx| {
                    if popped {
                        this.return_popout_to_main(&environment, &thread, cx);
                    } else {
                        this.open_thread_popout(environment, thread, window, cx);
                    }
                });
            }),
        )
    }

    /// Opens the thread's window, or raises the one it already has.
    pub(super) fn open_thread_popout(
        &mut self,
        environment: String,
        thread_id: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.thread_popout_menu_available_for(&environment) {
            return;
        }
        if let Some(popout) = self
            .popouts
            .iter()
            .find(|popout| popout.environment == environment && popout.thread_id == thread_id)
        {
            let _ = popout
                .window
                .update(cx, |_, window, _| window.activate_window());
            return;
        }
        let title = self
            .popout_title(&environment, &thread_id)
            .unwrap_or_else(|| "Thread".to_owned());
        let view = cx.entity();
        let key = next_subscription();
        let main_window = self.notification_window;
        // Opening a window draws it immediately. Do that after this `MainView` update returns,
        // or the new root would try to lease the same entity twice.
        cx.defer(move |cx| {
            let main = view.read(cx);
            if !main.thread_popout_menu_available_for(&environment)
                || main.is_thread_popped_out(&environment, &thread_id)
            {
                return;
            }
            let Some(sender) = main.popout_action_sender(&environment) else {
                return;
            };
            let Ok(composer) = main_window.update(cx, |_, window, cx| {
                cx.new(|cx| TextareaState::new(window, cx))
            }) else {
                return;
            };
            let window_title = title.clone();
            let bounds = Bounds::centered(None, size(px(720.), px(820.)), cx);
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(360.), px(420.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(window_title.into()),
                        ..TitleBar::title_bar_options()
                    }),
                    ..TitleBar::window_options()
                },
                {
                    let view = view.clone();
                    move |window, cx| {
                        let view = view.clone();
                        cx.new(|cx| Root::new(view, window, cx))
                    }
                },
            );
            let Ok(handle) = opened else {
                return;
            };
            let popout_window: AnyWindowHandle = handle.into();
            let _ = view.update(cx, |this, cx| {
                if sender
                    .try_send(Action::SubscribeThread {
                        key,
                        thread_id: Some(thread_id.clone()),
                    })
                    .is_err()
                {
                    let _ = popout_window.update(cx, |_, window, _| window.remove_window());
                    return;
                }
                this.popouts.push(Popout {
                    key,
                    environment,
                    thread_id,
                    title,
                    window: popout_window,
                    transcript: None,
                    list: ListState::new(0, ListAlignment::Top, px(600.)),
                    composer,
                    sending: false,
                    send_token: None,
                    error: None,
                });
                cx.notify();
            });
        });
    }

    /// Closes the thread's window, which returns the thread to the main window.
    pub(super) fn close_thread_popout(
        &mut self,
        environment: &str,
        thread_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .popouts
            .iter()
            .position(|popout| popout.environment == environment && popout.thread_id == thread_id)
        else {
            return;
        };
        let popout = self.popouts.remove(index);
        self.teardown_popout(popout, cx);
        cx.notify();
    }

    fn teardown_popout(&self, popout: Popout, cx: &mut Context<Self>) {
        self.unsubscribe_popout(&popout);
        let window = popout.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        });
    }

    fn unsubscribe_popout(&self, popout: &Popout) {
        if let Some(sender) = self.popout_action_sender(&popout.environment) {
            let _ = sender.try_send(Action::SubscribeThread {
                key: popout.key,
                thread_id: None,
            });
        }
    }

    pub(super) fn close_thread_popouts_for_environment(
        &mut self,
        environment: &str,
        cx: &mut Context<Self>,
    ) {
        let (closing, remaining): (Vec<_>, Vec<_>) = self
            .popouts
            .drain(..)
            .partition(|popout| popout.environment == environment);
        self.popouts = remaining;
        if closing.is_empty() {
            return;
        }
        for popout in closing {
            self.teardown_popout(popout, cx);
        }
        cx.notify();
    }

    fn return_popout_to_main(
        &mut self,
        environment: &str,
        thread_id: &str,
        cx: &mut Context<Self>,
    ) {
        let primary = self.popout_environment_is_primary(environment);
        self.close_thread_popout(environment, thread_id, cx);
        let main = self.notification_window;
        let view = cx.weak_entity();
        let environment = environment.to_owned();
        let thread_id = thread_id.to_owned();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    if primary && this.popout_environment_is_primary(&environment) {
                        this.open_thread(Some(thread_id), cx);
                    } else if !primary {
                        this.open_thread_target_with_intent(
                            &environment,
                            &thread_id,
                            crate::settings::SideThreadOpenIntent::Main,
                            window,
                            cx,
                        );
                    }
                });
                window.activate_window();
            });
        });
    }

    pub(super) fn route_popout_transcript(
        &mut self,
        environment: &str,
        key: u64,
        id: String,
        transcript: Result<Vec<Entry>, String>,
        cx: &mut Context<Self>,
    ) {
        let title = self.popout_title(environment, &id);
        let Some(popout) = self.popouts.iter_mut().find(|popout| {
            popout.environment == environment && popout.key == key && popout.thread_id == id
        }) else {
            return;
        };
        let previous = popout.transcript.replace(transcript.clone());
        reconcile_transcript(&mut popout.list, previous.as_ref(), &transcript);
        if let Some(title) = title {
            popout.title = title;
        }
        cx.notify();
    }

    pub(super) fn on_popout_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some(index) = self
            .popouts
            .iter()
            .position(|popout| popout.send_token == Some(token))
        else {
            return;
        };
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        let Some(popout) = self.popouts.get_mut(index) else {
            return;
        };
        popout.sending = false;
        popout.send_token = None;
        match event {
            CallEvent::Done(_) => {
                popout.error = None;
                let composer = popout.composer.clone();
                let window = popout.window;
                let _ = window.update(cx, |_, window, cx| {
                    composer.update(cx, |composer, cx| composer.set_value("", window, cx));
                });
            }
            CallEvent::Failed(error) => popout.error = Some(error),
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    pub(super) fn popout_send(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(index) = self.popouts.iter().position(|popout| popout.key == key) else {
            return;
        };
        let popout = &self.popouts[index];
        if popout.sending || !self.popout_can_send(popout) {
            return;
        }
        let text = popout.composer.read(cx).value();
        let message = match send::Message::build(&text, &[]) {
            Ok(message) => message,
            Err(message) => {
                if let Some(popout) = self.popouts.get_mut(index) {
                    popout.error = Some(message);
                }
                cx.notify();
                return;
            }
        };
        let environment = popout.environment.clone();
        let thread_id = popout.thread_id.clone();
        let running = self.popout_thread_running(popout);
        let token = next_token();
        let payload = send::dispatch_payload(
            &crate::connection::command_id(),
            &thread_id,
            &crate::connection::new_project_id(),
            &message,
            None,
            send::Delivery::of(running),
        );
        if let Some(popout) = self.popouts.get_mut(index) {
            popout.sending = true;
            popout.send_token = Some(token);
            popout.error = None;
        }
        let sent = match self.popout_action_sender(&environment) {
            Some(sender) => sender
                .try_send(Action::Call {
                    token,
                    call: Call::DispatchCommand,
                    payload,
                })
                .is_ok(),
            None => false,
        };
        if !sent {
            if let Some(popout) = self.popouts.get_mut(index) {
                popout.sending = false;
                popout.send_token = None;
                popout.error = Some("The connection is not ready.".to_owned());
            }
        }
        cx.notify();
    }

    pub(super) fn on_popout_window_closed(&mut self, id: WindowId, cx: &mut Context<Self>) {
        if id == self.notification_window.window_id() {
            self.close_all_thread_popouts(cx);
            return;
        }
        let Some(index) = self
            .popouts
            .iter()
            .position(|popout| popout.window.window_id() == id)
        else {
            return;
        };
        let popout = self.popouts.remove(index);
        self.unsubscribe_popout(&popout);
        cx.notify();
    }

    pub(super) fn close_all_thread_popouts(&mut self, cx: &mut Context<Self>) {
        let popouts: Vec<_> = self.popouts.drain(..).collect();
        for popout in popouts {
            self.teardown_popout(popout, cx);
        }
    }

    fn popout_environment_connected(&self, environment: &str) -> bool {
        if self.popout_environment_is_primary(environment) {
            return self.connected_environment_id() == Some(environment);
        }
        self.environments
            .iter()
            .any(|candidate| candidate.id == environment && candidate.connected)
            && crate::environments::sender(environment).is_some()
    }

    fn popout_thread_accepts_messages(&self, popout: &Popout) -> bool {
        if self.popout_environment_is_primary(&popout.environment) {
            return self.attached_thread_accepts_messages(&popout.thread_id);
        }
        self.environments
            .iter()
            .find(|candidate| candidate.id == popout.environment)
            .is_some_and(|environment| {
                environment
                    .side_threads
                    .get(&popout.thread_id)
                    .is_none_or(|kind| kind.accepts_messages())
            })
    }

    fn popout_side_thread_kind(&self, popout: &Popout) -> Option<crate::side_thread::Kind> {
        if self.popout_environment_is_primary(&popout.environment) {
            return self.attached_side_thread_kind(&popout.thread_id);
        }
        self.environments
            .iter()
            .find(|candidate| candidate.id == popout.environment)
            .and_then(|environment| environment.side_threads.get(&popout.thread_id).copied())
    }

    fn popout_thread_running(&self, popout: &Popout) -> bool {
        let row = if self.popout_environment_is_primary(&popout.environment) {
            self.shell()
                .and_then(|shell| shell.rows.iter().find(|row| row.id == popout.thread_id))
        } else {
            self.environments
                .iter()
                .find(|candidate| candidate.id == popout.environment)
                .and_then(|environment| {
                    environment
                        .rows
                        .iter()
                        .find(|row| row.id == popout.thread_id)
                })
        };
        row.is_some_and(|row| row.top == Some(TopStatus::Working))
    }

    fn popout_can_send(&self, popout: &Popout) -> bool {
        self.popout_environment_connected(&popout.environment)
            && self.popout_thread_accepts_messages(popout)
            && self
                .session_permissions
                .get(&popout.environment)
                .is_some_and(|permission| permission.grants(ScopeRequirement::OrchestrationOperate))
    }

    pub(super) fn popped_out_placeholder(
        &self,
        environment: &str,
        thread_id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let close_environment = environment.to_owned();
        let thread = thread_id.to_owned();
        let show_environment = environment.to_owned();
        let show = thread_id.to_owned();
        v_flex()
            .id("popout-placeholder")
            .debug_selector(|| "popout-placeholder".to_owned())
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child("This thread is in its own window"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("popout-bring-back")
                            .small()
                            .primary()
                            .label("Bring back here")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_thread_popout(&close_environment, &thread, cx)
                            })),
                    )
                    .child(
                        Button::new("popout-show-window")
                            .small()
                            .outline()
                            .label("Show window")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(popout) = this.popouts.iter().find(|popout| {
                                    popout.environment == show_environment
                                        && popout.thread_id == show
                                }) {
                                    let _ = popout
                                        .window
                                        .update(cx, |_, window, _| window.activate_window());
                                }
                            })),
                    ),
            )
            .into_any_element()
    }

    fn popout_transcript_item(
        &mut self,
        key: u64,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(popout) = self.popouts.iter().find(|popout| popout.key == key) else {
            return div().into_any_element();
        };
        let Some(entry) = popout
            .transcript
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|entries| entries.get(ix))
            .cloned()
        else {
            return div().into_any_element();
        };
        if matches!(entry.kind, Kind::HtmlRender(_)) {
            return h_flex()
                .w_full()
                .justify_center()
                .px_6()
                .py_2()
                .child({
                    let lane = div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("An HTML render opens in the main window.");
                    match self.chat_width.lane_max() {
                        Some(max) => lane.max_w(px(max)),
                        None => lane,
                    }
                })
                .into_any_element();
        }
        self.transcript_entry_row(
            &entry,
            false,
            TranscriptSurface::Attached,
            (0., 0.),
            window,
            cx,
        )
    }

    pub(super) fn render_popout(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(popout) = self.popouts.get(index) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let (background, border, input) = (theme.background, theme.border, theme.input);
        let destructive = crate::ui::settings::tokens::Tokens::of(cx).destructive;
        let title = popout.title.clone();
        let transcript = popout.transcript.clone();
        let list_state = popout.list.clone();
        let composer = popout.composer.clone();
        let sending = popout.sending;
        let can_send = self.popout_can_send(popout);
        let provider_subagent = self
            .popout_side_thread_kind(popout)
            .is_some_and(|kind| !kind.accepts_messages());
        let error = popout.error.clone();
        let key = popout.key;
        let thread_id = popout.thread_id.clone();
        let content = match &transcript {
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading...")
                .into_any_element(),
            Some(Err(message)) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .px_6()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(format!("Could not load this thread: {message}"))
                .into_any_element(),
            Some(Ok(entries)) if entries.is_empty() => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No messages yet")
                .into_any_element(),
            Some(Ok(_)) => div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    list(
                        list_state,
                        cx.processor(move |this, ix, window, cx| {
                            this.popout_transcript_item(key, ix, window, cx)
                        }),
                    )
                    .size_full(),
                )
                .into_any_element(),
        };
        let return_environment = popout.environment.clone();
        let return_thread = thread_id.clone();
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                h_flex()
                    .h(px(44.))
                    .flex_shrink_0()
                    .px_3()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        Button::new("popout-return")
                            .small()
                            .outline()
                            .label("Return to main window")
                            .debug_selector(|| "popout-return".to_owned())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.return_popout_to_main(&return_environment, &return_thread, cx)
                            })),
                    ),
            )
            .child(content)
            .children(provider_subagent.then(|| self.provider_subagent_bar(cx)))
            .when(!provider_subagent, |layout| {
                layout.child(
                    v_flex()
                        .flex_shrink_0()
                        .items_center()
                        .p_3()
                        .border_t_1()
                        .border_color(border)
                        .child(
                            v_flex()
                                .w_full()
                                .when_some(self.chat_width.lane_max(), |this, max| {
                                    this.max_w(px(max))
                                })
                                .gap_2()
                                .child(
                                    div()
                                        .w_full()
                                        .min_h(px(64.))
                                        .max_h(px(160.))
                                        .rounded(px(10.))
                                        .border_1()
                                        .border_color(input)
                                        .bg(background)
                                        .px_2()
                                        .py_1()
                                        .child(
                                            Textarea::new(&composer)
                                                .appearance(false)
                                                .bordered(false)
                                                .h(px(60.)),
                                        ),
                                )
                                .children(error.map(|error| {
                                    div().text_xs().text_color(destructive).child(error)
                                }))
                                .child(
                                    h_flex().justify_end().child(
                                        Button::new("popout-send")
                                            .small()
                                            .primary()
                                            .label(if sending { "Sending..." } else { "Send" })
                                            .disabled(sending || !can_send)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.popout_send(key, cx)
                                            })),
                                    ),
                                ),
                        ),
                )
            })
            .into_any_element()
    }
}
