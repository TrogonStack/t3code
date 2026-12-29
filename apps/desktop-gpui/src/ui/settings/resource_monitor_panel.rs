//! The Resource monitor, Host & collection, Resource timeline, Live process tree and
//! Instrumented application I/O sections of `ResourceTelemetryDiagnostics.tsx`.
//!
//! This panel is intentionally independent of Trace Diagnostics and the process-history and
//! OpenTelemetry surfaces. It owns only its subscription, history queries and process signals.

use super::components::{group, note_row, section_with_action};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{Variant, icon_button, warning, xs_button};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_diagnostics::{ProcessSignal, SignalProcessResult};
use crate::settings_labs::{Scope, resolve};
use crate::settings_resource_monitor as model;
use crate::settings_resource_monitor::{
    HISTORY_WINDOWS, ResourceTelemetryAggregate, ResourceTelemetryHistory,
    ResourceTelemetryProcess, ResourceTelemetryProcessIdentity, ResourceTelemetrySnapshot,
    ResourceTelemetrySourceHealth, history_window,
};
use crate::status::CallEvent;
use crate::ui::add_to_machine::Notice;
use gpui::{ElementId, Entity, EventEmitter, Subscription};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
struct Request {
    token: u64,
    environment: String,
}

#[derive(Clone, Debug)]
struct SignalRequest {
    environment: String,
    process_key: String,
    signal: ProcessSignal,
}

#[derive(Clone, Debug)]
struct PendingSignal {
    environment: String,
    identity: ResourceTelemetryProcessIdentity,
    name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    NoEnvironment,
    Disconnected,
    Checking,
    Denied,
    Allowed,
}

pub(super) struct ResourceMonitorPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    active: bool,
    environment: Option<String>,
    snapshot_loaded_environment: Option<String>,
    history_loaded_environment: Option<String>,
    snapshot_request: Option<Request>,
    history_request: Option<Request>,
    retry_request: Option<Request>,
    signal_requests: HashMap<u64, SignalRequest>,
    snapshot: Option<ResourceTelemetrySnapshot>,
    snapshot_environment: Option<String>,
    history: Option<ResourceTelemetryHistory>,
    history_environment: Option<String>,
    selected_window: usize,
    snapshot_error: Option<String>,
    history_error: Option<String>,
    retry_error: Option<String>,
    signal_error: Option<String>,
    refreshing_snapshot: bool,
    collapsed: HashSet<String>,
    confirm_signal: Option<PendingSignal>,
    _subscription: Subscription,
}

impl EventEmitter<Notice> for ResourceMonitorPanel {}

impl ResourceMonitorPanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&scope, |this, _, cx| this.sync(cx));
        Self {
            actions,
            scope,
            active: false,
            environment: None,
            snapshot_loaded_environment: None,
            history_loaded_environment: None,
            snapshot_request: None,
            history_request: None,
            retry_request: None,
            signal_requests: HashMap::new(),
            snapshot: None,
            snapshot_environment: None,
            history: None,
            history_environment: None,
            selected_window: 1,
            snapshot_error: None,
            history_error: None,
            retry_error: None,
            signal_error: None,
            refreshing_snapshot: false,
            collapsed: HashSet::new(),
            confirm_signal: None,
            _subscription: subscription,
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.snapshot_loaded_environment = None;
            self.history_loaded_environment = None;
        } else {
            self.cancel_requests();
            self.snapshot_loaded_environment = None;
            self.history_loaded_environment = None;
            self.refreshing_snapshot = false;
            self.confirm_signal = None;
        }
        self.sync(cx);
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if let Some(request) = self.snapshot_request.as_ref()
            && request.token == token
        {
            let request = request.clone();
            if !self.request_is_current(&request, cx) {
                return;
            }
            match event {
                CallEvent::Progress(value) => match ResourceTelemetrySnapshot::decode(&value) {
                    Ok(snapshot) => {
                        self.snapshot = Some(snapshot);
                        self.snapshot_environment = Some(request.environment);
                        self.snapshot_error = None;
                        self.refreshing_snapshot = false;
                    }
                    Err(()) => {
                        self.snapshot_error =
                            Some("The resource telemetry response could not be read.".to_owned());
                        self.refreshing_snapshot = false;
                    }
                },
                CallEvent::Done(_) => {
                    self.snapshot_request = None;
                    self.refreshing_snapshot = false;
                    self.snapshot_error = Some("The resource telemetry stream closed.".to_owned());
                }
                CallEvent::Failed(message) => {
                    self.snapshot_request = None;
                    self.refreshing_snapshot = false;
                    self.snapshot_error = Some(nonempty(message));
                }
            }
            cx.notify();
            return;
        }
        if let Some(request) = self.history_request.as_ref()
            && request.token == token
        {
            let request = request.clone();
            if !self.request_is_current(&request, cx) {
                return;
            }
            if matches!(event, CallEvent::Progress(_)) {
                return;
            }
            self.history_request = None;
            match event {
                CallEvent::Done(value) => match ResourceTelemetryHistory::decode(&value) {
                    Ok(history) => {
                        self.history = Some(history);
                        self.history_environment = Some(request.environment);
                        self.history_error = None;
                    }
                    Err(()) => {
                        self.history_error =
                            Some("The resource history response could not be read.".to_owned());
                    }
                },
                CallEvent::Failed(message) => self.history_error = Some(nonempty(message)),
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if let Some(request) = self.retry_request.as_ref()
            && request.token == token
        {
            let request = request.clone();
            if !self.request_is_current(&request, cx) {
                return;
            }
            if matches!(event, CallEvent::Progress(_)) {
                return;
            }
            self.retry_request = None;
            match event {
                CallEvent::Done(value) => {
                    match serde_json::from_value::<model::ResourceTelemetryRetryResult>(value) {
                        Ok(result) if result.accepted => {
                            self.snapshot = Some(result.snapshot);
                            self.snapshot_environment = Some(request.environment.clone());
                            self.retry_error = None;
                            self.cancel_snapshot_request();
                            self.snapshot_loaded_environment = None;
                            if self.active {
                                self.start_snapshot(request.environment, cx);
                            }
                        }
                        Ok(_) => {
                            self.retry_error =
                                Some("The resource monitor retry was not accepted.".to_owned());
                        }
                        Err(_) => {
                            self.retry_error = Some(
                                "The resource monitor retry response could not be read.".to_owned(),
                            );
                        }
                    }
                }
                CallEvent::Failed(message) => {
                    self.retry_error = Some(nonempty(message));
                }
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        let Some(signal) = self.signal_requests.remove(&token) else {
            return;
        };
        if self.target_environment(cx).as_deref() != Some(signal.environment.as_str())
            || !self.can_maintain(cx)
        {
            return;
        }
        let signal = signal.signal.as_str();
        match event {
            CallEvent::Done(value) => match SignalProcessResult::decode(&value) {
                Ok(result) if result.signaled => {
                    self.signal_error = None;
                }
                Ok(result) => {
                    let message = result.message.unwrap_or_else(|| {
                        format!("Failed to send {signal} to process {}.", result.pid)
                    });
                    self.signal_error = Some(message.clone());
                    cx.emit(Notice {
                        title: format!("Could not send {signal}"),
                        description: Some(message),
                        error: true,
                    });
                }
                Err(_) => {
                    let message = "The process signal response could not be read.".to_owned();
                    self.signal_error = Some(message.clone());
                    cx.emit(Notice {
                        title: format!("Could not send {signal}"),
                        description: Some(message),
                        error: true,
                    });
                }
            },
            CallEvent::Failed(message) => {
                let message = nonempty(message);
                self.signal_error = Some(message.clone());
                cx.emit(Notice {
                    title: format!("Could not send {signal}"),
                    description: Some(message),
                    error: true,
                });
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn request_is_current(&self, request: &Request, cx: &App) -> bool {
        self.environment.as_deref() == Some(request.environment.as_str())
            && self.access(cx) == Access::Allowed
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let target = self.target_environment(cx);
        if target != self.environment {
            self.cancel_requests();
            self.environment = target.clone();
            self.snapshot = None;
            self.snapshot_environment = None;
            self.history = None;
            self.history_environment = None;
            self.snapshot_error = None;
            self.history_error = None;
            self.retry_error = None;
            self.signal_error = None;
            self.collapsed.clear();
            self.close_overlay(cx);
        }
        if !self.can_maintain(cx) {
            self.close_overlay(cx);
        }
        if self.access(cx) != Access::Allowed {
            self.cancel_requests();
            self.snapshot = None;
            self.snapshot_environment = None;
            self.history = None;
            self.history_environment = None;
            self.snapshot_loaded_environment = None;
            self.history_loaded_environment = None;
            self.snapshot_error = None;
            self.history_error = None;
            self.retry_error = None;
            self.signal_error = None;
            self.refreshing_snapshot = false;
            if self.active {
                cx.notify();
            }
            return;
        }
        if !self.active {
            return;
        }
        if let Some(environment) = target {
            if self.snapshot_loaded_environment.as_deref() != Some(environment.as_str()) {
                self.start_snapshot(environment.clone(), cx);
            }
            if self.history_loaded_environment.as_deref() != Some(environment.as_str()) {
                self.start_history(environment, cx);
            }
        }
    }

    fn target_environment(&self, cx: &App) -> Option<String> {
        let data = self.scope.read(cx).data();
        let ids = match resolve(self.scope.read(cx).search(), data) {
            Scope::Unavailable(_) => Vec::new(),
            Scope::Environment(id) => return Some(id),
            Scope::Project(ids) => ids,
            Scope::All => data
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
        };
        let connected: Vec<String> = ids
            .into_iter()
            .filter(|id| {
                data.environments
                    .iter()
                    .any(|environment| &environment.id == id && environment.connected)
            })
            .collect();
        connected
            .iter()
            .find(|id| id.as_str() == "primary")
            .cloned()
            .or_else(|| connected.first().cloned())
    }

    fn access(&self, cx: &App) -> Access {
        let Some(environment) = self.environment.as_deref() else {
            return Access::NoEnvironment;
        };
        let Some(environment) = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
        else {
            return Access::NoEnvironment;
        };
        if !environment.connected {
            return Access::Disconnected;
        }
        match &environment.permission {
            PermissionState::Unknown => Access::Checking,
            PermissionState::Known(grants) => {
                if grants.grants(ScopeRequirement::DiagnosticsRead) {
                    Access::Allowed
                } else {
                    Access::Denied
                }
            }
        }
    }

    fn can_maintain(&self, cx: &App) -> bool {
        if self.access(cx) != Access::Allowed {
            return false;
        }
        self.environment
            .as_deref()
            .and_then(|id| {
                self.scope
                    .read(cx)
                    .data()
                    .environments
                    .iter()
                    .find(|environment| environment.id == id)
            })
            .is_some_and(|environment| {
                environment
                    .permission
                    .grants(ScopeRequirement::EnvironmentMaintain)
            })
    }

    fn sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn end_call(&self, request: &Request) {
        if let Some(sender) = self.sender(&request.environment) {
            let _ = sender.try_send(Action::EndCall {
                token: request.token,
            });
        }
    }

    fn cancel_snapshot_request(&mut self) {
        if let Some(request) = self.snapshot_request.take() {
            self.end_call(&request);
        }
        self.refreshing_snapshot = false;
    }

    fn cancel_requests(&mut self) {
        self.cancel_snapshot_request();
        if let Some(request) = self.history_request.take() {
            self.end_call(&request);
        }
        if let Some(request) = self.retry_request.take() {
            self.end_call(&request);
        }
        self.signal_requests.clear();
    }

    fn start_snapshot(&mut self, environment: String, cx: &mut Context<Self>) {
        self.snapshot_loaded_environment = Some(environment.clone());
        self.snapshot_error = None;
        let Some(sender) = self.sender(&environment) else {
            self.snapshot_error = Some(tr("This environment is not connected."));
            self.refreshing_snapshot = false;
            cx.notify();
            return;
        };
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::SubscribeResourceTelemetry,
            payload: json!({}),
        };
        if sender.try_send(action).is_ok() {
            self.snapshot_request = Some(Request { token, environment });
            self.refreshing_snapshot = true;
        } else {
            self.snapshot_error = Some("The telemetry request could not be started.".to_owned());
            self.refreshing_snapshot = false;
        }
        cx.notify();
    }

    fn start_history(&mut self, environment: String, cx: &mut Context<Self>) {
        self.history_loaded_environment = Some(environment.clone());
        self.history_error = None;
        let Some(sender) = self.sender(&environment) else {
            self.history_error = Some(tr("This environment is not connected."));
            cx.notify();
            return;
        };
        let window = history_window(self.selected_window);
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::GetResourceTelemetryHistory,
            payload: json!({
                "windowMs": window.window_ms,
                "bucketMs": window.bucket_ms,
            }),
        };
        if sender.try_send(action).is_ok() {
            self.history_request = Some(Request { token, environment });
        } else {
            self.history_error =
                Some("The resource history request could not be started.".to_owned());
        }
        cx.notify();
    }

    fn refresh_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.access(cx) != Access::Allowed || self.refreshing_snapshot {
            return;
        }
        self.cancel_snapshot_request();
        self.snapshot_loaded_environment = None;
        self.refreshing_snapshot = true;
        if let Some(environment) = self.environment.clone() {
            self.start_snapshot(environment, cx);
        }
    }

    fn select_window(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.selected_window == index || self.access(cx) != Access::Allowed {
            return;
        }
        if let Some(request) = self.history_request.take() {
            self.end_call(&request);
        }
        self.selected_window = index;
        self.history = None;
        self.history_environment = None;
        self.history_error = None;
        self.history_loaded_environment = None;
        if let Some(environment) = self.environment.clone() {
            self.start_history(environment, cx);
        }
        cx.notify();
    }

    fn refresh_history(&mut self, cx: &mut Context<Self>) {
        if self.access(cx) != Access::Allowed || self.history_request.is_some() {
            return;
        }
        self.history_loaded_environment = None;
        if let Some(environment) = self.environment.clone() {
            self.start_history(environment, cx);
        }
    }

    fn retry_monitor(&mut self, cx: &mut Context<Self>) {
        if self.retry_request.is_some()
            || self.access(cx) != Access::Allowed
            || !self.can_maintain(cx)
        {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender(&environment) else {
            self.retry_error = Some(tr("This environment is not connected."));
            cx.notify();
            return;
        };
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::RetryResourceTelemetry,
            payload: json!({}),
        };
        if sender.try_send(action).is_ok() {
            self.retry_request = Some(Request { token, environment });
            self.retry_error = None;
        } else {
            self.retry_error = Some("The retry request could not be started.".to_owned());
        }
        cx.notify();
    }

    fn request_signal(
        &mut self,
        process: &ResourceTelemetryProcess,
        signal: ProcessSignal,
        cx: &mut Context<Self>,
    ) {
        if self.access(cx) != Access::Allowed
            || !self.can_maintain(cx)
            || !model::can_signal_process(process)
            || self
                .signal_requests
                .values()
                .any(|request| request.process_key == model::process_identity_key(process))
        {
            return;
        }
        if signal == ProcessSignal::Kill {
            self.confirm_signal = Some(PendingSignal {
                environment: self.environment.clone().unwrap_or_default(),
                identity: process.identity.clone(),
                name: model::format_process_name(process),
            });
            self.signal_error = None;
            cx.notify();
            return;
        }
        self.send_signal(process.identity.clone(), signal, cx);
    }

    fn confirm_pending_signal(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.confirm_signal.take() else {
            return;
        };
        cx.notify();
        if self.environment.as_deref() == Some(pending.environment.as_str()) {
            self.send_signal(pending.identity, ProcessSignal::Kill, cx);
        }
    }

    fn send_signal(
        &mut self,
        identity: ResourceTelemetryProcessIdentity,
        signal: ProcessSignal,
        cx: &mut Context<Self>,
    ) {
        if !self.active
            || !self.can_maintain(cx)
            || self.environment != self.target_environment(cx)
            || !self.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.processes.iter().any(|process| {
                    process.identity == identity && model::can_signal_process(process)
                })
            })
        {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender(&environment) else {
            self.signal_error = Some(tr("This environment is not connected."));
            cx.notify();
            return;
        };
        let process_key = format!("{}:{}", identity.pid, identity.start_time_ms);
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::SignalProcess,
            payload: json!({
                "pid": identity.pid,
                "startTimeMs": identity.start_time_ms,
                "signal": signal.as_str(),
            }),
        };
        if sender.try_send(action).is_ok() {
            self.signal_requests.insert(
                token,
                SignalRequest {
                    environment,
                    process_key,
                    signal,
                },
            );
            self.signal_error = None;
        } else {
            self.signal_error = Some("The process signal request could not be started.".to_owned());
        }
        cx.notify();
    }

    fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_millis() as i64)
    }

    fn current_snapshot(&self) -> Option<&ResourceTelemetrySnapshot> {
        self.snapshot
            .as_ref()
            .filter(|_| self.snapshot_environment == self.environment)
    }

    fn current_history(&self) -> Option<&ResourceTelemetryHistory> {
        self.history
            .as_ref()
            .filter(|_| self.history_environment == self.environment)
    }

    fn last_sample_label(&self) -> String {
        let Some(snapshot) = self.current_snapshot() else {
            return tr("Waiting for sample");
        };
        if crate::usage::parse_timestamp(&snapshot.read_at).is_none() {
            return "Sample time unavailable".to_owned();
        }
        format!(
            "Updated {}",
            crate::settings_scheduled_tasks::relative_label(
                Some(&snapshot.read_at),
                Self::now_ms()
            )
        )
    }

    fn resource_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let snapshot = self.current_snapshot();
        let native_unavailable = model::native_unavailable(snapshot);
        let all = snapshot.map(|snapshot| &snapshot.groups.all_t3);
        let placeholder = if native_unavailable {
            "Unavailable"
        } else {
            "..."
        };
        let metric = |value: String| {
            if all.is_none() || native_unavailable {
                placeholder.to_owned()
            } else {
                value
            }
        };
        let refresh_enabled = !self.refreshing_snapshot;
        let refresh = icon_button(
            "resource-monitor-refresh",
            Variant::GhostMuted,
            refresh_enabled,
            cx,
        )
        .debug_selector(|| "resource-monitor-refresh".to_owned())
        .tooltip(tooltip(tr("Refresh telemetry snapshot")))
        .child(Icon::new(Icons::RefreshCw).size(px(14.)));
        let refresh = if refresh_enabled {
            let view = view.clone();
            refresh.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.refresh_snapshot(cx));
            })
        } else {
            refresh
        };
        let mut header = h_flex().items_center().gap_2();
        if let Some(snapshot) = snapshot {
            header = header.child(
                div()
                    .debug_selector(|| "resource-monitor-native-status".to_owned())
                    .child(source_status_badge(
                        "Native",
                        &snapshot.health.native.status,
                        None,
                        cx,
                    )),
            );
        }
        header = header
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground.opacity(0.6))
                    .child(self.last_sample_label()),
            )
            .child(refresh);
        let mut rows = vec![
            h_flex()
                .items_center()
                .justify_between()
                .gap_4()
                .p_4()
                .child(
                    v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(9.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground.opacity(0.7))
                                .child(tr("T3 system footprint").to_uppercase()),
                        )
                        .child(
                            div()
                                .max_w(px(520.))
                                .text_xs()
                                .line_height(px(16.))
                                .text_color(theme.muted_foreground)
                                .child(
                                    tr("Live native counters for the server, providers, terminals, desktop processes, and the monitor itself."),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(9.))
                        .text_color(theme.muted_foreground.opacity(0.65))
                        .child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .bg(if snapshot.is_some_and(|snapshot| snapshot.sample_interval_ms > 0) {
                                    success_color(&theme)
                                } else {
                                    theme.muted_foreground.opacity(0.55)
                                }),
                        )
                        .child(snapshot.map_or_else(
                            || tr("Sampling every ..."),
                            |snapshot| model::format_sampling_status(snapshot.sample_interval_ms),
                        )),
                )
                .into_any_element(),
            h_flex()
                .items_start()
                .child(stat_card(
                    Icons::Gauge,
                    "Current CPU",
                    metric(all.map_or_else(String::new, |aggregate| {
                        format!("{}%", model::format_cpu_percent(aggregate.current_cpu_percent))
                    })),
                    all.map(|aggregate| {
                        format!(
                            "{} observed CPU time",
                            model::format_cpu_time(aggregate.cpu_time_ms as f64 / 1_000.)
                        )
                    }),
                    None,
                    cx,
                ))
                .child(stat_card(
                    Icons::Monitor,
                    "Resident memory",
                    metric(all.map_or_else(String::new, |aggregate| {
                        crate::clone_flow::format_bytes(aggregate.current_rss_bytes)
                    })),
                    all.map(|aggregate| {
                        format!(
                            "{} combined process peaks",
                            crate::clone_flow::format_bytes(aggregate.peak_rss_bytes)
                        )
                    }),
                    None,
                    cx,
                ))
                .child(stat_card(
                    Icons::Server,
                    "Process count",
                    metric(all.map_or_else(String::new, |aggregate| aggregate.process_count.to_string())),
                    all.map(|aggregate| {
                        format!(
                            "{} starts · {} exits",
                            aggregate.process_starts, aggregate.process_exits
                        )
                    }),
                    None,
                    cx,
                ))
                .into_any_element(),
            h_flex()
                .items_start()
                .child(stat_card(
                    Icons::HardDrive,
                    "Read throughput",
                    metric(all.map_or_else(String::new, |aggregate| {
                        model::format_rate(aggregate.io_read_bytes_per_second)
                    })),
                    all.map(|aggregate| {
                        format!(
                            "{} observed",
                            crate::clone_flow::format_bytes(aggregate.io_read_bytes)
                        )
                    }),
                    None,
                    cx,
                ))
                .child(stat_card(
                    Icons::HardDrive,
                    "Write throughput",
                    metric(all.map_or_else(String::new, |aggregate| {
                        model::format_rate(aggregate.io_write_bytes_per_second)
                    })),
                    all.map(|aggregate| {
                        format!(
                            "{} observed",
                            crate::clone_flow::format_bytes(aggregate.io_write_bytes)
                        )
                    }),
                    all.and_then(|aggregate| {
                        if aggregate.io_write_bytes_per_second >= 10. * 1_024. * 1_024. {
                            Some(theme.destructive)
                        } else if aggregate.io_write_bytes_per_second >= 1_024. * 1_024. {
                            Some(warning(&theme))
                        } else {
                            None
                        }
                    }),
                    cx,
                ))
                .child(stat_card(
                    Icons::Gauge,
                    "CPU speed limit",
                    match snapshot {
                        Some(_) if native_unavailable => tr("Unavailable"),
                        Some(snapshot) => snapshot.speed_limit_percent.map_or_else(
                            || tr("Unknown"),
                            |limit| format!("{limit:.0}%"),
                        ),
                        None => placeholder.to_owned(),
                    },
                    snapshot.map(|snapshot| {
                        format!("{} thermal state", snapshot.power.thermal_state)
                    }),
                    snapshot.and_then(|snapshot| {
                        snapshot
                            .speed_limit_percent
                            .filter(|limit| *limit < 80.)
                            .map(|_| warning(&theme))
                    }),
                    cx,
                ))
                .into_any_element(),
        ];
        if let Some(error) = &self.snapshot_error {
            rows.push(error_row(error.clone(), theme.destructive));
        }
        if let Some(snapshot) = snapshot {
            rows.push(
                h_flex()
                    .items_start()
                    .border_t_1()
                    .border_color(theme.border.opacity(0.6))
                    .bg(theme.muted.opacity(0.1))
                    .child(aggregate_card(
                        "Backend + agents",
                        &snapshot.groups.backend,
                        success_color(&theme),
                        cx,
                    ))
                    .child(aggregate_card(
                        "Desktop",
                        &snapshot.groups.electron,
                        info_color(&theme),
                        cx,
                    ))
                    .child(aggregate_card(
                        "Monitor overhead",
                        &snapshot.groups.monitor,
                        warning(&theme),
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        section_with_action(
            section_title(Icons::Gauge, "Resource monitor", cx),
            Some(header.into_any_element()),
            group(rows, cx),
        )
        .into_any_element()
    }

    fn host_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let snapshot = self.current_snapshot();
        let retry_shown = model::should_show_retry(snapshot, self.snapshot_error.is_some());
        let can_maintain = self.can_maintain(cx);
        let retrying = self.retry_request.is_some();
        let retry = retry_shown.then(|| {
            let retry = xs_button(
                "resource-monitor-retry",
                Variant::Outline,
                can_maintain && !retrying,
                cx,
            )
            .debug_selector(|| "resource-monitor-retry".to_owned())
            .tooltip(tooltip(tr("Retry the native resource monitor")))
            .child(Icon::new(Icons::RefreshCw).size(px(12.)))
            .child(tr("Retry monitor"));
            if can_maintain && !retrying {
                retry.on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.retry_monitor(cx));
                })
            } else {
                retry
            }
            .into_any_element()
        });
        let host_state = self.host_state(snapshot, cx);
        let collection = self.collection_health(snapshot, cx);
        let mut body = vec![
            h_flex()
                .items_start()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .p_4()
                        .gap_3()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(9.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground.opacity(0.7))
                                .child(Icon::new(Icons::Laptop).size(px(12.)))
                                .child(tr("Host state").to_uppercase()),
                        )
                        .child(host_state),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .p_4()
                        .gap_3()
                        .border_l_1()
                        .border_color(theme.border.opacity(0.6))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(9.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground.opacity(0.7))
                                .child(Icon::new(Icons::Gauge).size(px(12.)))
                                .child(tr("Collection health").to_uppercase()),
                        )
                        .child(collection),
                )
                .into_any_element(),
        ];
        if let Some(error) = &self.retry_error {
            body.push(error_row(error.clone(), theme.destructive));
        }
        section_with_action(
            section_title(Icons::Gauge, "Host & collection", cx),
            retry,
            group(body, cx),
        )
        .into_any_element()
    }

    fn host_state(&self, snapshot: Option<&ResourceTelemetrySnapshot>, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let Some(snapshot) = snapshot else {
            return note_row("Waiting for host state.", true, cx).into_any_element();
        };
        let has_signal = snapshot.power.on_battery != "unknown"
            || snapshot.power.low_power_mode != "unknown"
            || snapshot.power.idle != "unknown"
            || snapshot.power.locked != "unknown"
            || snapshot.power.thermal_state != "unknown";
        if !has_signal {
            return v_flex()
                .id("resource-host-unavailable")
                .debug_selector(|| "resource-host-unavailable".to_owned())
                .gap(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border.opacity(0.7))
                .bg(theme.muted.opacity(0.2))
                .p_4()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .child(tr("Desktop host signals not connected")),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .line_height(px(15.))
                        .text_color(theme.muted_foreground.opacity(0.7))
                        .child(
                            tr("Power, idle, lock, and thermal state are supplied by the desktop host. Process telemetry remains fully active in this browser session."),
                        ),
                )
                .into_any_element();
        }
        let boolean_state = |value: &str, true_label: &str, false_label: &str| match value {
            "true" => true_label.to_owned(),
            "false" => false_label.to_owned(),
            _ => tr("Unknown"),
        };
        let idle = format!(
            "{}{}",
            boolean_state(&snapshot.power.idle, "Idle", "Active"),
            snapshot
                .power
                .idle_seconds
                .map(|seconds| format!(" · {}s", seconds.round() as i64))
                .unwrap_or_default()
        );
        let session = if snapshot.power.suspended {
            tr("Suspended")
        } else {
            boolean_state(&snapshot.power.locked, "Locked", "Unlocked")
        };
        let thermal_color = matches!(
            snapshot.power.thermal_state.as_str(),
            "serious" | "critical"
        )
        .then_some(theme.destructive);
        v_flex()
            .child(detail_row(
                "Power source",
                boolean_state(&snapshot.power.on_battery, "Battery", "External power"),
                None,
                cx,
            ))
            .child(detail_row(
                "Low power mode",
                boolean_state(&snapshot.power.low_power_mode, "Enabled", "Disabled"),
                None,
                cx,
            ))
            .child(detail_row("Idle", idle, None, cx))
            .child(detail_row("Session", session, None, cx))
            .child(detail_row(
                "Thermal",
                snapshot.power.thermal_state.clone(),
                thermal_color,
                cx,
            ))
            .into_any_element()
    }

    fn collection_health(
        &self,
        snapshot: Option<&ResourceTelemetrySnapshot>,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let Some(snapshot) = snapshot else {
            return note_row(tr("Waiting for collector health."), true, cx).into_any_element();
        };
        let health_source = |label: &str, health: &ResourceTelemetrySourceHealth| {
            let expected_in_browser = health.status == "unavailable"
                && health
                    .last_error
                    .as_deref()
                    .is_some_and(|error| error.contains("'web' mode"));
            let detail = if expected_in_browser {
                tr("Available when this page runs inside the desktop app.")
            } else {
                health
                    .last_error
                    .clone()
                    .unwrap_or_else(|| tr("No reported errors"))
            };
            h_flex()
                .items_start()
                .justify_between()
                .gap_4()
                .border_t_1()
                .border_color(theme.border.opacity(0.5))
                .py(px(8.))
                .child(
                    v_flex()
                        .min_w_0()
                        .gap(px(3.))
                        .child(div().text_xs().child(label.to_owned()))
                        .child(
                            div()
                                .text_size(px(10.))
                                .line_height(px(15.))
                                .text_color(theme.muted_foreground.opacity(0.65))
                                .child(detail),
                        ),
                )
                .child(source_status_badge(
                    "",
                    &health.status,
                    expected_in_browser.then_some(("Desktop only", true)),
                    cx,
                ))
                .into_any_element()
        };
        v_flex()
            .child(health_source(
                "Native process monitor",
                &snapshot.health.native,
            ))
            .child(health_source(
                "Electron main process",
                &snapshot.health.desktop,
            ))
            .child(detail_row(
                "Collection time",
                model::format_duration_micros(snapshot.health.collection_duration_micros),
                None,
                cx,
            ))
            .child(detail_row(
                "Process scan",
                format!(
                    "{}/{} retained",
                    snapshot.health.retained_process_count, snapshot.health.scanned_process_count
                ),
                None,
                cx,
            ))
            .child(detail_row(
                "Inaccessible",
                snapshot.health.inaccessible_process_count.to_string(),
                (snapshot.health.inaccessible_process_count > 0).then_some(warning(&theme)),
                cx,
            ))
            .child(detail_row(
                "Sidecar",
                snapshot.health.sidecar_version.clone().map_or_else(
                    || tr("Unavailable"),
                    |version| {
                        snapshot
                            .health
                            .sidecar_pid
                            .map_or_else(|| version.clone(), |pid| format!("{version} · PID {pid}"))
                    },
                ),
                None,
                cx,
            ))
            .child(detail_row(
                "Restarts",
                snapshot.health.restart_count.to_string(),
                None,
                cx,
            ))
            .into_any_element()
    }

    fn timeline_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let history = self.current_history();
        let mut controls = h_flex().items_center().gap_1();
        for (index, window) in HISTORY_WINDOWS.iter().enumerate() {
            let selected = self.selected_window == index;
            let label = model::format_history_window(window.window_ms);
            let button = xs_button(
                format!("resource-history-window-{index}"),
                if selected {
                    Variant::Outline
                } else {
                    Variant::GhostMuted
                },
                true,
                cx,
            )
            .debug_selector(move || format!("resource-history-window-{index}"))
            .child(label);
            let view = view.clone();
            controls = controls.child(button.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.select_window(index, cx));
            }));
        }
        let loading = self.history_request.is_some();
        let refresh = icon_button(
            "resource-history-refresh",
            Variant::GhostMuted,
            !loading,
            cx,
        )
        .debug_selector(|| "resource-history-refresh".to_owned())
        .tooltip(tooltip(tr("Refresh resource history")))
        .child(Icon::new(Icons::RefreshCw).size(px(14.)));
        let refresh = if loading {
            refresh
        } else {
            let view = view.clone();
            refresh.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.refresh_history(cx));
            })
        };
        controls = controls.child(refresh);
        let mut body = Vec::new();
        if let Some(error) = &self.history_error {
            body.push(error_row(error.clone(), theme.destructive));
        }
        body.push(self.history_chart(history, cx));
        body.push(self.history_table(history, cx));
        section_with_action(
            section_title(Icons::HardDrive, "Resource timeline", cx),
            Some(controls.into_any_element()),
            group(body, cx),
        )
        .into_any_element()
    }

    fn history_chart(&self, history: Option<&ResourceTelemetryHistory>, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let buckets = history.map_or(&[][..], |history| &history.buckets);
        let max_cpu = buckets
            .iter()
            .fold(1_f64, |max, bucket| max.max(bucket.avg_cpu_percent));
        let max_io = buckets.iter().fold(1_u64, |max, bucket| {
            max.max(bucket.io_read_bytes.saturating_add(bucket.io_write_bytes))
        });
        let legend = |color: gpui::Hsla, label: &str| {
            h_flex()
                .items_center()
                .gap_1()
                .child(div().h(px(6.)).w(px(12.)).rounded_full().bg(color))
                .child(label.to_owned())
                .into_any_element()
        };
        let mut bars = h_flex()
            .h(px(112.))
            .w_full()
            .items_end()
            .gap_1()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border.opacity(0.4))
            .bg(theme.muted.opacity(0.08))
            .px_2()
            .py_2();
        for (index, bucket) in buckets.iter().enumerate() {
            let height = |value: f64, max: f64, minimum: f64| {
                if value <= 0. {
                    0.
                } else {
                    (value / max.max(1.) * 100.).max(minimum)
                }
            };
            let cpu_height = height(bucket.avg_cpu_percent, max_cpu, 2.);
            let read_height = height(bucket.io_read_bytes as f64, max_io as f64, 1.);
            let write_height = height(bucket.io_write_bytes as f64, max_io as f64, 1.);
            let tooltip_text = format!(
                "CPU avg {}% · CPU peak {}% · Read {} · Write {}",
                model::format_cpu_percent(bucket.avg_cpu_percent),
                model::format_cpu_percent(bucket.max_cpu_percent),
                crate::clone_flow::format_bytes(bucket.io_read_bytes),
                crate::clone_flow::format_bytes(bucket.io_write_bytes),
            );
            bars = bars.child(
                h_flex()
                    .id(ElementId::from(("resource-history-bucket", index)))
                    .debug_selector(move || format!("resource-history-bucket-{index}"))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_end()
                    .gap(px(1.))
                    .tooltip(tooltip(tooltip_text))
                    .child(
                        div()
                            .flex_1()
                            .h(px(cpu_height as f32))
                            .rounded_t(px(2.))
                            .bg(theme.foreground.opacity(0.65)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(read_height as f32))
                            .rounded_t(px(2.))
                            .bg(info_color(&theme).opacity(0.7)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(write_height as f32))
                            .rounded_t(px(2.))
                            .bg(warning(&theme).opacity(0.8)),
                    ),
            );
        }
        v_flex()
            .gap_3()
            .p_4()
            .child(
                h_flex()
                    .items_center()
                    .gap_4()
                    .text_size(px(9.))
                    .text_color(theme.muted_foreground.opacity(0.65))
                    .child(legend(theme.foreground.opacity(0.7), "CPU average"))
                    .child(legend(info_color(&theme).opacity(0.7), "I/O reads"))
                    .child(legend(warning(&theme).opacity(0.8), "I/O writes")),
            )
            .child(bars)
            .into_any_element()
    }

    fn history_table(&self, history: Option<&ResourceTelemetryHistory>, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let processes = history.map_or(&[][..], |history| &history.top_processes);
        let widths = [240., 100., 80., 80., 85., 85., 85., 70., 60.];
        let labels = [
            "Process", "Category", "CPU Time", "Peak CPU", "Peak Mem", "Read", "Write", "Samples",
            "PID",
        ];
        let mut rows = Vec::new();
        if processes.is_empty() {
            rows.push(
                div()
                    .w(px(widths.iter().sum::<f32>()))
                    .child(note_row(
                        tr("No retained process samples in this window."),
                        true,
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        for process in processes {
            let name = if process.name.is_empty() {
                process.command.clone()
            } else {
                process.name.clone()
            };
            rows.push(table_row(
                &widths,
                vec![
                    table_cell(widths[0], text_cell(name, cx), false),
                    table_cell(
                        widths[1],
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(model::category_label(&process.category))
                            .into_any_element(),
                        false,
                    ),
                    table_cell(
                        widths[2],
                        mono_text(
                            model::format_cpu_time(process.cpu_time_ms as f64 / 1_000.),
                            None,
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[3],
                        mono_text(
                            format!("{}%", model::format_cpu_percent(process.max_cpu_percent)),
                            None,
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[4],
                        mono_text(
                            crate::clone_flow::format_bytes(process.peak_rss_bytes),
                            None,
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[5],
                        mono_text(
                            crate::clone_flow::format_bytes(process.io_read_bytes),
                            Some(info_color(&theme)),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[6],
                        mono_text(
                            crate::clone_flow::format_bytes(process.io_write_bytes),
                            Some(warning(&theme)),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[7],
                        mono_text(
                            process.sample_count.to_string(),
                            Some(theme.muted_foreground),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[8],
                        mono_text(
                            process.identity.pid.to_string(),
                            Some(theme.muted_foreground),
                            cx,
                        ),
                        true,
                    ),
                ],
                cx,
            ));
        }
        div()
            .id("resource-history-table")
            .debug_selector(|| "resource-history-table".to_owned())
            .w_full()
            .overflow_x_scroll()
            .border_t_1()
            .border_color(theme.border.opacity(0.6))
            .child(
                v_flex()
                    .w(px(widths.iter().sum::<f32>()))
                    .child(table_header(&widths, &labels, cx))
                    .children(rows),
            )
            .into_any_element()
    }

    fn process_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let snapshot = self.current_snapshot();
        let mut body = Vec::new();
        if let Some(error) = &self.signal_error {
            body.push(error_row(error.clone(), theme.destructive));
        }
        body.push(self.process_table(snapshot, cx));
        let identity = snapshot.map(|_| {
            h_flex()
                .items_center()
                .gap_1()
                .text_size(px(10.))
                .text_color(theme.muted_foreground.opacity(0.55))
                .child(format!("{}:", tr("Identity")))
                .child(div().font_family("monospace").child(tr("PID + start time")))
                .into_any_element()
        });
        section_with_action(
            section_title(Icons::Server, "Live process tree", cx),
            identity,
            group(body, cx),
        )
        .into_any_element()
    }

    fn process_table(
        &self,
        snapshot: Option<&ResourceTelemetrySnapshot>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let empty = snapshot.map_or(&[][..], |snapshot| &snapshot.processes);
        let visible = model::visible_processes(empty, &self.collapsed);
        let can_maintain = self.can_maintain(cx);
        let widths = [240., 100., 65., 80., 85., 85., 85., 85., 85., 60., 110.];
        let labels = [
            "Process",
            "Category",
            "CPU",
            "CPU Time",
            "Memory",
            "Read/s",
            "Write/s",
            "Read Total",
            "Write Total",
            "PID",
            "Kill",
        ];
        let mut rows = Vec::new();
        if visible.is_empty() {
            let native_unavailable = model::native_unavailable(snapshot);
            rows.push(
                div()
                    .w(px(widths.iter().sum::<f32>()))
                    .id(if native_unavailable {
                        "resource-process-native-unavailable"
                    } else {
                        "resource-process-waiting"
                    })
                    .debug_selector(move || {
                        if native_unavailable {
                            "resource-process-native-unavailable".to_owned()
                        } else {
                            "resource-process-waiting".to_owned()
                        }
                    })
                    .child(note_row(
                        if model::native_unavailable(snapshot) {
                            "Native process telemetry is unavailable on this host."
                        } else {
                            "Waiting for the native process monitor."
                        },
                        true,
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        for process in visible {
            let key = model::process_identity_key(process);
            let name = model::format_process_name(process);
            let collapsed = self.collapsed.contains(&key);
            let has_children = !process.child_pids.is_empty();
            let toggle = if has_children {
                let view = view.clone();
                let key = key.clone();
                let name = name.clone();
                let id = format!("resource-process-toggle-{}", process.identity.pid);
                Some(
                    icon_button(id.clone(), Variant::GhostMuted, true, cx)
                        .debug_selector(move || id.clone())
                        .tooltip(tooltip(if collapsed {
                            format!("Expand {name}")
                        } else {
                            format!("Collapse {name}")
                        }))
                        .child(
                            Icon::new(if collapsed {
                                Icons::ChevronRight
                            } else {
                                Icons::ChevronDown
                            })
                            .size(px(12.)),
                        )
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                if this.collapsed.contains(&key) {
                                    this.collapsed.remove(&key);
                                } else {
                                    this.collapsed.insert(key.clone());
                                }
                                cx.notify();
                            });
                        })
                        .into_any_element(),
                )
            } else {
                None
            };
            let name_cell = h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .pl(px((process.depth.min(7) * 10) as f32))
                .child(div().w(px(22.)).flex_shrink_0().children(toggle))
                .child(
                    div()
                        .size(px(6.))
                        .rounded_full()
                        .bg(match process.category.as_str() {
                            "resource-monitor" => warning(&theme),
                            "electron-main" | "electron-renderer" | "electron-gpu"
                            | "electron-utility" => info_color(&theme),
                            "server" => gpui::rgb(0x8b5cf6).into(),
                            _ => success_color(&theme),
                        }),
                )
                .child(
                    div()
                        .id(ElementId::from((
                            "resource-process-name",
                            process.identity.pid,
                        )))
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(name)
                        .tooltip(tooltip(if process.command.is_empty() {
                            process.name.clone()
                        } else {
                            process.command.clone()
                        })),
                )
                .into_any_element();
            let signaling = self
                .signal_requests
                .values()
                .any(|request| request.process_key == key);
            let signalable = model::can_signal_process(process);
            let actions = if signalable {
                let int = xs_button(
                    format!("resource-process-int-{}", process.identity.pid),
                    Variant::Outline,
                    can_maintain && !signaling,
                    cx,
                )
                .debug_selector({
                    let id = format!("resource-process-int-{}", process.identity.pid);
                    move || id.clone()
                })
                .tooltip(tooltip(tr("Send SIGINT")))
                .child("INT");
                let kill = xs_button(
                    format!("resource-process-kill-{}", process.identity.pid),
                    Variant::DestructiveOutline,
                    can_maintain && !signaling,
                    cx,
                )
                .debug_selector({
                    let id = format!("resource-process-kill-{}", process.identity.pid);
                    move || id.clone()
                })
                .tooltip(tooltip(tr("Send SIGKILL")))
                .child("KILL");
                if can_maintain && !signaling {
                    let int = {
                        let view = view.clone();
                        let process = process.clone();
                        int.on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.request_signal(&process, ProcessSignal::Int, cx)
                            });
                        })
                    };
                    let kill = {
                        let view = view.clone();
                        let process = process.clone();
                        kill.on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.request_signal(&process, ProcessSignal::Kill, cx)
                            });
                        })
                    };
                    h_flex()
                        .justify_end()
                        .gap_1()
                        .child(int)
                        .child(kill)
                        .into_any_element()
                } else {
                    h_flex()
                        .justify_end()
                        .gap_1()
                        .child(int)
                        .child(kill)
                        .into_any_element()
                }
            } else {
                div()
                    .text_right()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground.opacity(0.35))
                    .child("-")
                    .into_any_element()
            };
            rows.push(table_row(
                &widths,
                vec![
                    table_cell(widths[0], name_cell, false),
                    table_cell(
                        widths[1],
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(model::category_label(&process.category))
                            .into_any_element(),
                        false,
                    ),
                    table_cell(
                        widths[2],
                        mono_text(
                            format!("{}%", model::format_cpu_percent(process.cpu_percent)),
                            None,
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[3],
                        mono_text(
                            model::format_cpu_time(process.cpu_time_ms as f64 / 1_000.),
                            None,
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[4],
                        mono_text(
                            crate::clone_flow::format_bytes(process.resident_bytes),
                            None,
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[5],
                        mono_text(
                            model::format_rate(process.io_read_bytes_per_second),
                            Some(info_color(&theme)),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[6],
                        mono_text(
                            model::format_rate(process.io_write_bytes_per_second),
                            Some(warning(&theme)),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[7],
                        mono_text(
                            crate::clone_flow::format_bytes(process.io_read_bytes),
                            Some(theme.muted_foreground),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[8],
                        div()
                            .id(ElementId::from((
                                "resource-process-write-total",
                                process.identity.pid,
                            )))
                            .child(mono_text(
                                crate::clone_flow::format_bytes(process.io_write_bytes),
                                Some(theme.muted_foreground),
                                cx,
                            ))
                            .tooltip(tooltip(model::io_semantics_label(&process.io_semantics)))
                            .into_any_element(),
                        true,
                    ),
                    table_cell(
                        widths[9],
                        mono_text(
                            process.identity.pid.to_string(),
                            Some(theme.muted_foreground),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(widths[10], actions, true),
                ],
                cx,
            ));
        }
        div()
            .id("resource-process-table")
            .debug_selector(|| "resource-process-table".to_owned())
            .w_full()
            .overflow_x_scroll()
            .child(
                v_flex()
                    .w(px(widths.iter().sum::<f32>()))
                    .child(table_header(&widths, &labels, cx))
                    .children(rows),
            )
            .into_any_element()
    }

    fn attribution_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let entries = self
            .current_snapshot()
            .map_or(&[][..], |snapshot| &snapshot.attribution.entries);
        let widths = [180., 220., 110., 110., 80., 90.];
        let labels = [
            "Component",
            "Operation",
            "Logical Read",
            "Logical Write",
            "Count",
            "Time",
        ];
        let mut rows = Vec::new();
        if entries.is_empty() {
            rows.push(
                div()
                    .w(px(widths.iter().sum::<f32>()))
                    .child(note_row(
                        tr("No instrumented application I/O has been recorded yet."),
                        true,
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        for entry in entries {
            rows.push(table_row(
                &widths,
                vec![
                    table_cell(widths[0], text_cell(entry.component.clone(), cx), false),
                    table_cell(
                        widths[1],
                        div()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(entry.operation.clone())
                            .into_any_element(),
                        false,
                    ),
                    table_cell(
                        widths[2],
                        mono_text(
                            crate::clone_flow::format_bytes(entry.logical_read_bytes),
                            Some(info_color(&theme)),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[3],
                        mono_text(
                            crate::clone_flow::format_bytes(entry.logical_write_bytes),
                            Some(warning(&theme)),
                            cx,
                        ),
                        true,
                    ),
                    table_cell(
                        widths[4],
                        mono_text(entry.count.to_string(), None, cx),
                        true,
                    ),
                    table_cell(
                        widths[5],
                        mono_text(
                            format!(
                                "{}s",
                                model::format_duration_seconds(entry.duration_ms as f64 / 1_000.)
                            ),
                            Some(theme.muted_foreground),
                            cx,
                        ),
                        true,
                    ),
                ],
                cx,
            ));
        }
        let table = div()
            .id("resource-attribution-table")
            .debug_selector(|| "resource-attribution-table".to_owned())
            .w_full()
            .overflow_x_scroll()
            .border_t_1()
            .border_color(theme.border.opacity(0.6))
            .child(
                v_flex()
                    .w(px(widths.iter().sum::<f32>()))
                    .child(table_header(&widths, &labels, cx))
                    .children(rows),
            );
        section_with_action(
            section_title(Icons::HardDrive, "Instrumented application I/O", cx),
            Some(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground.opacity(0.55))
                    .child(tr("Logical bytes by operation"))
                    .into_any_element(),
            ),
            group(
                vec![
                    div()
                        .bg(theme.muted.opacity(0.15))
                        .p_4()
                        .text_size(px(10.))
                        .line_height(px(15.))
                        .text_color(theme.muted_foreground)
                        .child(
                            tr("Native counters identify which process is reading or writing. These application-level counters identify known T3 operations so process spikes can be correlated with specific persistence and logging paths."),
                        )
                        .into_any_element(),
                    table.into_any_element(),
                ],
                cx,
            ),
        )
        .into_any_element()
    }

    pub(super) fn close_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirm_signal.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    pub(super) fn confirming_signal(&self) -> bool {
        self.confirm_signal.is_some()
    }

    pub(super) fn overlay(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.confirm_signal.as_ref()?;
        let view = cx.entity();
        let cancel = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| this.close_overlay(cx));
            }
        };
        let confirm = move |_: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| this.confirm_pending_signal(cx));
        };
        Some(confirm_dialog(
            ConfirmSpec::titled(
                "resource-monitor-signal-confirm",
                "Send SIGKILL?",
                format!(
                    "Send SIGKILL to process {} (PID {})? This cannot be handled by the process.",
                    pending.name, pending.identity.pid
                ),
            )
            .destructive()
            .confirm_label(tr("Send SIGKILL")),
            confirm,
            cancel,
            window,
            cx,
        ))
    }
}

impl Render for ResourceMonitorPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.access(cx) != Access::Allowed {
            return v_flex().w_full().into_any_element();
        }
        v_flex()
            .w_full()
            .gap_8()
            .child(self.resource_section(cx))
            .child(self.host_section(cx))
            .child(self.timeline_section(cx))
            .child(self.process_section(cx))
            .child(self.attribution_section(cx))
            .into_any_element()
    }
}

fn error_row(message: String, color: gpui::Hsla) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap_2()
        .p_4()
        .text_xs()
        .line_height(px(16.))
        .text_color(color)
        .child(
            Icon::new(Icons::TriangleAlert)
                .size(px(14.))
                .flex_shrink_0(),
        )
        .child(div().min_w_0().child(message))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::SessionGrants;
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData, ScopeSearch};
    use gpui::TestAppContext;
    use serde_json::Value;

    fn permission(scopes: &[&str]) -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        ))
    }

    fn diagnostics_permission() -> PermissionState {
        permission(&["diagnostics:read"])
    }

    fn maintain_permission() -> PermissionState {
        permission(&["diagnostics:read", "environment:maintain"])
    }

    fn environment(permission: PermissionState) -> Environment {
        Environment {
            id: "primary".to_owned(),
            label: "Primary".to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission,
        }
    }

    fn scope() -> ScopeData {
        ScopeData {
            ready: true,
            environments: vec![environment(maintain_permission())],
            projects: Vec::new(),
        }
    }

    fn scope_with(permission: PermissionState) -> ScopeData {
        ScopeData {
            ready: true,
            environments: vec![environment(permission)],
            projects: Vec::new(),
        }
    }

    fn search() -> ScopeSearch {
        ScopeSearch {
            project: None,
            machine: Some("primary".to_owned()),
        }
    }

    fn panel(
        cx: &mut TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<ResourceMonitorPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar.set_search_for_test(search(), cx);
                bar
            });
            ResourceMonitorPanel::new(actions.clone(), scope, cx)
        });
        (panel, calls, cx)
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call, Value) {
        match calls.try_recv().expect("resource monitor RPC") {
            Action::Call {
                token,
                call,
                payload,
            } => (token, call, payload),
            other => panic!("unexpected action: {other:?}"),
        }
    }

    fn snapshot_json() -> Value {
        crate::settings_resource_monitor::tests::snapshot_json()
    }

    fn history_json() -> Value {
        let template = snapshot_json();
        let process = &template["processes"][1];
        json!({
            "readAt": "2026-05-05T10:00:00.000Z",
            "windowMs": 15 * 60_000,
            "bucketMs": 30_000,
            "sampleIntervalMs": 1000,
            "retainedSampleCount": 2,
            "buckets": [{
                "startedAt": "2026-05-05T09:59:30.000Z",
                "endedAt": "2026-05-05T10:00:00.000Z",
                "avgCpuPercent": 4.5,
                "maxCpuPercent": 9.0,
                "maxRssBytes": 1048576,
                "ioReadBytes": 1024,
                "ioWriteBytes": 2048,
                "maxProcessCount": 3
            }],
            "topProcesses": [{
                "identity": process["identity"],
                "ppid": process["ppid"],
                "depth": process["depth"],
                "name": process["name"],
                "command": process["command"],
                "category": process["category"],
                "firstSeenAt": process["firstSeenAt"],
                "lastSeenAt": process["lastSeenAt"],
                "currentCpuPercent": 3.0,
                "avgCpuPercent": 2.5,
                "maxCpuPercent": 6.0,
                "cpuTimeMs": 1000,
                "currentRssBytes": 524288,
                "peakRssBytes": 524288,
                "ioReadBytes": 128,
                "ioWriteBytes": 256,
                "ioSemantics": "logical",
                "sampleCount": 2
            }],
            "health": template["health"]
        })
    }

    fn load_snapshot(
        panel: &Entity<ResourceMonitorPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        mut snapshot: Value,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Progress(snapshot.take()), cx)
            })
        });
    }

    fn load_history(
        panel: &Entity<ResourceMonitorPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(history_json()), cx)
            })
        });
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.simulate_resize(gpui::size(px(1500.), px(3600.)));
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, id: &'static str) {
        let point = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing debug bounds for {id}"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn activation_reads_native_snapshots_and_history_for_the_selected_environment(
        cx: &mut TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));

        let (snapshot_token, snapshot_call, snapshot_payload) = next_call(&calls);
        assert!(model::owns(snapshot_token));
        assert!(!crate::settings_telemetry_export::owns(snapshot_token));
        assert_eq!(snapshot_call, Call::SubscribeResourceTelemetry);
        assert_eq!(snapshot_payload, json!({}));

        let (history_token, history_call, history_payload) = next_call(&calls);
        assert!(model::owns(history_token));
        assert_eq!(history_call, Call::GetResourceTelemetryHistory);
        assert_eq!(
            history_payload,
            json!({"windowMs": 15 * 60_000, "bucketMs": 30_000})
        );
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn denied_diagnostics_access_never_sends_requests(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope_with(permission(&["orchestration:read"])));
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));

        assert!(calls.try_recv().is_err());
        assert_eq!(cx.update(|_, cx| panel.read(cx).access(cx)), Access::Denied);
        assert!(!cx.update(|_, cx| panel.read(cx).refreshing_snapshot));
    }

    #[gpui::test]
    fn late_permission_grant_starts_the_reads(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope_with(PermissionState::Unknown));
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        assert!(calls.try_recv().is_err());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission("primary", diagnostics_permission(), cx);
                });
            });
        });

        assert_eq!(next_call(&calls).1, Call::SubscribeResourceTelemetry);
        assert_eq!(next_call(&calls).1, Call::GetResourceTelemetryHistory);
    }

    #[gpui::test]
    fn refresh_restarts_the_native_subscription_and_retains_the_last_sample(
        cx: &mut TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (history_token, _, _) = next_call(&calls);
        load_snapshot(&panel, cx, snapshot_token, snapshot_json());
        load_history(&panel, cx, history_token);
        draw(cx);
        click(cx, "resource-monitor-refresh");

        match calls.try_recv().expect("end old subscription") {
            Action::EndCall { token } => assert_eq!(token, snapshot_token),
            other => panic!("unexpected action: {other:?}"),
        }
        let (new_token, call, _) = next_call(&calls);
        assert_eq!(call, Call::SubscribeResourceTelemetry);
        assert_ne!(new_token, snapshot_token);
        assert!(cx.update(|_, cx| panel.read(cx).current_snapshot().is_some()));

        let mut next = snapshot_json();
        next["groups"]["allT3"]["processCount"] = json!(9);
        load_snapshot(&panel, cx, new_token, next);
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .current_snapshot()
                    .map(|snapshot| snapshot.groups.all_t3.process_count)
            }),
            Some(9)
        );
    }

    #[gpui::test]
    fn history_period_selection_and_refresh_use_their_own_contract(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (history_token, _, _) = next_call(&calls);
        load_snapshot(&panel, cx, snapshot_token, snapshot_json());
        load_history(&panel, cx, history_token);
        draw(cx);

        click(cx, "resource-history-window-0");
        let (new_history_token, call, payload) = next_call(&calls);
        assert_eq!(call, Call::GetResourceTelemetryHistory);
        assert_eq!(payload, json!({"windowMs": 5 * 60_000, "bucketMs": 15_000}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(new_history_token, CallEvent::Done(history_json()), cx);
            });
        });
        draw(cx);
        click(cx, "resource-history-refresh");
        let (_, call, payload) = next_call(&calls);
        assert_eq!(call, Call::GetResourceTelemetryHistory);
        assert_eq!(payload, json!({"windowMs": 5 * 60_000, "bucketMs": 15_000}));
    }

    #[gpui::test]
    fn retry_uses_the_maintain_permission_and_accepts_a_mock_result(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (_, _, _) = next_call(&calls);
        let mut snapshot = snapshot_json();
        snapshot["health"]["native"]["status"] = json!("degraded");
        load_snapshot(&panel, cx, snapshot_token, snapshot);
        draw(cx);

        assert!(cx.debug_bounds("resource-monitor-retry").is_some());
        click(cx, "resource-monitor-retry");
        let (retry_token, call, payload) = next_call(&calls);
        assert_eq!(call, Call::RetryResourceTelemetry);
        assert_eq!(payload, json!({}));

        let retry_result = json!({
            "accepted": true,
            "snapshot": snapshot_json(),
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(retry_token, CallEvent::Done(retry_result), cx)
            })
        });
        match calls.try_recv().expect("end old subscription") {
            Action::EndCall { token } => assert_eq!(token, snapshot_token),
            other => panic!("unexpected action: {other:?}"),
        }
        assert_eq!(next_call(&calls).1, Call::SubscribeResourceTelemetry);
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .current_snapshot()
                    .map(|snapshot| snapshot.health.native.status.clone())
            }),
            Some("healthy".to_owned())
        );
    }

    #[gpui::test]
    fn retry_is_not_available_without_maintain_permission(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope_with(diagnostics_permission()));
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (_, _, _) = next_call(&calls);
        let mut snapshot = snapshot_json();
        snapshot["health"]["native"]["status"] = json!("unavailable");
        load_snapshot(&panel, cx, snapshot_token, snapshot);
        draw(cx);

        assert!(cx.debug_bounds("resource-monitor-retry").is_some());
        click(cx, "resource-monitor-retry");
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn unsupported_native_telemetry_and_missing_desktop_power_are_explicit(
        cx: &mut TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (history_token, _, _) = next_call(&calls);
        let mut snapshot = snapshot_json();
        snapshot["health"]["native"]["status"] = json!("unavailable");
        snapshot["processes"] = json!([]);
        snapshot["power"] = json!({
            "source": "unknown",
            "idle": "unknown",
            "idleSeconds": null,
            "locked": "unknown",
            "suspended": false,
            "onBattery": "unknown",
            "lowPowerMode": "unknown",
            "thermalState": "unknown",
            "stale": false,
            "updatedAt": "2026-05-05T10:00:00.000Z"
        });
        load_snapshot(&panel, cx, snapshot_token, snapshot);
        load_history(&panel, cx, history_token);
        draw(cx);

        assert!(cx.debug_bounds("resource-monitor-native-status").is_some());
        assert!(cx.debug_bounds("resource-host-unavailable").is_some());
        assert!(cx.debug_bounds("resource-monitor-refresh").is_some());
        assert!(cx.debug_bounds("resource-history-refresh").is_some());
        assert!(cx.debug_bounds("resource-history-bucket-0").is_some());
        assert!(cx.debug_bounds("resource-history-table").is_some());
        assert!(
            cx.debug_bounds("resource-process-native-unavailable")
                .is_some()
        );
        assert!(cx.debug_bounds("resource-attribution-table").is_some());
    }

    #[gpui::test]
    fn failed_native_refresh_keeps_the_previous_sample_and_reports_the_error(
        cx: &mut TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (history_token, _, _) = next_call(&calls);
        load_snapshot(&panel, cx, snapshot_token, snapshot_json());
        load_history(&panel, cx, history_token);
        draw(cx);
        click(cx, "resource-monitor-refresh");
        match calls.try_recv().expect("end old subscription") {
            Action::EndCall { token } => assert_eq!(token, snapshot_token),
            other => panic!("unexpected action: {other:?}"),
        }
        let (new_token, _, _) = next_call(&calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    new_token,
                    CallEvent::Failed("collector stopped".to_owned()),
                    cx,
                );
            });
        });
        let (retained, error, refreshing) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.current_snapshot().is_some(),
                panel.snapshot_error.clone(),
                panel.refreshing_snapshot,
            )
        });
        assert!(retained);
        assert_eq!(error.as_deref(), Some("collector stopped"));
        assert!(!refreshing);
    }

    #[gpui::test]
    fn failed_history_refresh_keeps_the_previous_window(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (history_token, _, _) = next_call(&calls);
        load_snapshot(&panel, cx, snapshot_token, snapshot_json());
        load_history(&panel, cx, history_token);
        draw(cx);
        click(cx, "resource-history-refresh");
        let (new_history_token, _, _) = next_call(&calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    new_history_token,
                    CallEvent::Failed("history unavailable".to_owned()),
                    cx,
                );
            });
        });
        let (retained, error) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.current_history().is_some(),
                panel.history_error.clone(),
            )
        });
        assert!(retained);
        assert_eq!(error.as_deref(), Some("history unavailable"));
    }

    #[gpui::test]
    fn process_tree_expands_and_collapses_from_the_native_snapshot(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (history_token, _, _) = next_call(&calls);
        load_snapshot(&panel, cx, snapshot_token, snapshot_json());
        load_history(&panel, cx, history_token);
        draw(cx);

        assert!(cx.debug_bounds("resource-process-int-43").is_some());
        click(cx, "resource-process-toggle-42");
        assert!(cx.update(|_, cx| { panel.read(cx).collapsed.contains("42:1000") }));
        draw(cx);
        assert!(cx.debug_bounds("resource-process-toggle-42").is_some());
        assert!(cx.debug_bounds("resource-process-int-43").is_none());

        click(cx, "resource-process-toggle-42");
        draw(cx);
        assert!(cx.debug_bounds("resource-process-int-43").is_some());
    }

    #[gpui::test]
    fn signal_actions_send_identity_checked_mock_rpcs_only(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (history_token, _, _) = next_call(&calls);
        load_snapshot(&panel, cx, snapshot_token, snapshot_json());
        load_history(&panel, cx, history_token);
        draw(cx);

        click(cx, "resource-process-int-43");
        let (signal_token, call, payload) = next_call(&calls);
        assert_eq!(call, Call::SignalProcess);
        assert_eq!(
            payload,
            json!({"pid": 43, "startTimeMs": 1100, "signal": "SIGINT"})
        );
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .signal_requests
                    .get(&signal_token)
                    .map(|request| request.process_key.clone())
            }),
            Some("43:1100".to_owned())
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    signal_token,
                    CallEvent::Done(json!({
                        "pid": 43,
                        "signal": "SIGINT",
                        "signaled": true,
                        "message": {"_tag": "None"}
                    })),
                    cx,
                );
            });
        });
        assert_eq!(cx.update(|_, cx| panel.read(cx).signal_error.clone()), None);
    }

    #[gpui::test]
    fn signal_controls_are_disabled_without_maintain_permission(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, scope_with(diagnostics_permission()));
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (snapshot_token, _, _) = next_call(&calls);
        let (history_token, _, _) = next_call(&calls);
        load_snapshot(&panel, cx, snapshot_token, snapshot_json());
        load_history(&panel, cx, history_token);
        draw(cx);

        assert!(!cx.update(|_, cx| panel.read(cx).can_maintain(cx)));
        click(cx, "resource-process-int-43");
        click(cx, "resource-process-kill-43");
        assert!(calls.try_recv().is_err());
        assert!(cx.update(|_, cx| panel.read(cx).confirm_signal.is_none()));
        assert!(cx.debug_bounds("resource-process-kill-42").is_none());
    }

    #[gpui::test]
    fn sigkill_requires_the_confirmation_dialog_before_any_mock_rpc(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (dialog, ref mut cx) =
            cx.add_window_view(|window, cx| super::super::SettingsDialog::new(actions, window, cx));
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog
                    .scope
                    .update(cx, |scope_bar, cx| scope_bar.set_data(scope(), cx));
                dialog.open(window, cx);
            })
        });
        while calls.try_recv().is_ok() {}
        let panel = cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.open_diagnostics(Some("primary".to_owned()), window, cx);
                dialog.resource_monitor.clone()
            })
        });
        let pending_calls: Vec<_> = std::iter::from_fn(|| calls.try_recv().ok())
            .filter_map(|action| match action {
                Action::Call { token, call, .. } if model::owns(token) => Some((token, call)),
                _ => None,
            })
            .collect();
        let [
            (snapshot_token, Call::SubscribeResourceTelemetry),
            (history_token, Call::GetResourceTelemetryHistory),
        ] = pending_calls.as_slice()
        else {
            panic!("expected telemetry and history calls, got {pending_calls:?}");
        };
        load_snapshot(&panel, cx, *snapshot_token, snapshot_json());
        load_history(&panel, cx, *history_token);
        cx.simulate_resize(gpui::size(px(1500.), px(900.)));
        super::super::test_support::draw(cx);
        let target_y = cx
            .debug_bounds("resource-process-kill-43")
            .unwrap()
            .center()
            .y;
        let scroll_to_process = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                dialog.update(cx, |dialog, cx| {
                    dialog
                        .scroll
                        .set_offset(gpui::point(px(0.), px(400.) - target_y));
                    cx.notify();
                });
            });
            super::super::test_support::draw(cx);
        };
        scroll_to_process(cx);
        let table = cx.debug_bounds("resource-process-table").unwrap();
        cx.simulate_event(gpui::ScrollEvent {
            position: table.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(-400.), px(0.))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        scroll_to_process(cx);
        let kill = cx.debug_bounds("resource-process-kill-43").unwrap();
        let table = cx.debug_bounds("resource-process-table").unwrap();
        assert!(
            table.contains(&kill.center()),
            "scroll the process action into view"
        );
        click(cx, "resource-process-kill-43");
        assert!(cx.update(|_, cx| dialog.read(cx).is_open()));
        assert!(cx.update(|_, cx| panel.read(cx).confirm_signal.is_some()));
        assert!(calls.try_recv().is_err());
        super::super::test_support::draw(cx);
        let button = cx
            .debug_bounds("resource-monitor-signal-confirm-confirm")
            .unwrap();
        assert!(
            button.center().y > px(0.) && button.center().y < px(900.),
            "confirm button must stay in the Settings viewport: {button:?}"
        );
        let update_permission = |cx: &mut gpui::VisualTestContext, permission| {
            cx.update(|_, cx| {
                dialog.update(cx, |dialog, cx| {
                    dialog.scope.update(cx, |scope, cx| {
                        scope.set_environment_permission("primary", permission, cx);
                    });
                });
            });
            super::super::test_support::draw(cx);
        };
        update_permission(cx, diagnostics_permission());
        assert!(
            cx.debug_bounds("resource-monitor-signal-confirm-confirm")
                .is_none()
        );
        assert!(calls.try_recv().is_err());

        update_permission(cx, maintain_permission());
        super::super::test_support::click(cx, "resource-process-kill-43");
        click(cx, "resource-monitor-signal-confirm-confirm");

        let (_, call, payload) = next_call(&calls);
        assert_eq!(call, Call::SignalProcess);
        assert_eq!(
            payload,
            json!({"pid": 43, "startTimeMs": 1100, "signal": "SIGKILL"})
        );
    }
}

fn nonempty(message: String) -> String {
    if message.is_empty() {
        tr("The environment request failed.")
    } else {
        message
    }
}

fn success_color(theme: &Tokens) -> gpui::Hsla {
    if theme.dark {
        gpui::rgb(0x4ade80).into()
    } else {
        gpui::rgb(0x15803d).into()
    }
}

fn info_color(theme: &Tokens) -> gpui::Hsla {
    if theme.dark {
        gpui::rgb(0x60a5fa).into()
    } else {
        gpui::rgb(0x2563eb).into()
    }
}

fn status_color(status: &str, theme: &Tokens) -> gpui::Hsla {
    match status {
        "healthy" => success_color(theme),
        "starting" | "degraded" => warning(theme),
        "unavailable" | "stopped" => theme.destructive,
        _ => theme.muted_foreground,
    }
}

fn source_status_badge(
    label: &str,
    status: &str,
    presentation: Option<(&str, bool)>,
    cx: &App,
) -> AnyElement {
    let theme = Tokens::of(cx);
    let neutral = presentation.is_some_and(|(_, neutral)| neutral);
    let color = if neutral {
        theme.muted_foreground
    } else {
        status_color(status, &theme)
    };
    let status_label = presentation
        .map(|(label, _)| label)
        .unwrap_or(status)
        .to_uppercase();
    let mut badge = h_flex()
        .items_center()
        .gap_1()
        .rounded_full()
        .border_1()
        .border_color(color.opacity(0.3))
        .bg(color.opacity(0.08))
        .px_2()
        .py(px(3.))
        .text_size(px(9.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(div().size(px(5.)).rounded_full().bg(color));
    if !label.is_empty() {
        badge = badge.child(label.to_uppercase());
    }
    badge.child(status_label).into_any_element()
}

fn section_title(icon: Icons, title: &'static str, cx: &App) -> AnyElement {
    h_flex()
        .items_center()
        .gap_2()
        .child(
            Icon::new(icon)
                .size(px(14.))
                .text_color(Tokens::of(cx).muted_foreground),
        )
        .child(title)
        .into_any_element()
}

fn detail_row(label: &str, value: String, value_color: Option<gpui::Hsla>, cx: &App) -> AnyElement {
    let theme = Tokens::of(cx);
    h_flex()
        .items_center()
        .justify_between()
        .gap_4()
        .border_t_1()
        .border_color(theme.border.opacity(0.5))
        .py(px(8.))
        .child(
            div()
                .text_size(px(10.))
                .text_color(theme.muted_foreground.opacity(0.75))
                .child(tr(label)),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_right()
                .font_family("monospace")
                .text_size(px(10.))
                .text_color(value_color.unwrap_or(theme.foreground.opacity(0.85)))
                .child(value),
        )
        .into_any_element()
}

fn metric_pair(label: &str, value: String, cx: &App) -> AnyElement {
    let theme = Tokens::of(cx);
    v_flex()
        .min_w_0()
        .gap(px(2.))
        .child(
            div()
                .text_size(px(9.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground.opacity(0.5))
                .child(label.to_uppercase()),
        )
        .child(
            div()
                .truncate()
                .font_family("monospace")
                .text_xs()
                .text_color(theme.foreground.opacity(0.9))
                .child(value),
        )
        .into_any_element()
}

fn stat_card(
    icon: Icons,
    label: &'static str,
    value: String,
    detail: Option<String>,
    tone: Option<gpui::Hsla>,
    cx: &App,
) -> AnyElement {
    let theme = Tokens::of(cx);
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(6.))
        .p_4()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .text_size(px(9.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground.opacity(0.7))
                .child(
                    Icon::new(icon)
                        .size(px(12.))
                        .text_color(theme.muted_foreground),
                )
                .child(label.to_uppercase()),
        )
        .child(
            div()
                .truncate()
                .font_family("monospace")
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tone.unwrap_or(theme.foreground))
                .child(value),
        )
        .when_some(detail, |card, detail| {
            card.child(
                div()
                    .truncate()
                    .text_size(px(9.))
                    .text_color(theme.muted_foreground.opacity(0.6))
                    .child(detail),
            )
        })
        .into_any_element()
}

fn aggregate_card(
    label: &'static str,
    aggregate: &ResourceTelemetryAggregate,
    accent: gpui::Hsla,
    cx: &App,
) -> AnyElement {
    let theme = Tokens::of(cx);
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_3()
        .p_4()
        .child(
            div()
                .h(px(2.))
                .w_full()
                .rounded_full()
                .bg(accent.opacity(0.75)),
        )
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(9.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground.opacity(0.75))
                        .child(label.to_uppercase()),
                )
                .child(
                    div()
                        .rounded(px(4.))
                        .bg(theme.muted)
                        .px_1()
                        .py(px(2.))
                        .font_family("monospace")
                        .text_size(px(9.))
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} process{}",
                            aggregate.process_count,
                            if aggregate.process_count == 1 {
                                ""
                            } else {
                                "es"
                            }
                        )),
                ),
        )
        .child(
            h_flex()
                .gap_4()
                .child(metric_pair(
                    "CPU",
                    format!(
                        "{}%",
                        model::format_cpu_percent(aggregate.current_cpu_percent)
                    ),
                    cx,
                ))
                .child(metric_pair(
                    "Memory",
                    crate::clone_flow::format_bytes(aggregate.current_rss_bytes),
                    cx,
                )),
        )
        .child(
            h_flex()
                .gap_4()
                .child(metric_pair(
                    "Read",
                    model::format_rate(aggregate.io_read_bytes_per_second),
                    cx,
                ))
                .child(metric_pair(
                    "Write",
                    model::format_rate(aggregate.io_write_bytes_per_second),
                    cx,
                )),
        )
        .into_any_element()
}

fn table_header(widths: &[f32], labels: &[&str], cx: &App) -> AnyElement {
    let theme = Tokens::of(cx);
    h_flex()
        .w(px(widths.iter().sum()))
        .border_b_1()
        .border_color(theme.border.opacity(0.6))
        .children(labels.iter().zip(widths).map(|(label, width)| {
            div()
                .w(px(*width))
                .flex_shrink_0()
                .min_w_0()
                .px_4()
                .py(px(9.))
                .text_size(px(9.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground.opacity(0.65))
                .child(label.to_uppercase())
                .into_any_element()
        }))
        .into_any_element()
}

fn table_cell(width: f32, content: AnyElement, right: bool) -> AnyElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .min_w_0()
        .px_4()
        .py(px(9.))
        .text_xs()
        .when(right, |cell| cell.text_right())
        .child(content)
        .into_any_element()
}

fn table_row(widths: &[f32], cells: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = Tokens::of(cx);
    h_flex()
        .w(px(widths.iter().sum()))
        .items_center()
        .border_b_1()
        .border_color(theme.border.opacity(0.45))
        .hover(|style| style.bg(theme.muted.opacity(0.2)))
        .children(cells)
        .into_any_element()
}

fn text_cell(text: impl Into<String>, cx: &App) -> AnyElement {
    div()
        .truncate()
        .text_color(Tokens::of(cx).foreground)
        .child(text.into())
        .into_any_element()
}

fn mono_text(text: impl Into<String>, color: Option<gpui::Hsla>, cx: &App) -> AnyElement {
    div()
        .truncate()
        .font_family("monospace")
        .text_color(color.unwrap_or(Tokens::of(cx).foreground))
        .child(text.into())
        .into_any_element()
}
