//! The Tools tab's MCP OAuth sign-in dialog (`McpSignInDialog.tsx`).
//!
//! The parent supplies the selected environment's `ActionSender`; the flow never chooses an
//! environment itself. Starting, retrying, completing and signing out use the exact gateway
//! contract, while clipboard and browser effects are injectable so tests never open a browser.

use super::devices_panel::widgets::{Variant, button, dialog_of, field, labeled, problem, spinner};
use super::*;
use crate::connection::McpGatewayRpc;
use crate::localization::settings_text as tr;
use crate::rpc::{McpGatewaySignInStartResult, ProviderMcpSignInCompleteResult};
use crate::status::CallEvent;
use gpui::{AnyElement, ClipboardItem, Entity, EventEmitter, Subscription};
use gpui_component::input::{InputEvent, InputState};
use url::Url;

const DIALOG_WIDTH: f32 = 512.;
const CALLBACK_MAX_CHARS: usize = 16_384;
const INVALID_AUTHORIZATION_URL: &str = "The server returned an invalid sign-in link.";
const INVALID_SIGN_IN_RESPONSE: &str = "The server returned an invalid sign-in response.";

/// A validated web authorization URL. Its contents are not included in diagnostics.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct McpAuthorizationUrl(String);

impl McpAuthorizationUrl {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        let value = value.trim();
        if value.is_empty() || value.encode_utf16().count() > CALLBACK_MAX_CHARS {
            return Err(INVALID_AUTHORIZATION_URL.to_owned());
        }
        let parsed = Url::parse(value).map_err(|_| INVALID_AUTHORIZATION_URL.to_owned())?;
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(INVALID_AUTHORIZATION_URL.to_owned());
        }
        Ok(Self(parsed.into()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for McpAuthorizationUrl {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("McpAuthorizationUrl(<redacted>)")
    }
}

/// The address the browser landed on after approval. It can contain an OAuth code, so it is
/// trimmed, bounded, redacted in diagnostics, and never stored in the flow or its events.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct McpOAuthCallback(String);

impl McpOAuthCallback {
    pub(crate) fn parse(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        let value = value.trim();
        if value.is_empty() {
            return Err("Paste the address your browser opened.".to_owned());
        }
        if value.encode_utf16().count() > CALLBACK_MAX_CHARS {
            return Err("That address is too long.".to_owned());
        }
        Ok(Self(value.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for McpOAuthCallback {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("McpOAuthCallback(<redacted>)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum McpSignInPhase {
    Starting,
    Ready {
        authorization_url: McpAuthorizationUrl,
    },
    Finishing {
        authorization_url: McpAuthorizationUrl,
    },
    Failed {
        authorization_url: Option<McpAuthorizationUrl>,
        message: String,
    },
    SignedIn,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingKind {
    Start,
    Complete,
}

#[derive(Clone, Debug)]
struct Pending {
    token: u64,
    generation: u64,
    kind: PendingKind,
}

/// The RPC lifecycle without GPUI. It ignores responses from a replaced or cancelled attempt.
#[derive(Clone, Debug)]
pub(crate) struct McpSignInFlow {
    server: String,
    phase: McpSignInPhase,
    pending: Option<Pending>,
    generation: u64,
}

impl McpSignInFlow {
    pub(crate) fn new(server: impl Into<String>) -> Self {
        Self {
            server: server.into(),
            phase: McpSignInPhase::Starting,
            pending: None,
            generation: 0,
        }
    }

    pub(crate) fn server(&self) -> &str {
        &self.server
    }

    pub(crate) fn phase(&self) -> &McpSignInPhase {
        &self.phase
    }

    pub(crate) fn authorization_url(&self) -> Option<&McpAuthorizationUrl> {
        match &self.phase {
            McpSignInPhase::Ready {
                authorization_url: url,
            }
            | McpSignInPhase::Finishing {
                authorization_url: url,
            } => Some(url),
            McpSignInPhase::Failed {
                authorization_url: Some(url),
                ..
            } => Some(url),
            _ => None,
        }
    }

    #[cfg(test)]
    fn error_message(&self) -> Option<&str> {
        match &self.phase {
            McpSignInPhase::Failed { message, .. } => Some(message),
            _ => None,
        }
    }

    pub(crate) fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            McpSignInPhase::Starting | McpSignInPhase::Finishing { .. }
        )
    }

    pub(crate) fn begin(&mut self, rpc: &McpGatewayRpc) -> Result<(), String> {
        if self.pending.is_some() || matches!(self.phase, McpSignInPhase::SignedIn) {
            return Ok(());
        }
        self.generation = self.generation.wrapping_add(1);
        self.phase = McpSignInPhase::Starting;
        self.pending = None;
        match rpc.start(&self.server) {
            Ok(token) => {
                self.pending = Some(Pending {
                    token,
                    generation: self.generation,
                    kind: PendingKind::Start,
                });
                Ok(())
            }
            Err(message) => {
                self.phase = McpSignInPhase::Failed {
                    authorization_url: None,
                    message: message.clone(),
                };
                Err(message)
            }
        }
    }

    pub(crate) fn complete(
        &mut self,
        rpc: &McpGatewayRpc,
        callback: &McpOAuthCallback,
    ) -> Result<(), String> {
        if self.pending.is_some() {
            return Ok(());
        }
        let Some(authorization_url) = self.authorization_url().cloned() else {
            return Err("Start the sign-in again.".to_owned());
        };
        self.generation = self.generation.wrapping_add(1);
        self.phase = McpSignInPhase::Finishing {
            authorization_url: authorization_url.clone(),
        };
        match rpc.complete(&self.server, callback.as_str()) {
            Ok(token) => {
                self.pending = Some(Pending {
                    token,
                    generation: self.generation,
                    kind: PendingKind::Complete,
                });
                Ok(())
            }
            Err(message) => {
                self.phase = McpSignInPhase::Failed {
                    authorization_url: Some(authorization_url),
                    message: message.clone(),
                };
                Err(message)
            }
        }
    }

    pub(crate) fn reject(&mut self, message: String) {
        let authorization_url = self.authorization_url().cloned();
        self.pending = None;
        self.phase = McpSignInPhase::Failed {
            authorization_url,
            message,
        };
    }

    pub(crate) fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = None;
        self.phase = McpSignInPhase::Cancelled;
    }

    /// Returns whether this response belonged to the current attempt. Stale and foreign tokens
    /// are left for their owner.
    pub(crate) fn on_call(&mut self, token: u64, event: CallEvent) -> bool {
        let Some(pending) = self.pending.as_ref() else {
            return false;
        };
        if pending.token != token {
            return false;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return true;
        }
        let Some(pending) = self.pending.take() else {
            return false;
        };
        if pending.generation != self.generation {
            return true;
        }
        match pending.kind {
            PendingKind::Start => self.finish_start(event),
            PendingKind::Complete => self.finish_complete(event),
        }
        true
    }

    fn finish_start(&mut self, event: CallEvent) {
        let result = match event {
            CallEvent::Done(value) => serde_json::from_value::<McpGatewaySignInStartResult>(value)
                .map_err(|_| INVALID_SIGN_IN_RESPONSE.to_owned())
                .and_then(|result| McpAuthorizationUrl::parse(result.authorization_url)),
            CallEvent::Failed(message) => Err(message),
            CallEvent::Progress(_) => return,
        };
        self.phase = match result {
            Ok(authorization_url) => McpSignInPhase::Ready { authorization_url },
            Err(message) => McpSignInPhase::Failed {
                authorization_url: None,
                message: nonempty(message),
            },
        };
    }

    fn finish_complete(&mut self, event: CallEvent) {
        let authorization_url = self.authorization_url().cloned();
        let result = match event {
            CallEvent::Done(value) => {
                serde_json::from_value::<ProviderMcpSignInCompleteResult>(value)
                    .map_err(|_| INVALID_SIGN_IN_RESPONSE.to_owned())
                    .and_then(|result| {
                        if result.signed_in_at.trim().is_empty() {
                            Err(INVALID_SIGN_IN_RESPONSE.to_owned())
                        } else {
                            Ok(())
                        }
                    })
            }
            CallEvent::Failed(message) => Err(message),
            CallEvent::Progress(_) => return,
        };
        self.phase = match result {
            Ok(()) => McpSignInPhase::SignedIn,
            Err(message) => McpSignInPhase::Failed {
                authorization_url,
                message: nonempty(message),
            },
        };
    }
}

fn nonempty(message: String) -> String {
    if message.trim().is_empty() {
        "The sign-in failed.".to_owned()
    } else {
        message
    }
}

/// What the dialog asks its host to do. The default writes the clipboard and opens the browser;
/// tests provide a recording implementation instead.
pub(crate) trait McpSignInEffects: 'static {
    fn copy(&mut self, value: &str, cx: &mut App);
    fn open(&mut self, url: &McpAuthorizationUrl, cx: &mut App);
}

pub(crate) struct GpuiMcpSignInEffects;

impl McpSignInEffects for GpuiMcpSignInEffects {
    fn copy(&mut self, value: &str, cx: &mut App) {
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(value.to_owned()),
        );
    }

    fn open(&mut self, url: &McpAuthorizationUrl, cx: &mut App) {
        cx.open_url(url.as_str());
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum McpSignInDialogEvent {
    SignedIn { server: String },
    Cancelled,
}

pub(crate) struct McpSignInDialog<Effects = GpuiMcpSignInEffects> {
    flow: McpSignInFlow,
    rpc: McpGatewayRpc,
    effects: Effects,
    callback: Entity<InputState>,
    copied: bool,
    _subscriptions: Vec<Subscription>,
}

impl McpSignInDialog<GpuiMcpSignInEffects> {
    pub(crate) fn new(
        server: impl Into<String>,
        rpc: impl Into<McpGatewayRpc>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_effects(server, rpc, GpuiMcpSignInEffects, window, cx)
    }
}

impl<Effects: McpSignInEffects> McpSignInDialog<Effects> {
    pub(crate) fn with_effects(
        server: impl Into<String>,
        rpc: impl Into<McpGatewayRpc>,
        effects: Effects,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let callback = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://localhost/callback?code=...")
                .masked(false)
        });
        let subscription = cx.subscribe_in(
            &callback,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    this.copied = false;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let _ = this.finish(cx);
                }
                _ => {}
            },
        );
        let mut dialog = Self {
            flow: McpSignInFlow::new(server),
            rpc: rpc.into(),
            effects,
            callback,
            copied: false,
            _subscriptions: vec![subscription],
        };
        let _ = dialog.begin(cx);
        dialog
    }

    #[cfg(test)]
    fn phase(&self) -> &McpSignInPhase {
        self.flow.phase()
    }

    pub(crate) fn authorization_url(&self) -> Option<&McpAuthorizationUrl> {
        self.flow.authorization_url()
    }

    #[cfg(test)]
    fn error_message(&self) -> Option<&str> {
        self.flow.error_message()
    }

    pub(crate) fn begin(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.copied = false;
        let result = self.flow.begin(&self.rpc);
        cx.notify();
        result
    }

    pub(crate) fn retry(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.begin(cx)
    }

    /// Reads the callback once, sends it, and leaves it out of the flow, events and diagnostics.
    pub(crate) fn finish(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.flow.is_busy() {
            return Ok(());
        }
        let value = self.callback.read(cx).value().to_string();
        if value.trim().is_empty() {
            return Ok(());
        }
        let callback = match McpOAuthCallback::parse(value) {
            Ok(callback) => callback,
            Err(message) => {
                self.flow.reject(message.clone());
                cx.notify();
                return Err(message);
            }
        };
        let result = self.flow.complete(&self.rpc, &callback);
        cx.notify();
        result
    }

    pub(crate) fn copy_authorization_url(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.authorization_url().cloned() else {
            return;
        };
        self.effects.copy(url.as_str(), cx);
        self.copied = true;
        cx.notify();
    }

    pub(crate) fn open_authorization_url(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.authorization_url().cloned() else {
            return;
        };
        self.effects.open(&url, cx);
    }

    pub(crate) fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) -> bool {
        let was_signed_in = matches!(self.flow.phase(), McpSignInPhase::SignedIn);
        let handled = self.flow.on_call(token, event);
        if !handled {
            return false;
        }
        if !was_signed_in && matches!(self.flow.phase(), McpSignInPhase::SignedIn) {
            cx.emit(McpSignInDialogEvent::SignedIn {
                server: self.flow.server().to_owned(),
            });
        }
        cx.notify();
        true
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if matches!(self.flow.phase(), McpSignInPhase::Cancelled) {
            return;
        }
        if let Some(pending) = &self.flow.pending {
            self.rpc.cancel(pending.token);
        }
        self.flow.cancel();
        cx.emit(McpSignInDialogEvent::Cancelled);
        cx.notify();
    }

    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.cancel(cx);
    }

    pub(crate) fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let phase = self.flow.phase().clone();
        let server = self.flow.server().to_owned();
        let busy = self.flow.is_busy();
        let has_url = self.flow.authorization_url().is_some();
        let title = format!("Sign in to {server}");
        let description = "Approve access in your browser. It then opens a page that may not load: copy that page's address and paste it here.";
        let callback = self.callback.read(cx).value().to_string();
        let mut body = Vec::new();
        match &phase {
            McpSignInPhase::Starting => {
                body.push(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(spinner(14., Tokens::of(cx).muted_foreground))
                        .child(
                            div()
                                .text_sm()
                                .text_color(Tokens::of(cx).muted_foreground)
                                .child(tr("Starting the sign-in…")),
                        )
                        .into_any_element(),
                );
            }
            McpSignInPhase::Ready { .. }
            | McpSignInPhase::Finishing { .. }
            | McpSignInPhase::Failed {
                authorization_url: Some(_),
                ..
            } => {
                let view = cx.entity();
                let open = view.clone();
                let copy = view.clone();
                let copied = self.copied;
                body.push(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("mcp-sign-in-open", Variant::Outline, !busy, cx)
                                .debug_selector(|| "mcp-sign-in-open".to_owned())
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(Icon::new(Icons::ExternalLink).size(px(14.)))
                                        .child(tr("Open sign-in page")),
                                )
                                .on_click(move |_, _, cx| {
                                    open.update(cx, |this, cx| this.open_authorization_url(cx));
                                }),
                        )
                        .child(
                            button("mcp-sign-in-copy", Variant::Ghost, !busy, cx)
                                .debug_selector(|| "mcp-sign-in-copy".to_owned())
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Icon::new(if copied {
                                                Icons::Check
                                            } else {
                                                Icons::Copy
                                            })
                                            .size(px(14.)),
                                        )
                                        .child(if copied {
                                            tr("Copied")
                                        } else {
                                            tr("Copy link")
                                        }),
                                )
                                .on_click(move |_, _, cx| {
                                    copy.update(cx, |this, cx| this.copy_authorization_url(cx));
                                }),
                        )
                        .into_any_element(),
                );
                body.push(
                    labeled(
                        tr("Address of the page your browser opened"),
                        field(&self.callback, busy, window, cx),
                    )
                    .into_any_element(),
                );
                if busy {
                    body.push(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(spinner(14., Tokens::of(cx).muted_foreground))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(Tokens::of(cx).muted_foreground)
                                    .child(tr("Finishing the sign-in…")),
                            )
                            .into_any_element(),
                    );
                }
            }
            McpSignInPhase::Failed {
                authorization_url: None,
                ..
            } => {}
            McpSignInPhase::SignedIn => {
                body.push(
                    div()
                        .text_sm()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(format!("Signed in to {server}."))
                        .into_any_element(),
                );
            }
            McpSignInPhase::Cancelled => {}
        }
        if let McpSignInPhase::Failed { message, .. } = &phase {
            body.push(problem(message.clone(), cx).into_any_element());
        }

        let view = cx.entity();
        let mut footer = Vec::new();
        if matches!(phase, McpSignInPhase::SignedIn) {
            let done = view.clone();
            footer.push(
                button("mcp-sign-in-done", Variant::Primary, true, cx)
                    .debug_selector(|| "mcp-sign-in-done".to_owned())
                    .child(tr("Done"))
                    .on_click(move |_, _, cx| done.update(cx, |this, cx| this.dismiss(cx)))
                    .into_any_element(),
            );
        } else {
            let cancel = view.clone();
            footer.push(
                button("mcp-sign-in-cancel", Variant::Outline, true, cx)
                    .debug_selector(|| "mcp-sign-in-cancel".to_owned())
                    .child(tr("Cancel"))
                    .on_click(move |_, _, cx| cancel.update(cx, |this, cx| this.cancel(cx)))
                    .into_any_element(),
            );
            if matches!(
                phase,
                McpSignInPhase::Failed {
                    authorization_url: None,
                    ..
                }
            ) {
                let retry = view.clone();
                footer.push(
                    button("mcp-sign-in-retry", Variant::Primary, true, cx)
                        .debug_selector(|| "mcp-sign-in-retry".to_owned())
                        .child(tr("Try again"))
                        .on_click(move |_, _, cx| {
                            retry.update(cx, |this, cx| {
                                let _ = this.retry(cx);
                            });
                        })
                        .into_any_element(),
                );
            } else if has_url {
                let finish = view.clone();
                footer.push(
                    button(
                        "mcp-sign-in-finish",
                        Variant::Primary,
                        !busy && !callback.trim().is_empty(),
                        cx,
                    )
                    .debug_selector(|| "mcp-sign-in-finish".to_owned())
                    .child(tr("Finish sign-in"))
                    .on_click(move |_, _, cx| {
                        finish.update(cx, |this, cx| {
                            let _ = this.finish(cx);
                        });
                    })
                    .into_any_element(),
                );
            }
        }
        let dismiss = view;
        dialog_of(
            "mcp-sign-in",
            DIALOG_WIDTH,
            title,
            description,
            body,
            footer,
            move |_, cx| dismiss.update(cx, |this, cx| this.dismiss(cx)),
            cx,
        )
    }
}

impl<Effects: McpSignInEffects> EventEmitter<McpSignInDialogEvent> for McpSignInDialog<Effects> {}

impl<Effects: McpSignInEffects> Render for McpSignInDialog<Effects> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.overlay(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::{Action, ActionSender};
    use gpui::Modifiers;
    use std::cell::RefCell;
    use std::rc::Rc;

    const AUTHORIZATION_URL: &str =
        "https://identity.example/authorize?client_id=t3&state=test-state";
    const CALLBACK_URL: &str = "https://localhost/callback?code=test-code";

    fn rpc_channel() -> (McpGatewayRpc, async_channel::Receiver<Action>) {
        let (actions, calls): (ActionSender, _) = async_channel::unbounded();
        (McpGatewayRpc::new(actions), calls)
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call, serde_json::Value) {
        match calls.try_recv().expect("RPC action") {
            Action::Call {
                token,
                call,
                payload,
            } => (token, call, payload),
            _ => panic!("expected a call action"),
        }
    }

    fn next_completion(calls: &async_channel::Receiver<Action>) -> u64 {
        let Action::CompleteMcpSignIn { token, input } = calls.try_recv().expect("completion")
        else {
            panic!("expected sign-in completion");
        };
        assert_eq!(input.server, "linear");
        assert_eq!(input.callback_url, CALLBACK_URL);
        token
    }

    #[test]
    fn flow_runs_start_ready_complete_and_signed_in() {
        let (rpc, calls) = rpc_channel();
        let mut flow = McpSignInFlow::new("linear");

        flow.begin(&rpc).expect("start");
        let (start_token, call, payload) = next_call(&calls);
        assert_eq!(call, Call::McpGatewaySignInStart);
        assert_eq!(payload, serde_json::json!({"server": "linear"}));
        assert!(flow.on_call(
            start_token,
            CallEvent::Done(serde_json::json!({"authorizationUrl": AUTHORIZATION_URL})),
        ));
        assert_eq!(
            flow.phase(),
            &McpSignInPhase::Ready {
                authorization_url: McpAuthorizationUrl::parse(AUTHORIZATION_URL)
                    .expect("valid URL"),
            }
        );

        let callback = McpOAuthCallback::parse(CALLBACK_URL).expect("callback");
        flow.complete(&rpc, &callback).expect("complete");
        let complete_token = next_completion(&calls);
        assert!(!format!("{flow:?}").contains("test-code"));

        assert!(flow.on_call(
            complete_token,
            CallEvent::Done(serde_json::json!({"signedInAt": "2026-12-12T12:00:00Z"})),
        ));
        assert_eq!(flow.phase(), &McpSignInPhase::SignedIn);
        assert!(flow.authorization_url().is_none());
    }

    #[test]
    fn cancel_and_retry_ignore_the_replaced_attempt() {
        let (rpc, calls) = rpc_channel();
        let mut flow = McpSignInFlow::new("linear");
        flow.begin(&rpc).expect("first start");
        let (stale, _, _) = next_call(&calls);
        flow.cancel();

        flow.begin(&rpc).expect("retry");
        let (current, call, _) = next_call(&calls);
        assert_eq!(call, Call::McpGatewaySignInStart);
        assert_ne!(stale, current);
        assert!(!flow.on_call(
            stale,
            CallEvent::Done(serde_json::json!({"authorizationUrl": AUTHORIZATION_URL})),
        ));
        assert!(matches!(flow.phase(), McpSignInPhase::Starting));

        assert!(flow.on_call(current, CallEvent::Failed("Not authorized".to_owned())));
        assert_eq!(flow.error_message(), Some("Not authorized"));
        assert!(flow.authorization_url().is_none());
    }

    #[test]
    fn complete_failure_keeps_the_url_for_another_finish() {
        let (rpc, calls) = rpc_channel();
        let mut flow = McpSignInFlow::new("linear");
        flow.begin(&rpc).expect("start");
        let (start_token, _, _) = next_call(&calls);
        flow.on_call(
            start_token,
            CallEvent::Done(serde_json::json!({"authorizationUrl": AUTHORIZATION_URL})),
        );

        let callback = McpOAuthCallback::parse(CALLBACK_URL).expect("callback");
        flow.complete(&rpc, &callback).expect("complete");
        let complete_token = next_completion(&calls);
        flow.on_call(
            complete_token,
            CallEvent::Failed("That callback was rejected.".to_owned()),
        );

        assert_eq!(
            flow.authorization_url().map(McpAuthorizationUrl::as_str),
            Some(AUTHORIZATION_URL)
        );
        assert_eq!(flow.error_message(), Some("That callback was rejected."));
    }

    #[test]
    fn oauth_values_are_bounded_validated_and_redacted() {
        assert!(McpAuthorizationUrl::parse("javascript:alert(1)").is_err());
        assert!(McpAuthorizationUrl::parse("http://localhost/authorize").is_ok());
        assert!(McpAuthorizationUrl::parse("https://user@localhost/authorize").is_err());
        assert!(McpAuthorizationUrl::parse(AUTHORIZATION_URL).is_ok());
        assert_eq!(
            format!(
                "{:?}",
                McpAuthorizationUrl::parse(AUTHORIZATION_URL).expect("valid URL")
            ),
            "McpAuthorizationUrl(<redacted>)"
        );

        assert!(McpOAuthCallback::parse("   ").is_err());
        assert!(McpOAuthCallback::parse("x".repeat(CALLBACK_MAX_CHARS + 1)).is_err());
        let callback = McpOAuthCallback::parse(CALLBACK_URL).expect("callback");
        assert_eq!(format!("{callback:?}"), "McpOAuthCallback(<redacted>)");
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Seen {
        Copy(String),
        Open(String),
    }

    #[derive(Clone)]
    struct TestEffects {
        seen: Rc<RefCell<Vec<Seen>>>,
    }

    impl McpSignInEffects for TestEffects {
        fn copy(&mut self, value: &str, _: &mut App) {
            self.seen.borrow_mut().push(Seen::Copy(value.to_owned()));
        }

        fn open(&mut self, url: &McpAuthorizationUrl, _: &mut App) {
            self.seen
                .borrow_mut()
                .push(Seen::Open(url.as_str().to_owned()));
        }
    }

    struct Host {
        dialog: Entity<McpSignInDialog<TestEffects>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(900.)).h(px(700.)).child(self.dialog.clone())
        }
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn set_text(cx: &mut gpui::VisualTestContext, input: &Entity<InputState>, value: &str) {
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.set_value(value.to_owned(), window, cx);
            });
        });
        draw(cx);
    }

    fn open(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<McpSignInDialog<TestEffects>>,
        async_channel::Receiver<Action>,
        Rc<RefCell<Vec<Seen>>>,
        Rc<RefCell<Vec<McpSignInDialogEvent>>>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls): (ActionSender, _) = async_channel::unbounded();
        let rpc = McpGatewayRpc::new(actions);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let effects = TestEffects { seen: seen.clone() };
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let dialog =
                cx.new(|cx| McpSignInDialog::with_effects("linear", rpc, effects, window, cx));
            Host { dialog }
        });
        let dialog = cx.update(|_, cx| host.read(cx).dialog.clone());
        let events = Rc::new(RefCell::new(Vec::new()));
        let captured = events.clone();
        cx.update(|_, cx| {
            cx.subscribe(&dialog, move |_, event: &McpSignInDialogEvent, _| {
                captured.borrow_mut().push(event.clone());
            })
            .detach();
        });
        draw(&mut cx);
        (dialog, calls, seen, events, cx)
    }

    fn ready(
        dialog: &Entity<McpSignInDialog<TestEffects>>,
        token: u64,
        cx: &mut gpui::VisualTestContext,
    ) {
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_call(
                    token,
                    CallEvent::Done(serde_json::json!({"authorizationUrl": AUTHORIZATION_URL})),
                    cx,
                );
            });
        });
        draw(cx);
    }

    #[gpui::test]
    fn dialog_opens_copies_and_completes_with_test_effects(cx: &mut gpui::TestAppContext) {
        let (dialog, calls, seen, events, ref mut cx) = open(cx);
        let (start_token, call, _) = next_call(&calls);
        assert_eq!(call, Call::McpGatewaySignInStart);
        ready(&dialog, start_token, cx);

        click(cx, "mcp-sign-in-open");
        assert_eq!(
            seen.borrow().as_slice(),
            &[Seen::Open(AUTHORIZATION_URL.to_owned())]
        );
        click(cx, "mcp-sign-in-copy");
        assert_eq!(
            seen.borrow().as_slice(),
            &[
                Seen::Open(AUTHORIZATION_URL.to_owned()),
                Seen::Copy(AUTHORIZATION_URL.to_owned()),
            ]
        );

        let callback = cx.update(|_, cx| dialog.read(cx).callback.clone());
        set_text(cx, &callback, CALLBACK_URL);
        click(cx, "mcp-sign-in-finish");
        let complete_token = next_completion(&calls);

        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_call(
                    complete_token,
                    CallEvent::Done(serde_json::json!({"signedInAt": "2026-12-12T12:00:00Z"})),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("mcp-sign-in-done").is_some());
        assert!(matches!(
            events.borrow().as_slice(),
            [McpSignInDialogEvent::SignedIn { server }] if server == "linear"
        ));
    }

    #[gpui::test]
    fn start_failure_shows_retry_and_cancel_ignores_a_late_response(cx: &mut gpui::TestAppContext) {
        let (dialog, calls, _, events, ref mut cx) = open(cx);
        let (start_token, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_call(start_token, CallEvent::Failed("No access".to_owned()), cx);
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| dialog.read(cx).error_message().map(str::to_owned)),
            Some("No access".to_owned())
        );
        assert!(cx.debug_bounds("mcp-sign-in-retry").is_some());

        click(cx, "mcp-sign-in-retry");
        let (_, call, _) = next_call(&calls);
        assert_eq!(call, Call::McpGatewaySignInStart);

        click(cx, "mcp-sign-in-cancel");
        assert!(matches!(
            events.borrow().as_slice(),
            [McpSignInDialogEvent::Cancelled]
        ));
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_call(
                    start_token,
                    CallEvent::Done(serde_json::json!({"authorizationUrl": AUTHORIZATION_URL})),
                    cx,
                );
            });
        });
        assert!(matches!(
            cx.update(|_, cx| dialog.read(cx).phase().clone()),
            McpSignInPhase::Cancelled
        ));
    }

    #[gpui::test]
    fn complete_failure_keeps_the_callback_and_finish_action(cx: &mut gpui::TestAppContext) {
        let (dialog, calls, _, _, ref mut cx) = open(cx);
        let (start_token, _, _) = next_call(&calls);
        ready(&dialog, start_token, cx);
        let callback = cx.update(|_, cx| dialog.read(cx).callback.clone());
        set_text(cx, &callback, CALLBACK_URL);
        click(cx, "mcp-sign-in-finish");
        let complete_token = next_completion(&calls);

        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_call(
                    complete_token,
                    CallEvent::Failed("The callback expired.".to_owned()),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("mcp-sign-in-finish").is_some());
        assert_eq!(
            cx.update(|_, cx| {
                dialog
                    .read(cx)
                    .authorization_url()
                    .map(|url| url.as_str().to_owned())
            }),
            Some(AUTHORIZATION_URL.to_owned())
        );
        assert_eq!(
            cx.update(|_, cx| dialog.read(cx).error_message().map(str::to_owned)),
            Some("The callback expired.".to_owned())
        );
    }
}
