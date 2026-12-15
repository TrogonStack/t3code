//! A secondary thread's transcript and composer in the right panel.
//!
//! The connection owns the subscription; this view only renders what it publishes.

use super::*;
use crate::connection::{Action, ActionSender, Call, command_id};
use crate::side_thread::Kind as SideThreadKind;
use crate::status::CallEvent;
use crate::thread::{Entry, Kind};
use gpui::{EventEmitter, ListAlignment, ListState, Subscription, list};
use std::sync::atomic::{AtomicU64, Ordering};

/// Routed before the project-source dialog, which starts at `1 << 63`.
const TOKEN_BASE: u64 = 3 << 62;

pub fn owns(token: u64) -> bool {
    token >= TOKEN_BASE
}

fn next_token() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub enum ThreadPaneEvent {
    /// Opens this thread in the main view and closes the panel tab.
    OpenInMain(String),
}

pub struct ThreadPane {
    thread_id: String,
    title: String,
    /// `None` for an ordinary thread, which has the normal composer.
    kind: Option<SideThreadKind>,
    actions: ActionSender,
    entries: Vec<Entry>,
    list: ListState,
    chat_width: crate::settings_appearance::ChatWidth,
    composer: Entity<TextareaState>,
    sending: Option<u64>,
    clear_composer: bool,
    error: Option<String>,
    running: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ThreadPaneEvent> for ThreadPane {}

impl ThreadPane {
    pub fn new(
        thread_id: String,
        title: String,
        kind: Option<SideThreadKind>,
        actions: ActionSender,
        chat_width: crate::settings_appearance::ChatWidth,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Reply to this thread")
                .auto_grow(1, 6)
                .submit_on_enter(true)
        });
        let changes = cx.subscribe(&composer, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { shift: false, .. } => this.submit(cx),
            _ => {}
        });
        Self {
            thread_id,
            title,
            kind,
            actions,
            entries: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            chat_width,
            composer,
            sending: None,
            clear_composer: false,
            error: None,
            running: false,
            _subscriptions: vec![changes],
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn set_title(&mut self, title: String, cx: &mut Context<Self>) {
        if self.title != title {
            self.title = title;
            cx.notify();
        }
    }

    pub fn set_kind(&mut self, kind: Option<SideThreadKind>, cx: &mut Context<Self>) {
        if self.kind != kind {
            self.kind = kind;
            cx.notify();
        }
    }

    pub fn set_chat_width(
        &mut self,
        width: crate::settings_appearance::ChatWidth,
        cx: &mut Context<Self>,
    ) {
        if self.chat_width == width {
            return;
        }
        self.chat_width = width;
        let count = self.list.item_count();
        if count > 0 {
            self.list.remeasure_items(0..count);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn read_only_for_test(&self) -> bool {
        !self.accepts_messages()
    }

    #[cfg(test)]
    pub fn set_composer_for_test(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer
            .update(cx, |composer, cx| composer.set_value(text, window, cx));
    }

    #[cfg(test)]
    pub fn submit_for_test(&mut self, cx: &mut Context<Self>) {
        self.submit(cx);
    }

    fn accepts_messages(&self) -> bool {
        self.kind.is_none_or(SideThreadKind::accepts_messages)
    }

    #[cfg(test)]
    pub fn entries_for_test(&self) -> &[Entry] {
        &self.entries
    }

    pub fn set_transcript(
        &mut self,
        transcript: Result<Vec<Entry>, String>,
        cx: &mut Context<Self>,
    ) {
        match transcript {
            Ok(entries) => {
                let old = self.entries.len();
                self.entries = entries;
                self.list.splice(0..old, self.entries.len());
                self.error = None;
            }
            Err(message) => {
                self.entries.clear();
                self.list.reset(0);
                self.error = Some(message);
            }
        }
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if self.sending != Some(token) {
            return;
        }
        match event {
            CallEvent::Progress(_) => return,
            CallEvent::Done(_) => {
                self.sending = None;
                self.clear_composer = true;
                self.error = None;
            }
            CallEvent::Failed(message) => {
                self.sending = None;
                self.error = Some(message);
            }
        }
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.sending.is_some() || !self.accepts_messages() {
            return;
        }
        let text = self.composer.read(cx).value().to_string();
        let message = match send::Message::build(&text, &[]) {
            Ok(message) => message,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let payload = send::dispatch_payload(
            &command_id(),
            &self.thread_id,
            &command_id(),
            &message,
            None,
            send::Delivery::of(self.running),
        );
        let token = next_token();
        let action = Action::Call {
            token,
            call: Call::DispatchCommand,
            payload,
        };
        if self.actions.try_send(action).is_err() {
            self.error = Some("The connection is not ready.".to_owned());
            cx.notify();
            return;
        }
        self.sending = Some(token);
        self.error = None;
        cx.notify();
    }

    fn item(&self, ix: usize, cx: &App) -> AnyElement {
        let Some(entry) = self.entries.get(ix) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let text: SharedString = entry.text.to_string().into();
        let body = match entry.kind {
            Kind::User => h_flex().justify_end().child(
                div()
                    .max_w(px(560.))
                    .px_3()
                    .py_2()
                    .rounded(px(16.))
                    .bg(theme.secondary)
                    .text_sm()
                    .child(text),
            ),
            Kind::Assistant => h_flex().child(div().min_w_0().text_sm().child(text)),
            Kind::Work | Kind::HtmlRender(_) => h_flex().child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(text),
            ),
        };
        let lane = div().w_full().child(body);
        let lane = match self.chat_width.lane_max() {
            Some(max) => lane.max_w(px(max)),
            None => lane,
        };
        div().w_full().px_6().py_2().child(lane).into_any_element()
    }

    fn composer(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.accepts_messages() {
            return v_flex()
                .w_full()
                .px_4()
                .pb_4()
                .child(
                    h_flex()
                        .w_full()
                        .px_4()
                        .py_3()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background)
                        .debug_selector(|| "thread-pane-provider-subagent".to_owned())
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("Runs on its own"),
                        ),
                )
                .into_any_element();
        }
        let send_enabled =
            !self.composer.read(cx).value().trim().is_empty() && self.sending.is_none();
        let column = v_flex()
            .w_full()
            .when_some(self.chat_width.lane_max(), |this, max| this.max_w(px(max)))
            .gap_2()
            .when_some(self.error.clone(), |column, error| {
                column.child(div().text_xs().text_color(cx.theme().danger).child(error))
            })
            .child(
                h_flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .px_3()
                            .py_2()
                            .child(Textarea::new(&self.composer).appearance(false)),
                    )
                    .child(
                        div()
                            .id("thread-pane-send")
                            .debug_selector(|| "thread-pane-send".to_owned())
                            .px_3()
                            .py_2()
                            .rounded(px(10.))
                            .bg(if send_enabled {
                                cx.theme().primary
                            } else {
                                cx.theme().muted
                            })
                            .text_color(cx.theme().primary_foreground)
                            .text_sm()
                            .cursor_pointer()
                            .child(if self.sending.is_some() {
                                "Sending"
                            } else {
                                "Send"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            );
        v_flex()
            .w_full()
            .px_4()
            .pb_4()
            .items_center()
            .child(column)
            .into_any_element()
    }
}

impl Render for ThreadPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.clear_composer {
            self.clear_composer = false;
            self.composer
                .update(cx, |composer, cx| composer.set_value("", window, cx));
        }
        let theme = cx.theme();
        let title = self.title.clone();
        let body = if let Some(error) = &self.error {
            div()
                .flex_1()
                .min_h_0()
                .p_6()
                .text_sm()
                .text_color(theme.danger)
                .child(format!("Could not load this thread: {error}"))
                .into_any_element()
        } else if self.entries.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .p_6()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No messages yet")
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .child(
                    list(
                        self.list.clone(),
                        cx.processor(|this, ix, _, cx| this.item(ix, cx)),
                    )
                    .size_full(),
                )
                .into_any_element()
        };
        let header = h_flex()
            .h(px(44.))
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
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
                div()
                    .id("thread-pane-open-main")
                    .debug_selector(|| "thread-pane-open-main".to_owned())
                    .cursor_pointer()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .hover(|style| style.text_color(theme.foreground))
                    .child("Open in main view")
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.emit(ThreadPaneEvent::OpenInMain(this.thread_id.clone()));
                    })),
            );
        v_flex()
            .id("thread-pane")
            .debug_selector(|| "thread-pane".to_owned())
            .size_full()
            .bg(theme.background)
            .child(header)
            .child(body)
            .child(self.composer(cx))
    }
}
