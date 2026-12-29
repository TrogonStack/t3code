//! The Diagnostics subpage's Live Processes, Resource History and Trace
//! Diagnostics sections.
//!
//! The web keeps this route environment-scoped. This panel reads the same
//! diagnostics contracts, preflights `diagnostics:read` (and
//! `environment:maintain` for signals, `orchestration:operate` to open that
//! server's logs folder), and retains the last successful result while a
//! refresh is in flight.

use super::components::{group, note_row, section, section_with_action};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{Variant, icon_button, warning, xs_button};
use super::scope_pickers::ScopeBar;
use super::telemetry_export_panel::TelemetryExportPanel;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::details;
use crate::localization::settings_text as tr;
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_diagnostics::{
    self, ProcessDiagnostics, ProcessEntry, ProcessResourceHistory, ProcessSignal,
    ResourceHistoryProcess, ResourceHistoryWindow, SignalProcessResult, TraceDiagnostics,
};
use crate::settings_labs::{Scope, resolve};
use crate::status::CallEvent;
use crate::ui::add_to_machine::Notice;
use gpui::{ClipboardItem, ElementId, Entity, EventEmitter, Subscription};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
struct Request {
    token: u64,
    environment: String,
}

#[derive(Clone, Debug)]
struct ResourceRequest {
    token: u64,
    environment: String,
    window: ResourceHistoryWindow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LogsFolder {
    path: Option<String>,
    editors: Vec<String>,
}

#[derive(Clone, Debug)]
struct SignalRequest {
    token: u64,
    environment: String,
    pid: u64,
    signal: ProcessSignal,
}

#[derive(Clone, Debug)]
struct PendingSignal {
    environment: String,
    pid: u64,
    start_time_ms: u64,
    signal: ProcessSignal,
}

struct StatSpec {
    label: &'static str,
    value: String,
    tone: Option<gpui::Hsla>,
    tooltip: Option<String>,
}

const PROCESS_WIDTHS: [f32; 7] = [240., 80., 100., 300., 80., 100., 120.];
const RESOURCE_WIDTHS: [f32; 8] = [230., 95., 95., 95., 95., 95., 175., 100.];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    NoEnvironment,
    Disconnected,
    Checking,
    Denied,
    Allowed,
}

pub(super) struct DiagnosticsPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    active: bool,
    environment: Option<String>,
    loaded_environment: Option<String>,
    request: Option<Request>,
    data: Option<TraceDiagnostics>,
    data_environment: Option<String>,
    error: Option<String>,
    process_request: Option<Request>,
    process_data: Option<ProcessDiagnostics>,
    process_data_environment: Option<String>,
    process_error: Option<String>,
    loaded_processes: Option<String>,
    resource_request: Option<ResourceRequest>,
    resource_data: Option<ProcessResourceHistory>,
    resource_data_environment: Option<String>,
    resource_data_window_ms: Option<u64>,
    resource_error: Option<String>,
    loaded_resources: Option<(String, u64)>,
    resource_window: ResourceHistoryWindow,
    collapsed_processes: HashSet<u64>,
    pending_signal_confirmation: Option<PendingSignal>,
    signal_request: Option<SignalRequest>,
    logs_folders: HashMap<String, LogsFolder>,
    last_editor: Option<String>,
    open_request: Option<Request>,
    open_logs_error: Option<String>,
    expanded: HashSet<String>,
    telemetry_export: Entity<TelemetryExportPanel>,
    _subscription: Subscription,
}

impl EventEmitter<Notice> for DiagnosticsPanel {}

impl DiagnosticsPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&scope, |this, _, cx| this.scope_changed(cx));
        let telemetry_export =
            cx.new(|cx| TelemetryExportPanel::new(actions.clone(), scope.clone(), window, cx));
        Self {
            actions,
            scope,
            active: false,
            environment: None,
            loaded_environment: None,
            request: None,
            data: None,
            data_environment: None,
            error: None,
            process_request: None,
            process_data: None,
            process_data_environment: None,
            process_error: None,
            loaded_processes: None,
            resource_request: None,
            resource_data: None,
            resource_data_environment: None,
            resource_data_window_ms: None,
            resource_error: None,
            loaded_resources: None,
            resource_window: settings_diagnostics::DEFAULT_RESOURCE_HISTORY_WINDOW,
            collapsed_processes: HashSet::new(),
            pending_signal_confirmation: None,
            signal_request: None,
            logs_folders: HashMap::new(),
            last_editor: None,
            open_request: None,
            open_logs_error: None,
            expanded: HashSet::new(),
            telemetry_export,
            _subscription: subscription,
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.loaded_environment = None;
            self.loaded_processes = None;
            self.loaded_resources = None;
            self.sync(cx);
        } else {
            self.request = None;
            self.loaded_environment = None;
            self.process_request = None;
            self.loaded_processes = None;
            self.resource_request = None;
            self.loaded_resources = None;
            self.signal_request = None;
            self.pending_signal_confirmation = None;
            self.open_request = None;
            self.open_logs_error = None;
        }
        self.telemetry_export
            .update(cx, |panel, cx| panel.set_active(active, cx));
        cx.notify();
    }

    pub fn on_telemetry_export_call(
        &mut self,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.telemetry_export
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if self
            .request
            .as_ref()
            .is_some_and(|request| request.token == token)
        {
            let request = self.request.take().expect("request checked above");
            self.finish_trace(request, event, cx);
            return;
        }
        if self
            .process_request
            .as_ref()
            .is_some_and(|request| request.token == token)
        {
            let request = self.process_request.take().expect("request checked above");
            self.finish_processes(request, event, cx);
            return;
        }
        if self
            .resource_request
            .as_ref()
            .is_some_and(|request| request.token == token)
        {
            let request = self.resource_request.take().expect("request checked above");
            self.finish_resources(request, event, cx);
            return;
        }
        if self
            .signal_request
            .as_ref()
            .is_some_and(|request| request.token == token)
        {
            let request = self.signal_request.take().expect("request checked above");
            self.finish_signal(request, event, cx);
            return;
        }
        if self
            .open_request
            .as_ref()
            .is_some_and(|request| request.token == token)
        {
            let request = self.open_request.take().expect("request checked above");
            self.finish_open_logs(request, event, cx);
        }
    }

    fn accept_response(&self, environment: &str, cx: &App) -> bool {
        self.target_environment(cx).as_deref() == Some(environment)
            && self.access(cx) == Access::Allowed
    }

    fn finish_trace(&mut self, request: Request, event: CallEvent, cx: &mut Context<Self>) {
        if self.target_environment(cx).as_deref() != Some(request.environment.as_str())
            || self.access(cx) != Access::Allowed
        {
            self.sync(cx);
            cx.notify();
            return;
        }
        match event {
            CallEvent::Done(value) => match TraceDiagnostics::decode(&value) {
                Ok(data) => {
                    self.data = Some(data);
                    self.data_environment = Some(request.environment);
                    self.error = None;
                }
                Err(()) => {
                    self.error = Some("The diagnostics response could not be read.".to_owned());
                }
            },
            CallEvent::Failed(message) => {
                self.error = Some(if message.is_empty() {
                    tr("The environment request failed.")
                } else {
                    message
                });
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn finish_processes(&mut self, request: Request, event: CallEvent, cx: &mut Context<Self>) {
        if !self.accept_response(&request.environment, cx) {
            self.sync(cx);
            cx.notify();
            return;
        }
        match event {
            CallEvent::Done(value) => match ProcessDiagnostics::decode(&value) {
                Ok(data) => {
                    self.process_data = Some(data);
                    self.process_data_environment = Some(request.environment);
                    self.process_error = None;
                }
                Err(()) => {
                    self.process_error =
                        Some("The diagnostics response could not be read.".to_owned());
                }
            },
            CallEvent::Failed(message) => {
                self.process_error = Some(request_error(message));
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn finish_resources(
        &mut self,
        request: ResourceRequest,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) {
        if !self.accept_response(&request.environment, cx) || request.window != self.resource_window
        {
            self.sync(cx);
            cx.notify();
            return;
        }
        match event {
            CallEvent::Done(value) => match ProcessResourceHistory::decode(&value) {
                Ok(data) => {
                    self.resource_data_window_ms = Some(request.window.window_ms);
                    self.resource_data = Some(data);
                    self.resource_data_environment = Some(request.environment);
                    self.resource_error = None;
                }
                Err(()) => {
                    self.resource_error =
                        Some("The diagnostics response could not be read.".to_owned());
                }
            },
            CallEvent::Failed(message) => {
                self.resource_error = Some(request_error(message));
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn finish_signal(&mut self, request: SignalRequest, event: CallEvent, cx: &mut Context<Self>) {
        let allowed = self.target_environment(cx).as_deref() == Some(request.environment.as_str())
            && self.access(cx) == Access::Allowed
            && self.maintain_allowed(cx);
        if !allowed {
            self.sync(cx);
            cx.notify();
            return;
        }
        let signal = request.signal;
        match event {
            CallEvent::Done(value) => match SignalProcessResult::decode(&value) {
                Ok(result) => {
                    if !result.signaled {
                        self.refresh_processes(cx);
                        let message = result.message.as_deref();
                        if settings_diagnostics::is_stale_process_signal_message(message) {
                            self.emit_notice(
                                "Process already exited",
                                Some(
                                    tr("The process is not a child of the T3 Server. It might already have exited."),
                                ),
                                false,
                                cx,
                            );
                        } else {
                            self.emit_notice(
                                &format!("Could not send {}", signal.as_str()),
                                Some(result.message.unwrap_or_else(|| {
                                    format!("Failed to send {}.", signal.as_str())
                                })),
                                true,
                                cx,
                            );
                        }
                    } else {
                        self.refresh_processes(cx);
                    }
                }
                Err(()) => {
                    self.emit_notice(
                        &format!("Could not send {}", signal.as_str()),
                        Some("The signal response could not be read.".to_owned()),
                        true,
                        cx,
                    );
                }
            },
            CallEvent::Failed(message) => {
                self.emit_notice(
                    &format!("Could not send {}", signal.as_str()),
                    Some(request_error(message)),
                    true,
                    cx,
                );
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn emit_notice(
        &mut self,
        title: &str,
        description: Option<String>,
        error: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(Notice {
            title: title.to_owned(),
            description,
            error,
        });
    }

    fn scope_changed(&mut self, cx: &mut Context<Self>) {
        self.sync(cx);
        if self.active {
            cx.notify();
        }
    }

    fn sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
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

    fn maintain_allowed(&self, cx: &App) -> bool {
        let Some(environment) = self.environment.as_deref() else {
            return false;
        };
        let Some(environment) = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
        else {
            return false;
        };
        environment.connected
            && matches!(
                &environment.permission,
                PermissionState::Known(grants)
                    if grants.grants(ScopeRequirement::EnvironmentMaintain)
            )
    }

    pub fn set_logs_folder(
        &mut self,
        environment: String,
        path: Option<String>,
        editors: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let path = path.filter(|path| !path.is_empty());
        let next = LogsFolder { path, editors };
        if self.logs_folders.get(&environment) == Some(&next) {
            return;
        }
        self.logs_folders.insert(environment, next);
        cx.notify();
    }

    pub fn set_last_editor(&mut self, last_editor: Option<String>, cx: &mut Context<Self>) {
        if self.last_editor == last_editor {
            return;
        }
        self.last_editor = last_editor;
        cx.notify();
    }

    fn operate_allowed(&self, cx: &App) -> bool {
        let Some(environment) = self.environment.as_deref() else {
            return false;
        };
        let Some(environment) = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
        else {
            return false;
        };
        environment.connected
            && matches!(
                &environment.permission,
                PermissionState::Known(grants)
                    if grants.grants(ScopeRequirement::OrchestrationOperate)
            )
    }

    fn can_open_logs(&self, cx: &App) -> bool {
        self.access(cx) == Access::Allowed
            && self.operate_allowed(cx)
            && self.open_request.is_none()
            && self
                .environment
                .as_ref()
                .and_then(|environment| self.logs_folders.get(environment))
                .and_then(|folder| folder.path.as_ref())
                .is_some()
    }

    fn open_logs(&mut self, cx: &mut Context<Self>) {
        if !self.can_open_logs(cx) {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        if self.target_environment(cx).as_deref() != Some(environment.as_str()) {
            return;
        }
        let Some(folder) = self.logs_folders.get(&environment).cloned() else {
            return;
        };
        let Some(path) = folder.path else {
            return;
        };
        // The server that owns these logs opens them. Sending another machine's
        // path to the attached server would open it on the wrong host.
        let installed = details::installed_editors(&folder.editors);
        let Some(editor) = details::preferred_editor(self.last_editor.as_deref(), &installed)
        else {
            self.open_logs_error = Some(tr("Unable to open logs folder."));
            cx.notify();
            return;
        };
        let Some(sender) = self.sender(&environment) else {
            self.open_logs_error = Some(tr("Unable to open logs folder."));
            cx.notify();
            return;
        };
        self.open_logs_error = None;
        let token = settings_diagnostics::next_token();
        let sent = sender.try_send(Action::OpenInEditor {
            cwd: path,
            editor: editor.to_owned(),
            token: Some(token),
        });
        if sent.is_ok() {
            self.open_request = Some(Request { token, environment });
        } else {
            self.open_logs_error = Some(tr("Unable to open logs folder."));
        }
        cx.notify();
    }

    fn finish_open_logs(&mut self, request: Request, event: CallEvent, cx: &mut Context<Self>) {
        let allowed = self.target_environment(cx).as_deref() == Some(request.environment.as_str())
            && self.access(cx) == Access::Allowed
            && self.operate_allowed(cx);
        if !allowed {
            cx.notify();
            return;
        }
        match event {
            CallEvent::Done(_) => self.open_logs_error = None,
            CallEvent::Failed(message) => {
                self.open_logs_error = Some(if message.is_empty() {
                    tr("Unable to open logs folder.")
                } else {
                    message
                });
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn clear_environment_data(&mut self) {
        self.request = None;
        self.loaded_environment = None;
        self.data = None;
        self.data_environment = None;
        self.error = None;
        self.expanded.clear();
        self.process_request = None;
        self.loaded_processes = None;
        self.process_data = None;
        self.process_data_environment = None;
        self.process_error = None;
        self.resource_request = None;
        self.loaded_resources = None;
        self.resource_data = None;
        self.resource_data_environment = None;
        self.resource_data_window_ms = None;
        self.resource_error = None;
        self.collapsed_processes.clear();
        self.signal_request = None;
        self.pending_signal_confirmation = None;
        self.open_request = None;
        self.open_logs_error = None;
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let target = self.target_environment(cx);
        if target != self.environment
            || (self.data_environment.is_some() && self.data_environment != target)
            || (self.process_data_environment.is_some() && self.process_data_environment != target)
            || (self.resource_data_environment.is_some()
                && self.resource_data_environment != target)
        {
            self.environment = target.clone();
            self.clear_environment_data();
        }
        if self.access(cx) != Access::Allowed {
            self.clear_environment_data();
            return;
        }
        if !self.maintain_allowed(cx) {
            self.signal_request = None;
            self.pending_signal_confirmation = None;
        }
        if !self.operate_allowed(cx) {
            self.open_request = None;
        }
        if self.active
            && let Some(environment) = target
        {
            if self.loaded_environment.as_deref() != Some(environment.as_str()) {
                self.start_request(environment.clone(), cx);
            }
            if self.loaded_processes.as_deref() != Some(environment.as_str()) {
                self.start_processes(environment.clone(), cx);
            }
            let resource_loaded =
                self.loaded_resources
                    .as_ref()
                    .is_some_and(|(loaded_environment, window_ms)| {
                        loaded_environment == &environment
                            && *window_ms == self.resource_window.window_ms
                    });
            if !resource_loaded {
                self.start_resources(environment, cx);
            }
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.request.is_some() || self.access(cx) != Access::Allowed {
            return;
        }
        self.loaded_environment = None;
        self.sync(cx);
    }

    fn refresh_processes(&mut self, cx: &mut Context<Self>) {
        if self.process_request.is_some() || self.access(cx) != Access::Allowed {
            return;
        }
        self.loaded_processes = None;
        self.sync(cx);
    }

    fn refresh_resources(&mut self, cx: &mut Context<Self>) {
        if self.resource_request.is_some() || self.access(cx) != Access::Allowed {
            return;
        }
        self.loaded_resources = None;
        self.sync(cx);
    }

    fn select_resource_window(&mut self, window_ms: u64, cx: &mut Context<Self>) {
        let window = settings_diagnostics::resource_history_window(window_ms);
        if window == self.resource_window {
            return;
        }
        self.resource_window = window;
        self.resource_request = None;
        self.resource_data = None;
        self.resource_data_environment = None;
        self.resource_data_window_ms = None;
        self.resource_error = None;
        self.loaded_resources = None;
        self.sync(cx);
        cx.notify();
    }

    fn toggle_process(&mut self, pid: u64) {
        if !self.collapsed_processes.remove(&pid) {
            self.collapsed_processes.insert(pid);
        }
    }

    fn start_request(&mut self, environment: String, cx: &mut Context<Self>) {
        self.loaded_environment = Some(environment.clone());
        self.error = None;
        let Some(sender) = self.sender(&environment) else {
            self.error = Some(tr("This environment is not connected."));
            cx.notify();
            return;
        };
        let token = settings_diagnostics::next_token();
        let action = Action::Call {
            token,
            call: Call::GetTraceDiagnostics,
            payload: json!({}),
        };
        if sender.try_send(action).is_ok() {
            self.request = Some(Request { token, environment });
        } else {
            self.error = Some("The diagnostics request could not be started.".to_owned());
        }
        cx.notify();
    }

    fn start_processes(&mut self, environment: String, cx: &mut Context<Self>) {
        self.loaded_processes = Some(environment.clone());
        self.process_error = None;
        let Some(sender) = self.sender(&environment) else {
            self.process_error = Some(tr("This environment is not connected."));
            cx.notify();
            return;
        };
        let token = settings_diagnostics::next_token();
        let action = Action::Call {
            token,
            call: Call::GetProcessDiagnostics,
            payload: json!({}),
        };
        if sender.try_send(action).is_ok() {
            self.process_request = Some(Request { token, environment });
        } else {
            self.process_error = Some("The diagnostics request could not be started.".to_owned());
        }
        cx.notify();
    }

    fn start_resources(&mut self, environment: String, cx: &mut Context<Self>) {
        let window = self.resource_window;
        self.loaded_resources = Some((environment.clone(), window.window_ms));
        self.resource_error = None;
        let Some(sender) = self.sender(&environment) else {
            self.resource_error = Some(tr("This environment is not connected."));
            cx.notify();
            return;
        };
        let token = settings_diagnostics::next_token();
        let action = Action::Call {
            token,
            call: Call::GetProcessResourceHistory,
            payload: json!({
                "windowMs": window.window_ms,
                "bucketMs": window.bucket_ms,
            }),
        };
        if sender.try_send(action).is_ok() {
            self.resource_request = Some(ResourceRequest {
                token,
                environment,
                window,
            });
        } else {
            self.resource_error = Some("The diagnostics request could not be started.".to_owned());
        }
        cx.notify();
    }

    fn begin_signal(&mut self, pid: u64, signal: ProcessSignal, cx: &mut Context<Self>) {
        let Some(environment) = self.environment.clone() else {
            return;
        };
        if self.target_environment(cx).as_deref() != Some(environment.as_str())
            || self.access(cx) != Access::Allowed
            || !self.maintain_allowed(cx)
            || self.signal_request.is_some()
        {
            return;
        }
        let Some(process) = self
            .current_process_data()
            .and_then(|data| data.processes.iter().find(|process| process.pid == pid))
        else {
            return;
        };
        let pending = PendingSignal {
            environment,
            pid,
            start_time_ms: process.start_time_ms,
            signal,
        };
        if signal == ProcessSignal::Kill {
            self.pending_signal_confirmation = Some(pending);
            cx.notify();
            return;
        }
        self.send_signal(pending, cx);
    }

    fn send_signal(&mut self, pending: PendingSignal, cx: &mut Context<Self>) {
        if self.target_environment(cx).as_deref() != Some(pending.environment.as_str())
            || self.access(cx) != Access::Allowed
            || !self.maintain_allowed(cx)
        {
            self.pending_signal_confirmation = None;
            cx.notify();
            return;
        }
        let Some(sender) = self.sender(&pending.environment) else {
            self.pending_signal_confirmation = None;
            self.emit_notice(
                &format!("Could not send {}", pending.signal.as_str()),
                Some(tr("This environment is not connected.")),
                true,
                cx,
            );
            cx.notify();
            return;
        };
        let token = settings_diagnostics::next_token();
        let action = Action::Call {
            token,
            call: Call::SignalProcess,
            payload: json!({
                "pid": pending.pid,
                "startTimeMs": pending.start_time_ms,
                "signal": pending.signal.as_str(),
            }),
        };
        if sender.try_send(action).is_ok() {
            self.signal_request = Some(SignalRequest {
                token,
                environment: pending.environment.clone(),
                pid: pending.pid,
                signal: pending.signal,
            });
            self.pending_signal_confirmation = None;
        } else {
            self.pending_signal_confirmation = None;
            self.emit_notice(
                &format!("Could not send {}", pending.signal.as_str()),
                Some("The signal request could not be started.".to_owned()),
                true,
                cx,
            );
        }
        cx.notify();
    }

    fn confirm_pending_signal(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_signal_confirmation.clone() {
            self.send_signal(pending, cx);
        }
    }

    fn cancel_pending_signal(&mut self, cx: &mut Context<Self>) {
        self.pending_signal_confirmation = None;
        cx.notify();
    }

    fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_millis() as i64)
    }

    fn initial_loading(&self) -> bool {
        self.request.is_some() && self.data.is_none()
    }

    fn loading(&self) -> bool {
        self.request.is_some()
    }

    fn process_loading(&self) -> bool {
        self.process_request.is_some()
    }

    fn resource_loading(&self) -> bool {
        self.resource_request.is_some()
    }

    fn current_data(&self) -> Option<&TraceDiagnostics> {
        self.data
            .as_ref()
            .filter(|_| self.data_environment == self.environment)
    }

    fn current_process_data(&self) -> Option<&ProcessDiagnostics> {
        self.process_data
            .as_ref()
            .filter(|_| self.process_data_environment == self.environment)
    }

    fn current_resource_data(&self) -> Option<&ProcessResourceHistory> {
        self.resource_data.as_ref().filter(|_| {
            self.resource_data_environment == self.environment
                && self.resource_data_window_ms == Some(self.resource_window.window_ms)
        })
    }

    fn header_action(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let loading = self.loading();
        let checked = settings_diagnostics::checked_label(
            self.current_data().map(|data| data.read_at.as_str()),
            Self::now_ms(),
        );
        let refresh = icon_button(
            "diagnostics-refresh-trace",
            Variant::GhostMuted,
            !loading,
            cx,
        )
        .debug_selector(|| "diagnostics-refresh-trace".to_owned())
        .tooltip(tooltip(tr("Refresh trace diagnostics")))
        .child(Icon::new(Icons::RefreshCw).size(px(14.)));
        let refresh = if loading {
            refresh
        } else {
            let refresh_view = view.clone();
            refresh.on_click(move |_, _, cx| {
                refresh_view.update(cx, |this, cx| this.refresh(cx));
            })
        };
        let can_open = self.can_open_logs(cx);
        let open = icon_button("diagnostics-open-logs", Variant::GhostMuted, can_open, cx)
            .debug_selector(|| "diagnostics-open-logs".to_owned())
            .tooltip(tooltip(tr("Open logs folder")))
            .child(Icon::new(Icons::FolderOpen).size(px(14.)));
        let open = if can_open {
            open.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.open_logs(cx));
            })
        } else {
            open
        };
        h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground.opacity(0.6))
                    .child(checked),
            )
            .child(open)
            .child(refresh)
            .into_any_element()
    }

    fn stat_grid(&self, id_prefix: &'static str, specs: Vec<StatSpec>, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let mut cells = Vec::new();
        for (index, spec) in specs.into_iter().enumerate() {
            let StatSpec {
                label,
                value,
                tone,
                tooltip: tip,
            } = spec;
            let mut label_row = h_flex()
                .min_w_0()
                .items_center()
                .gap_1()
                .text_size(px(10.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground.opacity(0.7))
                .child(div().truncate().child(label));
            if let Some(tip) = tip {
                label_row = label_row.child(
                    div()
                        .id(ElementId::from(format!("{id_prefix}-stat-tip-{index}")))
                        .flex_shrink_0()
                        .child(Icon::new(Icons::Info).size(px(11.)))
                        .tooltip(tooltip(tip)),
                );
            }
            let value = div()
                .mt_1()
                .truncate()
                .font_family("monospace")
                .text_size(px(18.))
                .line_height(px(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tone.unwrap_or(theme.foreground))
                .child(value);
            let cell = div()
                .flex_1()
                .min_w_0()
                .px_4()
                .py_3()
                .when(index > 0, |cell| {
                    cell.border_l_1().border_color(theme.border.opacity(0.6))
                })
                .child(label_row)
                .child(value);
            cells.push(cell.into_any_element());
        }
        h_flex().w_full().children(cells).into_any_element()
    }

    fn stats(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let data = self.current_data();
        let count = |value: Option<u64>| {
            value
                .map(crate::diff::format_count)
                .unwrap_or_else(|| "...".to_owned())
        };
        self.stat_grid(
            "diagnostics-trace",
            vec![
                StatSpec {
                    label: "Spans",
                    value: count(data.map(|data| data.record_count)),
                    tone: None,
                    tooltip: None,
                },
                StatSpec {
                    label: "Failures",
                    value: count(data.map(|data| data.failure_count)),
                    tone: data
                        .filter(|data| data.failure_count > 0)
                        .map(|_| theme.destructive),
                    tooltip: None,
                },
                StatSpec {
                    label: "Slow Spans",
                    value: count(data.map(|data| data.slow_span_count)),
                    tone: data
                        .filter(|data| data.slow_span_count > 0)
                        .map(|_| warning(&theme)),
                    tooltip: data.map(|data| {
                        format!(
                            "Spans with a duration of {} or longer.",
                            settings_diagnostics::format_duration(
                                data.slow_span_threshold_ms as f64
                            )
                        )
                    }),
                },
                StatSpec {
                    label: "Parse Errors",
                    value: count(data.map(|data| data.parse_error_count)),
                    tone: data
                        .filter(|data| data.parse_error_count > 0)
                        .map(|_| warning(&theme)),
                    tooltip: None,
                },
            ],
            cx,
        )
    }

    fn error_element(&self, cx: &App) -> Option<AnyElement> {
        let theme = Tokens::of(cx);
        let mut rows = Vec::new();
        if let Some(error) = &self.open_logs_error {
            rows.push(error_row(error.clone(), theme.destructive));
        }
        if let Some(error) = &self.error {
            rows.push(error_row(error.clone(), theme.destructive));
        }
        if let Some(error) = self.current_data().and_then(|data| data.error.as_ref()) {
            let partial = self
                .current_data()
                .and_then(|data| data.partial_failure)
                .unwrap_or(false);
            let message = if partial {
                format!(
                    "Some trace files could not be read, so diagnostics may be incomplete. {}",
                    error.message
                )
            } else {
                error.message.clone()
            };
            rows.push(error_row(
                message,
                if partial {
                    warning(&theme)
                } else {
                    theme.destructive
                },
            ));
        }
        if rows.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .w_full()
                .gap_2()
                .border_t_1()
                .border_color(theme.border.opacity(0.6))
                .px_4()
                .py_3()
                .children(rows)
                .into_any_element(),
        )
    }

    fn trace_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let stats = self.stats(cx);
        let mut content = vec![stats];
        if let Some(error) = self.error_element(cx) {
            content.push(error);
        }
        section_with_action(
            tr("Trace Diagnostics"),
            Some(self.header_action(cx)),
            group(content, cx),
        )
        .into_any_element()
    }

    fn expandable_text(
        &mut self,
        key: String,
        text: &str,
        expand_label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let can_expand = text.chars().count() > 180 || text.contains('\n');
        let expanded = self.expanded.contains(&key);
        let mut rendered = div()
            .min_w_0()
            .text_xs()
            .line_height(px(18.))
            .text_color(theme.muted_foreground)
            .child(text.to_owned());
        if can_expand && !expanded {
            rendered = rendered.line_clamp(2);
        }
        if !can_expand {
            return rendered.into_any_element();
        }
        let toggle_key = key.clone();
        let selector = key.clone();
        let toggle = div()
            .id(ElementId::from(key))
            .debug_selector(move || selector.clone())
            .mt_1()
            .cursor_pointer()
            .text_xs()
            .text_color(theme.muted_foreground)
            .hover(|style| style.text_color(theme.foreground))
            .child(tr(if expanded { "Show less" } else { expand_label }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_expanded(&toggle_key);
                cx.notify();
            }));
        v_flex()
            .min_w_0()
            .child(rendered)
            .child(toggle)
            .into_any_element()
    }

    fn toggle_expanded(&mut self, key: &str) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_owned());
        }
    }

    fn trace_cell(
        &self,
        trace_id: &str,
        kind: &'static str,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let trace = trace_id.to_owned();
        let environment = self.environment.clone();
        let id = format!("diagnostics-copy-{kind}-trace-{index}");
        let short = settings_diagnostics::shorten_trace_id(trace_id);
        let copy = icon_button(id.clone(), Variant::GhostMuted, true, cx)
            .size(px(20.))
            .debug_selector(move || id.clone())
            .tooltip(tooltip(tr("Copy full trace ID")))
            .child(Icon::new(Icons::Copy).size(px(12.)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.access(cx) != Access::Allowed || this.target_environment(cx) != environment
                {
                    return;
                }
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    ClipboardItem::new_string(trace.clone()),
                );
                cx.emit(Notice {
                    title: tr("Copied trace ID"),
                    description: None,
                    error: false,
                });
            }));
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id(format!("diagnostics-{kind}-trace-id-{index}"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family("monospace")
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child(short)
                    .tooltip(tooltip(trace_id.to_owned())),
            )
            .child(copy)
            .into_any_element()
    }

    fn latest_failures(
        &mut self,
        data: Option<&TraceDiagnostics>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = data
            .map(|data| {
                data.latest_failures
                    .iter()
                    .map(|failure| {
                        let key = format!("latest:{}:{}", failure.trace_id, failure.span_id);
                        let cause =
                            self.expandable_text(key, &failure.cause, "Show full error", cx);
                        table_row(
                            &[220., 300., 100., 100.],
                            vec![
                                table_cell(220., name_cell(&failure.name, cx), cx),
                                table_cell(300., cause, cx),
                                table_cell(
                                    100.,
                                    mono_cell(settings_diagnostics::format_duration(
                                        failure.duration_ms,
                                    )),
                                    cx,
                                ),
                                table_cell(
                                    100.,
                                    muted_mono_cell(relative_time(&failure.ended_at), cx),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Latest Failures",
            "diagnostics-latest-failures",
            &["Span", "Cause", "Duration", "Ended"],
            &[220., 300., 100., 100.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading failures...",
                "No failed spans found.",
            ),
            cx,
        )
    }

    fn common_failures(
        &mut self,
        data: Option<&TraceDiagnostics>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = data
            .map(|data| {
                data.common_failures
                    .iter()
                    .map(|failure| {
                        let key = format!(
                            "common:{}:{}:{}",
                            failure.name, failure.trace_id, failure.span_id
                        );
                        let cause =
                            self.expandable_text(key, &failure.cause, "Show full error", cx);
                        table_row(
                            &[220., 70., 340., 130.],
                            vec![
                                table_cell(220., name_cell(&failure.name, cx), cx),
                                table_cell(
                                    70.,
                                    mono_cell(crate::diff::format_count(failure.count)),
                                    cx,
                                ),
                                table_cell(340., cause, cx),
                                table_cell(
                                    130.,
                                    muted_mono_cell(relative_time(&failure.last_seen_at), cx),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Most Common Failures",
            "diagnostics-common-failures",
            &["Span", "Count", "Cause", "Last Seen"],
            &[220., 70., 340., 130.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading failure groups...",
                "No repeated failures found.",
            ),
            cx,
        )
    }

    fn slowest_spans(&self, data: Option<&TraceDiagnostics>, cx: &mut Context<Self>) -> AnyElement {
        let rows = data
            .map(|data| {
                data.slowest_spans
                    .iter()
                    .enumerate()
                    .map(|(index, span)| {
                        table_row(
                            &[360., 120., 140., 280.],
                            vec![
                                table_cell(360., name_cell(&span.name, cx), cx),
                                table_cell(
                                    120.,
                                    mono_cell(settings_diagnostics::format_duration(
                                        span.duration_ms,
                                    )),
                                    cx,
                                ),
                                table_cell(
                                    140.,
                                    muted_mono_cell(relative_time(&span.ended_at), cx),
                                    cx,
                                ),
                                table_cell(
                                    280.,
                                    self.trace_cell(&span.trace_id, "slowest", index, cx),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Slowest Spans",
            "diagnostics-slowest-spans",
            &["Span", "Duration", "Ended", "Trace"],
            &[360., 120., 140., 280.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading slow spans...",
                "No spans found.",
            ),
            cx,
        )
    }

    fn span_logs(&mut self, data: Option<&TraceDiagnostics>, cx: &mut Context<Self>) -> AnyElement {
        let rows = data
            .map(|data| {
                data.latest_warning_and_error_logs
                    .iter()
                    .enumerate()
                    .map(|(index, event)| {
                        let key = format!(
                            "log:{}:{}:{}:{index}",
                            event.trace_id, event.span_id, event.seen_at
                        );
                        let message =
                            self.expandable_text(key, &event.message, "Show full message", cx);
                        table_row(
                            &[130., 90., 200., 280., 220.],
                            vec![
                                table_cell(
                                    130.,
                                    muted_mono_cell(relative_time(&event.seen_at), cx),
                                    cx,
                                ),
                                table_cell(90., level_cell(&event.level, cx), cx),
                                table_cell(200., name_cell(&event.span_name, cx), cx),
                                table_cell(280., message, cx),
                                table_cell(
                                    220.,
                                    self.trace_cell(&event.trace_id, "log", index, cx),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Span Logs",
            "diagnostics-span-logs",
            &["Time", "Level", "Span", "Message", "Trace"],
            &[130., 90., 200., 280., 220.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading recent logs...",
                "No warnings or errors found.",
            ),
            cx,
        )
    }

    fn top_spans(&self, data: Option<&TraceDiagnostics>, cx: &mut Context<Self>) -> AnyElement {
        let rows = data
            .map(|data| {
                data.top_spans_by_count
                    .iter()
                    .map(|span| {
                        table_row(
                            &[365., 99., 99., 99., 98.],
                            vec![
                                table_cell(365., name_cell(&span.name, cx), cx),
                                table_cell(
                                    99.,
                                    mono_cell(crate::diff::format_count(span.count)),
                                    cx,
                                ),
                                table_cell(
                                    99.,
                                    mono_cell(crate::diff::format_count(span.failure_count)),
                                    cx,
                                ),
                                table_cell(
                                    99.,
                                    mono_cell(settings_diagnostics::format_duration(
                                        span.average_duration_ms,
                                    )),
                                    cx,
                                ),
                                table_cell(
                                    98.,
                                    mono_cell(settings_diagnostics::format_duration(
                                        span.max_duration_ms,
                                    )),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Top Span Names",
            "diagnostics-top-spans",
            &["Span", "Count", "Failures", "Average", "Max"],
            &[365., 99., 99., 99., 98.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading span names...",
                "No spans found.",
            ),
            cx,
        )
    }

    fn process_stats(&self, cx: &mut Context<Self>) -> AnyElement {
        let data = self.current_process_data();
        let count = |value: Option<u64>| {
            value
                .map(crate::diff::format_count)
                .unwrap_or_else(|| "...".to_owned())
        };
        let value = |value: Option<String>| value.unwrap_or_else(|| "...".to_owned());
        self.stat_grid(
            "diagnostics-processes",
            vec![
                StatSpec {
                    label: "Child Processes",
                    value: count(data.map(|data| data.process_count)),
                    tone: None,
                    tooltip: None,
                },
                StatSpec {
                    label: "CPU",
                    value: value(data.map(|data| {
                        format!(
                            "{}%",
                            settings_diagnostics::format_cpu_percent(data.total_cpu_percent)
                        )
                    })),
                    tone: None,
                    tooltip: Some(
                        tr("Total CPU across live child processes of the current server process. The desktop shell and other parent processes are not included."),
                    ),
                },
                StatSpec {
                    label: "Memory",
                    value: value(
                        data.map(|data| settings_diagnostics::format_bytes(data.total_rss_bytes)),
                    ),
                    tone: None,
                    tooltip: Some(
                        tr("Total resident memory across live child processes of the current server process. The desktop shell and other parent processes are not included."),
                    ),
                },
                StatSpec {
                    label: "Server PID",
                    value: data
                        .map(|data| data.server_pid.to_string())
                        .unwrap_or_else(|| "...".to_owned()),
                    tone: None,
                    tooltip: None,
                },
            ],
            cx,
        )
    }

    fn process_errors(&self, cx: &App) -> Option<AnyElement> {
        let theme = Tokens::of(cx);
        let mut rows = Vec::new();
        if let Some(error) = self
            .current_process_data()
            .and_then(|data| data.error.as_ref())
        {
            rows.push(error_row(error.message.clone(), theme.destructive));
        }
        if let Some(error) = &self.process_error {
            rows.push(error_row(error.clone(), theme.destructive));
        }
        error_block(rows, cx)
    }

    fn process_header_action(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let loading = self.process_loading();
        let checked = settings_diagnostics::checked_label(
            self.current_process_data()
                .map(|data| data.read_at.as_str()),
            Self::now_ms(),
        );
        let refresh = icon_button(
            "diagnostics-refresh-processes",
            Variant::GhostMuted,
            !loading,
            cx,
        )
        .debug_selector(|| "diagnostics-refresh-processes".to_owned())
        .tooltip(tooltip(tr("Refresh process diagnostics")))
        .child(Icon::new(Icons::RefreshCw).size(px(14.)));
        let refresh = if loading {
            refresh
        } else {
            refresh.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.refresh_processes(cx));
            })
        };
        h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground.opacity(0.6))
                    .child(checked),
            )
            .child(refresh)
            .into_any_element()
    }

    fn visible_processes<'a>(&self, processes: &'a [ProcessEntry]) -> Vec<&'a ProcessEntry> {
        let mut visible = Vec::new();
        let mut hidden_child_depth = None;
        for process in processes {
            if let Some(depth) = hidden_child_depth {
                if process.depth > depth {
                    continue;
                }
                hidden_child_depth = None;
            }
            visible.push(process);
            if self.collapsed_processes.contains(&process.pid) {
                hidden_child_depth = Some(process.depth);
            }
        }
        visible
    }

    fn process_name_cell(&mut self, process: &ProcessEntry, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let has_children = !process.child_pids.is_empty();
        let collapsed = self.collapsed_processes.contains(&process.pid);
        let toggle = if has_children {
            let pid = process.pid;
            let id = format!("diagnostics-process-toggle-{pid}");
            icon_button(id.clone(), Variant::GhostMuted, true, cx)
                .size(px(20.))
                .debug_selector(move || id.clone())
                .tooltip(tooltip(if collapsed { "Expand" } else { "Collapse" }))
                .child(
                    Icon::new(if collapsed {
                        Icons::ChevronRight
                    } else {
                        Icons::ChevronDown
                    })
                    .size(px(12.)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_process(pid);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            div().w(px(20.)).h(px(20.)).into_any_element()
        };
        let name = settings_diagnostics::format_process_name(&process.command);
        h_flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .pl(px((process.depth.min(6) * 10) as f32))
            .child(toggle)
            .child(
                div()
                    .size(px(6.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(success_color(&theme)),
            )
            .child(
                div()
                    .id(format!("diagnostics-process-name-{}", process.pid))
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(name)
                    .tooltip(tooltip(process.command.clone())),
            )
            .into_any_element()
    }

    fn signal_button(
        &mut self,
        pid: u64,
        signal: ProcessSignal,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!(
            "diagnostics-process-{}-{pid}",
            signal.short().to_lowercase()
        );
        let button = xs_button(
            id.clone(),
            if signal == ProcessSignal::Kill {
                Variant::GhostDestructive
            } else {
                Variant::GhostMuted
            },
            enabled,
            cx,
        )
        .debug_selector(move || id.clone())
        .tooltip(tooltip(format!("Send {}", signal.as_str())))
        .child(signal.short());
        if enabled {
            button
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.begin_signal(pid, signal, cx);
                }))
                .into_any_element()
        } else {
            button.into_any_element()
        }
    }

    fn signal_actions(&mut self, process: &ProcessEntry, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.maintain_allowed(cx)
            && self
                .signal_request
                .as_ref()
                .is_none_or(|request| request.pid == process.pid);
        h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .gap_1()
            .child(self.signal_button(process.pid, ProcessSignal::Int, enabled, cx))
            .child(self.signal_button(process.pid, ProcessSignal::Kill, enabled, cx))
            .into_any_element()
    }

    fn process_row(&mut self, process: &ProcessEntry, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let name = self.process_name_cell(process, cx);
        let cpu = right_aligned(mono_cell(format!(
            "{}%",
            settings_diagnostics::format_cpu_percent(process.cpu_percent)
        )));
        let memory = right_aligned(mono_cell(settings_diagnostics::format_bytes(
            process.rss_bytes,
        )));
        let command = div()
            .id(format!("diagnostics-process-command-{}", process.pid))
            .min_w_0()
            .truncate()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(process.command.clone())
            .tooltip(tooltip(process.command.clone()))
            .into_any_element();
        let pid = right_aligned(muted_mono_cell(process.pid.to_string(), cx));
        let kind = div()
            .truncate()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(settings_diagnostics::process_type(
                &process.command,
                process.depth,
            ))
            .into_any_element();
        let signals = self.signal_actions(process, cx);
        table_row(
            &PROCESS_WIDTHS,
            vec![
                table_cell(PROCESS_WIDTHS[0], name, cx),
                table_cell(PROCESS_WIDTHS[1], cpu, cx),
                table_cell(PROCESS_WIDTHS[2], memory, cx),
                table_cell(PROCESS_WIDTHS[3], command, cx),
                table_cell(PROCESS_WIDTHS[4], pid, cx),
                table_cell(PROCESS_WIDTHS[5], kind, cx),
                table_cell(PROCESS_WIDTHS[6], signals, cx),
            ],
            cx,
        )
    }

    fn process_table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let data = self.current_process_data().cloned();
        let empty = if self.process_loading() && data.is_none() {
            "Loading live processes..."
        } else {
            "No live descendant processes found."
        };
        let rows = data
            .map(|data| {
                self.visible_processes(&data.processes)
                    .into_iter()
                    .map(|process| self.process_row(process, cx))
                    .collect()
            })
            .unwrap_or_default();
        table_block(
            "diagnostics-processes-table",
            &["Name", "CPU", "Memory", "Command", "PID", "Type", "Kill"],
            &PROCESS_WIDTHS,
            rows,
            empty.to_owned(),
            cx,
        )
    }

    fn live_processes_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let stats = self.process_stats(cx);
        let mut content = vec![stats];
        if let Some(errors) = self.process_errors(cx) {
            content.push(errors);
        }
        content.push(self.process_table(cx));
        section_with_action(
            tr("Live Processes"),
            Some(self.process_header_action(cx)),
            group(content, cx),
        )
        .into_any_element()
    }

    fn resource_stats(&self, cx: &mut Context<Self>) -> AnyElement {
        let data = self.current_resource_data();
        let count = |value: Option<u64>| {
            value
                .map(crate::diff::format_count)
                .unwrap_or_else(|| "...".to_owned())
        };
        let value = |value: Option<String>| value.unwrap_or_else(|| "...".to_owned());
        self.stat_grid(
            "diagnostics-resources",
            vec![
                StatSpec {
                    label: "CPU Time",
                    value: value(data.map(|data| {
                        settings_diagnostics::format_cpu_time(data.total_cpu_seconds_approx)
                    })),
                    tone: None,
                    tooltip: Some(
                        tr("Approximate active CPU time for the T3 server root process and its descendants during the selected window. It grows only while sampled processes use CPU and older samples leave as the window moves."),
                    ),
                },
                StatSpec {
                    label: "Samples",
                    value: count(data.map(|data| data.retained_sample_count)),
                    tone: None,
                    tooltip: Some(
                        tr("In-memory process samples retained by the server. The server samples only while diagnostics is open, and this resets when the server restarts."),
                    ),
                },
                StatSpec {
                    label: "Interval",
                    value: value(data.map(|data| {
                        if data.sample_interval_ms == 0 {
                            tr("On demand")
                        } else {
                            settings_diagnostics::format_duration(
                                data.sample_interval_ms as f64,
                            )
                        }
                    })),
                    tone: None,
                    tooltip: None,
                },
                StatSpec {
                    label: "Processes",
                    value: count(data.map(|data| data.top_processes.len() as u64)),
                    tone: None,
                    tooltip: None,
                },
            ],
            cx,
        )
    }

    fn resource_errors(&self, cx: &App) -> Option<AnyElement> {
        let theme = Tokens::of(cx);
        let mut rows = Vec::new();
        if let Some(error) = self
            .current_resource_data()
            .and_then(|data| data.error.as_ref())
        {
            rows.push(error_row(error.message.clone(), theme.destructive));
        }
        if let Some(error) = &self.resource_error {
            rows.push(error_row(error.clone(), theme.destructive));
        }
        error_block(rows, cx)
    }

    fn resource_period_selector(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let windows = settings_diagnostics::RESOURCE_HISTORY_WINDOWS;
        h_flex()
            .h(px(28.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.input)
            .overflow_hidden()
            .children(windows.iter().enumerate().map(|(index, window)| {
                let window = *window;
                let on = self.resource_window == window;
                let id = format!("diagnostics-resource-window-{}", window.window_ms);
                let view = view.clone();
                div()
                    .id(id.clone())
                    .debug_selector(move || id.clone())
                    .h_full()
                    .min_w(px(28.))
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(index + 1 < windows.len(), |item| {
                        item.border_r_1().border_color(theme.input)
                    })
                    .text_color(if on {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .when(on, |item| item.bg(theme.foreground.opacity(0.08)))
                    .child(settings_diagnostics::format_history_window_label(
                        window.window_ms,
                    ))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.select_resource_window(window.window_ms, cx)
                        });
                    })
            }))
            .into_any_element()
    }

    fn resource_header_action(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let loading = self.resource_loading();
        let checked = settings_diagnostics::checked_label(
            self.current_resource_data()
                .map(|data| data.read_at.as_str()),
            Self::now_ms(),
        );
        let selector = self.resource_period_selector(cx);
        let refresh = icon_button(
            "diagnostics-refresh-resources",
            Variant::GhostMuted,
            !loading,
            cx,
        )
        .debug_selector(|| "diagnostics-refresh-resources".to_owned())
        .tooltip(tooltip(tr("Refresh resource history")))
        .child(Icon::new(Icons::RefreshCw).size(px(14.)));
        let refresh = if loading {
            refresh
        } else {
            refresh.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.refresh_resources(cx));
            })
        };
        h_flex()
            .items_center()
            .gap_2()
            .child(selector)
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground.opacity(0.6))
                    .child(checked),
            )
            .child(refresh)
            .into_any_element()
    }

    fn resource_chart(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let data = self.current_resource_data();
        let buckets = data.map(|data| data.buckets.as_slice()).unwrap_or(&[]);
        let max_cpu = buckets
            .iter()
            .map(|bucket| bucket.max_cpu_percent)
            .fold(1.0_f64, f64::max);
        let bars: Vec<AnyElement> = buckets
            .iter()
            .enumerate()
            .map(|(index, bucket)| {
                let peak = ((bucket.max_cpu_percent / max_cpu) * 100.0).max(2.0);
                let average = ((bucket.avg_cpu_percent / max_cpu) * 100.0).max(2.0);
                let id = format!("diagnostics-resource-bucket-{index}");
                div()
                    .id(id.clone())
                    .debug_selector(move || id.clone())
                    .flex_1()
                    .min_w(px(1.))
                    .h_full()
                    .child(
                        div()
                            .relative()
                            .h_full()
                            .w_full()
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .right_0()
                                    .h(gpui::relative(peak as f32 / 100.))
                                    .bg(theme.foreground.opacity(0.15)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .right_0()
                                    .h(gpui::relative(average as f32 / 100.))
                                    .bg(theme.foreground.opacity(0.6)),
                            ),
                    )
                    .tooltip(tooltip(format!(
                        "Avg {}%, peak {}%",
                        settings_diagnostics::format_cpu_percent(bucket.avg_cpu_percent),
                        settings_diagnostics::format_cpu_percent(bucket.max_cpu_percent)
                    )))
                    .into_any_element()
            })
            .collect();
        div()
            .id("diagnostics-resource-chart")
            .debug_selector(|| "diagnostics-resource-chart".to_owned())
            .border_t_1()
            .border_color(theme.border.opacity(0.6))
            .px_4()
            .py_3()
            .child(
                h_flex()
                    .h(px(112.))
                    .items_end()
                    .gap_1()
                    .overflow_hidden()
                    .rounded(px(4.))
                    .bg(theme.muted.opacity(0.1))
                    .p_2()
                    .children(bars),
            )
            .into_any_element()
    }

    fn resource_name_cell(
        &self,
        process: &ResourceHistoryProcess,
        visual_depth: u64,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let name = settings_diagnostics::format_short_process_name(&process.command);
        h_flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .pl(px((visual_depth.min(6) * 10) as f32))
            .child(div().w(px(20.)).h(px(20.)).flex_shrink_0())
            .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(
                if process.is_server_root {
                    warning(&theme)
                } else {
                    success_color(&theme)
                },
            ))
            .child(
                div()
                    .id(format!("diagnostics-resource-process-name-{}", process.pid))
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(name)
                    .tooltip(tooltip(process.command.clone())),
            )
            .into_any_element()
    }

    fn resource_process_row(
        &mut self,
        process: &ResourceHistoryProcess,
        shallowest_child_depth: Option<u64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let visual_depth = if process.is_server_root || shallowest_child_depth.is_none() {
            0
        } else {
            process
                .depth
                .saturating_sub(shallowest_child_depth.unwrap_or(0))
                .saturating_add(1)
                .max(1)
        };
        let name = self.resource_name_cell(process, visual_depth, cx);
        let cpu_time = right_aligned(mono_cell(settings_diagnostics::format_cpu_time(
            process.cpu_seconds_approx,
        )));
        let current = right_aligned(mono_cell(format!(
            "{}%",
            settings_diagnostics::format_cpu_percent(process.current_cpu_percent)
        )));
        let average = right_aligned(mono_cell(format!(
            "{}%",
            settings_diagnostics::format_cpu_percent(process.avg_cpu_percent)
        )));
        let peak = right_aligned(mono_cell(format!(
            "{}%",
            settings_diagnostics::format_cpu_percent(process.max_cpu_percent)
        )));
        let memory = right_aligned(mono_cell(settings_diagnostics::format_bytes(
            process.max_rss_bytes,
        )));
        let command = div()
            .id(format!(
                "diagnostics-resource-process-command-{}",
                process.pid
            ))
            .min_w_0()
            .truncate()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(process.command.clone())
            .tooltip(tooltip(process.command.clone()))
            .into_any_element();
        let pid = right_aligned(muted_mono_cell(process.pid.to_string(), cx));
        table_row(
            &RESOURCE_WIDTHS,
            vec![
                table_cell(RESOURCE_WIDTHS[0], name, cx),
                table_cell(RESOURCE_WIDTHS[1], cpu_time, cx),
                table_cell(RESOURCE_WIDTHS[2], current, cx),
                table_cell(RESOURCE_WIDTHS[3], average, cx),
                table_cell(RESOURCE_WIDTHS[4], peak, cx),
                table_cell(RESOURCE_WIDTHS[5], memory, cx),
                table_cell(RESOURCE_WIDTHS[6], command, cx),
                table_cell(RESOURCE_WIDTHS[7], pid, cx),
            ],
            cx,
        )
    }

    fn resource_table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let data = self.current_resource_data().cloned();
        let empty = if self.resource_loading() && data.is_none() {
            "Collecting process resource samples..."
        } else {
            "No process resource samples found for this window."
        };
        let rows = data
            .map(|data| {
                let shallowest_child_depth = data
                    .top_processes
                    .iter()
                    .filter(|process| !process.is_server_root)
                    .map(|process| process.depth)
                    .min();
                data.top_processes
                    .iter()
                    .map(|process| self.resource_process_row(process, shallowest_child_depth, cx))
                    .collect()
            })
            .unwrap_or_default();
        table_block(
            "diagnostics-resource-history-table",
            &[
                "Process", "CPU Time", "Current", "Average", "Peak", "Max Mem", "Command", "PID",
            ],
            &RESOURCE_WIDTHS,
            rows,
            empty.to_owned(),
            cx,
        )
    }

    fn resource_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let stats = self.resource_stats(cx);
        let mut content = vec![stats];
        if let Some(errors) = self.resource_errors(cx) {
            content.push(errors);
        }
        content.push(self.resource_chart(cx));
        content.push(self.resource_table(cx));
        section_with_action(
            tr("Resource History"),
            Some(self.resource_header_action(cx)),
            group(content, cx),
        )
        .into_any_element()
    }

    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.active || self.access(cx) != Access::Allowed || !self.maintain_allowed(cx) {
            self.pending_signal_confirmation = None;
            return None;
        }
        let pending = self.pending_signal_confirmation.clone()?;
        let message = format!(
            "Send SIGKILL to process {}? This cannot be handled by the process.",
            pending.pid
        );
        let (confirm, dismiss) = (cx.entity(), cx.entity());
        Some(confirm_dialog(
            ConfirmSpec::from_message("diagnostics-signal-confirm", &message).destructive(),
            move |_, cx| confirm.update(cx, |this, cx| this.confirm_pending_signal(cx)),
            move |_, cx| dismiss.update(cx, |this, cx| this.cancel_pending_signal(cx)),
            window,
            cx,
        ))
    }

    fn diagnostic_sections(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut sections = vec![self.live_processes_section(cx), self.resource_section(cx)];
        sections.extend(self.trace_sections(cx));
        sections
    }

    fn trace_sections(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let data = self.current_data().cloned();
        let data = data.as_ref();
        vec![
            self.trace_section(cx),
            self.latest_failures(data, cx),
            self.common_failures(data, cx),
            self.slowest_spans(data, cx),
            self.span_logs(data, cx),
            self.top_spans(data, cx),
        ]
    }
}

impl Render for DiagnosticsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let access = self.access(cx);
        if access != Access::Allowed {
            let message = match access {
                Access::NoEnvironment => "Connect an environment to see diagnostics.",
                Access::Disconnected => "This environment is not connected.",
                Access::Checking => "Checking diagnostics access…",
                Access::Denied => "This connection does not have access to diagnostics and usage.",
                Access::Allowed => unreachable!(),
            };
            return v_flex()
                .w_full()
                .child(note_row(message, false, cx))
                .into_any_element();
        }
        v_flex()
            .w_full()
            .gap_8()
            .children(self.diagnostic_sections(cx))
            .child(self.telemetry_export.clone())
            .into_any_element()
    }
}

fn success_color(theme: &Tokens) -> gpui::Hsla {
    gpui::rgb(if theme.dark { 0x4ade80 } else { 0x16a34a }).into()
}

fn right_aligned(content: AnyElement) -> AnyElement {
    div()
        .w_full()
        .text_right()
        .child(content)
        .into_any_element()
}

fn request_error(message: String) -> String {
    if message.is_empty() {
        tr("The environment request failed.")
    } else {
        message
    }
}

fn error_block(rows: Vec<AnyElement>, cx: &App) -> Option<AnyElement> {
    if rows.is_empty() {
        return None;
    }
    let theme = Tokens::of(cx);
    Some(
        v_flex()
            .w_full()
            .gap_2()
            .border_t_1()
            .border_color(theme.border.opacity(0.6))
            .px_4()
            .py_3()
            .children(rows)
            .into_any_element(),
    )
}

fn relative_time(value: &str) -> String {
    crate::settings_scheduled_tasks::relative_label(Some(value), DiagnosticsPanel::now_ms())
}

fn empty_label(initial_loading: bool, loading: &'static str, empty: &'static str) -> String {
    if initial_loading {
        loading.to_owned()
    } else {
        empty.to_owned()
    }
}

fn name_cell(name: &str, cx: &App) -> AnyElement {
    div()
        .truncate()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tokens::of(cx).foreground)
        .child(name.to_owned())
        .into_any_element()
}

fn mono_cell(text: String) -> AnyElement {
    div()
        .font_family("monospace")
        .text_xs()
        .child(text)
        .into_any_element()
}

fn muted_mono_cell(text: String, cx: &App) -> AnyElement {
    div()
        .font_family("monospace")
        .text_xs()
        .text_color(Tokens::of(cx).muted_foreground)
        .child(text)
        .into_any_element()
}

fn level_cell(level: &str, cx: &App) -> AnyElement {
    let theme = Tokens::of(cx);
    div()
        .rounded(px(4.))
        .bg(theme.muted)
        .px(px(6.))
        .py(px(2.))
        .font_family("monospace")
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.foreground.opacity(0.8))
        .child(level.to_uppercase())
        .into_any_element()
}

fn table_cell(width: f32, content: AnyElement, _cx: &App) -> AnyElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .min_w_0()
        .px_4()
        .py_3()
        .text_xs()
        .child(content)
        .into_any_element()
}

fn table_row(widths: &[f32], cells: Vec<AnyElement>, cx: &App) -> AnyElement {
    debug_assert_eq!(widths.len(), cells.len());
    let theme = Tokens::of(cx);
    h_flex()
        .w(px(widths.iter().sum()))
        .items_start()
        .border_b_1()
        .border_color(theme.border.opacity(0.5))
        .hover(|style| style.bg(theme.muted.opacity(0.15)))
        .children(cells)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn table_section(
    title: &'static str,
    id: &'static str,
    headers: &[&str],
    widths: &[f32],
    rows: Vec<AnyElement>,
    empty: String,
    cx: &mut Context<DiagnosticsPanel>,
) -> AnyElement {
    let table = table_block(id, headers, widths, rows, empty, cx);
    section(tr(title), group(vec![table], cx)).into_any_element()
}

fn table_block(
    id: &'static str,
    headers: &[&str],
    widths: &[f32],
    rows: Vec<AnyElement>,
    empty: String,
    cx: &mut Context<DiagnosticsPanel>,
) -> AnyElement {
    let theme = Tokens::of(cx);
    let min_width = widths.iter().sum::<f32>();
    let header = h_flex()
        .w(px(min_width))
        .border_b_1()
        .border_color(theme.border.opacity(0.6))
        .children(headers.iter().zip(widths).map(|(header, width)| {
            div()
                .w(px(*width))
                .flex_shrink_0()
                .min_w_0()
                .px_4()
                .py(px(10.))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground.opacity(0.7))
                .child(tr(header).to_uppercase())
                .into_any_element()
        }));
    let body = if rows.is_empty() {
        div()
            .w(px(min_width))
            .child(note_row(empty, false, cx))
            .into_any_element()
    } else {
        v_flex().w(px(min_width)).children(rows).into_any_element()
    };
    let table = div()
        .id(ElementId::from(id))
        .debug_selector(move || id.to_owned())
        .w_full()
        .overflow_x_scroll()
        .child(v_flex().w(px(min_width)).child(header).child(body));
    table.into_any_element()
}

fn error_row(message: String, color: gpui::Hsla) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap_2()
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

    struct Host {
        panel: Entity<DiagnosticsPanel>,
    }

    impl gpui::Render for Host {
        fn render(
            &mut self,
            window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div().child(self.panel.clone()).children(overlay)
        }
    }

    fn permission(scopes: &[ScopeRequirement]) -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            scopes
                .iter()
                .map(|scope| scope.as_str().to_owned())
                .collect(),
        ))
    }

    fn environment(id: &str, permission: PermissionState) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission,
        }
    }

    fn scope(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn payload(count: u64) -> Value {
        json!({
            "traceFilePath": "/tmp/server.trace.ndjson",
            "scannedFilePaths": ["/tmp/server.trace.ndjson"],
            "readAt": "2026-05-05T10:00:00.000Z",
            "recordCount": count,
            "parseErrorCount": 0,
            "firstSpanAt": {"_tag": "None"},
            "lastSpanAt": {"_tag": "None"},
            "failureCount": 0,
            "interruptionCount": 0,
            "slowSpanThresholdMs": 1000,
            "slowSpanCount": 0,
            "logLevelCounts": {},
            "topSpansByCount": [],
            "slowestSpans": [],
            "commonFailures": [],
            "latestFailures": [],
            "latestWarningAndErrorLogs": [],
            "partialFailure": {"_tag": "None"},
            "error": {"_tag": "None"}
        })
    }

    fn rich_payload() -> Value {
        json!({
            "traceFilePath": "/tmp/server.trace.ndjson",
            "scannedFilePaths": ["/tmp/server.trace.ndjson"],
            "readAt": "2026-05-05T10:00:00.000Z",
            "recordCount": 4,
            "parseErrorCount": 1,
            "firstSpanAt": {"_tag": "None"},
            "lastSpanAt": {"_tag": "None"},
            "failureCount": 1,
            "interruptionCount": 0,
            "slowSpanThresholdMs": 1000,
            "slowSpanCount": 1,
            "logLevelCounts": {"Error": 1},
            "topSpansByCount": [{
                "name": "orchestration.dispatch",
                "count": 2,
                "failureCount": 1,
                "totalDurationMs": 1750.0,
                "averageDurationMs": 875.0,
                "maxDurationMs": 1500.0
            }],
            "slowestSpans": [{
                "name": "orchestration.dispatch",
                "durationMs": 1500.0,
                "endedAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789012345678901234567890123456789",
                "spanId": "span-a"
            }],
            "commonFailures": [{
                "name": "orchestration.dispatch",
                "cause": "Provider crashed",
                "count": 1,
                "lastSeenAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789012345678901234567890123456789",
                "spanId": "span-a"
            }],
            "latestFailures": [{
                "name": "orchestration.dispatch",
                "cause": "Provider crashed",
                "durationMs": 1500.0,
                "endedAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789012345678901234567890123456789",
                "spanId": "span-a"
            }],
            "latestWarningAndErrorLogs": [{
                "spanName": "orchestration.dispatch",
                "level": "Error",
                "message": "provider failed",
                "seenAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789012345678901234567890123456789",
                "spanId": "span-a"
            }],
            "partialFailure": {"_tag": "None"},
            "error": {"_tag": "None"}
        })
    }

    fn process_payload() -> Value {
        json!({
            "serverPid": 100,
            "readAt": "2026-05-05T10:00:00.000Z",
            "processCount": 2,
            "totalRssBytes": 3_000_000,
            "totalCpuPercent": 12.5,
            "processes": [{
                "pid": 101,
                "startTimeMs": 111,
                "ppid": 100,
                "pgid": {"_tag": "None"},
                "status": "Running",
                "cpuPercent": 10.0,
                "rssBytes": 1_000_000,
                "elapsed": "0:10",
                "command": "/usr/bin/codex --serve",
                "depth": 0,
                "childPids": [102]
            }, {
                "pid": 102,
                "startTimeMs": 222,
                "ppid": 101,
                "pgid": {"_tag": "None"},
                "status": "Sleeping",
                "cpuPercent": 2.5,
                "rssBytes": 2_000_000,
                "elapsed": "0:05",
                "command": "rg --files",
                "depth": 1,
                "childPids": []
            }],
            "error": {"_tag": "None"}
        })
    }

    fn resource_payload(window_ms: u64) -> Value {
        json!({
            "readAt": "2026-05-05T10:00:00.000Z",
            "windowMs": window_ms,
            "bucketMs": 60_000,
            "sampleIntervalMs": 1_000,
            "retainedSampleCount": 3,
            "totalCpuSecondsApprox": 4.5,
            "buckets": [{
                "startedAt": "2026-05-05T09:59:00.000Z",
                "endedAt": "2026-05-05T10:00:00.000Z",
                "avgCpuPercent": 1.5,
                "maxCpuPercent": 3.0,
                "maxRssBytes": 2_000_000,
                "maxProcessCount": 2
            }],
            "topProcesses": [{
                "processKey": "101:111",
                "pid": 101,
                "ppid": 100,
                "command": "/usr/bin/codex --serve",
                "depth": 0,
                "isServerRoot": true,
                "firstSeenAt": "2026-05-05T09:59:00.000Z",
                "lastSeenAt": "2026-05-05T10:00:00.000Z",
                "currentCpuPercent": 1.0,
                "avgCpuPercent": 1.5,
                "maxCpuPercent": 3.0,
                "cpuSecondsApprox": 4.5,
                "currentRssBytes": 1_000_000,
                "maxRssBytes": 2_000_000,
                "sampleCount": 3
            }],
            "error": {"_tag": "None"}
        })
    }

    fn panel(
        cx: &mut TestAppContext,
        data: ScopeData,
        search: ScopeSearch,
    ) -> (
        Entity<DiagnosticsPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar.set_search_for_test(search, cx);
                bar
            });
            DiagnosticsPanel::new(actions.clone(), scope, window, cx)
        });
        (panel, calls, cx)
    }

    fn host(
        cx: &mut TestAppContext,
        data: ScopeData,
        search: ScopeSearch,
    ) -> (
        Entity<DiagnosticsPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar.set_search_for_test(search, cx);
                bar
            });
            let panel = cx.new(|cx| DiagnosticsPanel::new(actions.clone(), scope, window, cx));
            Host { panel }
        });
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        (panel, calls, cx)
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call, Value) {
        match calls.try_recv().expect("diagnostics RPC") {
            Action::Call {
                token,
                call,
                payload,
            } => (token, call, payload),
            other => panic!("unexpected action: {other:?}"),
        }
    }

    fn take_call(calls: &async_channel::Receiver<Action>, wanted: Call) -> (u64, Value) {
        loop {
            let (token, call, payload) = next_call(calls);
            if call == wanted {
                return (token, payload);
            }
        }
    }

    fn initial_tokens(calls: &async_channel::Receiver<Action>) -> (u64, u64, u64) {
        let mut trace = None;
        let mut processes = None;
        let mut resources = None;
        for _ in 0..3 {
            let (token, call, payload) = next_call(calls);
            match call {
                Call::GetTraceDiagnostics => {
                    assert_eq!(payload, json!({}));
                    trace = Some(token);
                }
                Call::GetProcessDiagnostics => {
                    assert_eq!(payload, json!({}));
                    processes = Some(token);
                }
                Call::GetProcessResourceHistory => {
                    assert_eq!(payload, json!({"windowMs": 900_000, "bucketMs": 60_000}));
                    resources = Some(token);
                }
                other => panic!("unexpected initial call: {other:?}"),
            }
        }
        (
            trace.expect("trace request"),
            processes.expect("process request"),
            resources.expect("resource request"),
        )
    }

    #[gpui::test]
    fn reads_the_selected_environment_with_all_diagnostics_rpcs(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));

        let (trace, processes, resources) = initial_tokens(&calls);
        assert!(settings_diagnostics::owns(trace));
        assert!(settings_diagnostics::owns(processes));
        assert!(settings_diagnostics::owns(resources));
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn denied_diagnostics_access_never_sends_the_rpc(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));

        assert!(calls.try_recv().is_err());
        let (access, loading) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (panel.access(cx), panel.loading())
        });
        assert_eq!(access, Access::Denied);
        assert!(!loading);
    }

    #[gpui::test]
    fn drops_a_trace_response_after_access_is_revoked(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (token, _, _) = initial_tokens(&calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission(
                        "primary",
                        PermissionState::granted(ScopeRequirement::OrchestrationRead),
                        cx,
                    );
                });
                panel.on_call(token, CallEvent::Done(rich_payload()), cx);
                assert!(panel.current_data().is_none());
            });
        });
    }

    #[gpui::test]
    fn a_late_permission_grant_starts_the_read(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment("primary", PermissionState::Unknown)]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        assert!(calls.try_recv().is_err());
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).access(cx)),
            Access::Checking
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission(
                        "primary",
                        PermissionState::granted(ScopeRequirement::DiagnosticsRead),
                        cx,
                    );
                });
            });
        });

        let (trace, processes, resources) = initial_tokens(&calls);
        assert!(settings_diagnostics::owns(trace));
        assert!(settings_diagnostics::owns(processes));
        assert!(settings_diagnostics::owns(resources));
    }

    #[gpui::test]
    fn refresh_retains_the_last_success_until_the_new_result_arrives(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (first, _, _) = initial_tokens(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(first, CallEvent::Done(payload(42)), cx)
            })
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).data.as_ref().map(|data| data.record_count)),
            Some(42)
        );

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.refresh(cx)));
        let (second, _) = take_call(&calls, Call::GetTraceDiagnostics);
        let (retained, loading) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.data.as_ref().map(|data| data.record_count),
                panel.loading(),
            )
        });
        assert_eq!(retained, Some(42));
        assert!(loading);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(second, CallEvent::Done(payload(43)), cx)
            })
        });
        let (updated, loading) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.data.as_ref().map(|data| data.record_count),
                panel.loading(),
            )
        });
        assert_eq!(updated, Some(43));
        assert!(!loading);
    }

    #[gpui::test]
    fn renders_trace_tables_and_handles_copy_and_log_expansion(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (token, _, _) = initial_tokens(&calls);
        let mut payload = rich_payload();
        payload["latestWarningAndErrorLogs"][0]["message"] =
            json!("Provider failed\nFixture error details");
        cx.simulate_resize(gpui::size(px(1400.), px(1800.)));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(payload), cx)
            })
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();

        for id in [
            "diagnostics-latest-failures",
            "diagnostics-common-failures",
            "diagnostics-slowest-spans",
            "diagnostics-span-logs",
            "diagnostics-top-spans",
            "diagnostics-copy-slowest-trace-0",
            "diagnostics-copy-log-trace-0",
            "diagnostics-refresh-trace",
        ] {
            assert!(cx.debug_bounds(id).is_some(), "missing {id}");
        }

        let copy = cx
            .debug_bounds("diagnostics-copy-slowest-trace-0")
            .unwrap()
            .center();
        cx.simulate_click(copy, gpui::Modifiers::default());
        assert_eq!(
            cx.update(|_, cx| cx
                .read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text()))
                .as_deref(),
            Some("0123456789012345678901234567890123456789")
        );

        const LOG: &str =
            "log:0123456789012345678901234567890123456789:span-a:2026-05-05T09:59:58.500Z:0";
        let expand = cx
            .debug_bounds(LOG)
            .expect("expandable log is painted")
            .center();
        cx.simulate_click(expand, gpui::Modifiers::default());
        assert!(cx.update(|_, cx| panel.read(cx).expanded.contains(LOG)));
    }

    #[gpui::test]
    fn failed_refresh_keeps_the_previous_result_and_reports_the_error(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (first, _, _) = initial_tokens(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(first, CallEvent::Done(payload(7)), cx)
            })
        });
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.refresh(cx)));
        let (second, _) = take_call(&calls, Call::GetTraceDiagnostics);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(second, CallEvent::Failed("Connection lost".to_owned()), cx)
            })
        });

        let (retained, error) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.data.as_ref().map(|data| data.record_count),
                panel.error.clone(),
            )
        });
        assert_eq!(retained, Some(7));
        assert_eq!(error.as_deref(), Some("Connection lost"));
    }

    #[gpui::test]
    fn switching_environment_drops_the_previous_trace_data(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![
                environment(
                    "primary",
                    PermissionState::granted(ScopeRequirement::DiagnosticsRead),
                ),
                environment(
                    "linked",
                    PermissionState::granted(ScopeRequirement::DiagnosticsRead),
                ),
            ]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (first, _, _) = initial_tokens(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(first, CallEvent::Done(payload(9)), cx)
            })
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).data.as_ref().map(|data| data.record_count)),
            Some(9)
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_scope(
                        ScopeSearch {
                            project: None,
                            machine: Some("linked".to_owned()),
                        },
                        cx,
                    );
                });
            });
        });

        let (data, environment) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (panel.data.is_none(), panel.environment.clone())
        });
        assert!(data);
        assert_eq!(environment.as_deref(), Some("linked"));
    }

    #[gpui::test]
    fn expansion_toggles_one_key_at_a_time(cx: &mut TestAppContext) {
        let (panel, _calls, ref mut cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch::default(),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| panel.toggle_expanded("message"));
        });
        assert!(cx.update(|_, cx| panel.read(cx).expanded.contains("message")));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| panel.toggle_expanded("message"));
        });
        assert!(!cx.update(|_, cx| panel.read(cx).expanded.contains("message")));
    }

    fn ready_panel(
        cx: &mut TestAppContext,
        scopes: &[ScopeRequirement],
    ) -> (
        Entity<DiagnosticsPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
        (u64, u64, u64),
    ) {
        let (panel, calls, mut cx) = host(
            cx,
            scope(vec![environment("primary", permission(scopes))]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let tokens = initial_tokens(&calls);
        (panel, calls, cx, tokens)
    }

    #[gpui::test]
    fn renders_live_processes_and_resource_history(cx: &mut TestAppContext) {
        let (panel, _calls, ref mut cx, (trace, processes, resources)) =
            ready_panel(cx, &[ScopeRequirement::DiagnosticsRead]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(trace, CallEvent::Done(payload(1)), cx);
                panel.on_call(processes, CallEvent::Done(process_payload()), cx);
                panel.on_call(resources, CallEvent::Done(resource_payload(900_000)), cx);
            });
        });
        cx.simulate_resize(gpui::size(px(1400.), px(2000.)));
        super::super::test_support::draw(cx);

        for id in [
            "diagnostics-processes-table",
            "diagnostics-process-toggle-101",
            "diagnostics-process-int-101",
            "diagnostics-process-kill-101",
            "diagnostics-refresh-processes",
            "diagnostics-resource-history-table",
            "diagnostics-resource-chart",
            "diagnostics-resource-bucket-0",
            "diagnostics-resource-window-300000",
            "diagnostics-resource-window-900000",
            "diagnostics-resource-window-1800000",
            "diagnostics-resource-window-3600000",
            "diagnostics-refresh-resources",
            "diagnostics-refresh-trace",
        ] {
            assert!(cx.debug_bounds(id).is_some(), "missing {id}");
        }
    }

    #[gpui::test]
    fn process_refresh_retains_data_and_sends_the_process_rpc(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx, (_, processes, _)) =
            ready_panel(cx, &[ScopeRequirement::DiagnosticsRead]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(processes, CallEvent::Done(process_payload()), cx);
            });
        });
        super::super::test_support::draw(cx);

        super::super::test_support::click(cx, "diagnostics-refresh-processes");
        let (token, payload) =
            super::super::test_support::expect_call(&calls, Call::GetProcessDiagnostics);
        assert_eq!(payload, json!({}));
        let (retained, loading) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.current_process_data().map(|data| data.process_count),
                panel.process_loading(),
            )
        });
        assert_eq!(retained, Some(2));
        assert!(loading);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(process_payload()), cx);
            });
        });
        assert!(!cx.update(|_, cx| panel.read(cx).process_loading()));
    }

    #[gpui::test]
    fn resource_period_selection_and_refresh_use_the_selected_window(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx, (_, _, resources)) =
            ready_panel(cx, &[ScopeRequirement::DiagnosticsRead]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(resources, CallEvent::Done(resource_payload(900_000)), cx);
            });
        });
        super::super::test_support::draw(cx);

        super::super::test_support::click(cx, "diagnostics-resource-window-300000");
        let (token, payload) =
            super::super::test_support::expect_call(&calls, Call::GetProcessResourceHistory);
        assert_eq!(payload, json!({"windowMs": 300_000, "bucketMs": 30_000}));
        assert!(cx.update(|_, cx| panel.read(cx).current_resource_data().is_none()));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(resource_payload(300_000)), cx);
            });
        });
        super::super::test_support::draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .current_resource_data()
                .map(|data| data.window_ms)),
            Some(300_000)
        );

        super::super::test_support::click(cx, "diagnostics-refresh-resources");
        let (_, payload) =
            super::super::test_support::expect_call(&calls, Call::GetProcessResourceHistory);
        assert_eq!(payload, json!({"windowMs": 300_000, "bucketMs": 30_000}));
    }

    #[gpui::test]
    fn readonly_diagnostics_can_render_but_never_signal(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx, (_, processes, _)) =
            ready_panel(cx, &[ScopeRequirement::DiagnosticsRead]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(processes, CallEvent::Done(process_payload()), cx);
            });
        });
        super::super::test_support::draw(cx);
        assert!(!cx.update(|_, cx| panel.read(cx).maintain_allowed(cx)));
        assert!(cx.debug_bounds("diagnostics-process-int-101").is_some());

        super::super::test_support::click(cx, "diagnostics-process-int-101");
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn sigint_sends_the_mock_signal_without_confirmation(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx, (_, processes, _)) = ready_panel(
            cx,
            &[
                ScopeRequirement::DiagnosticsRead,
                ScopeRequirement::EnvironmentMaintain,
            ],
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(processes, CallEvent::Done(process_payload()), cx);
            });
        });
        super::super::test_support::draw(cx);

        super::super::test_support::click(cx, "diagnostics-process-int-101");
        let (token, payload) = super::super::test_support::expect_call(&calls, Call::SignalProcess);
        assert_eq!(
            payload,
            json!({"pid": 101, "startTimeMs": 111, "signal": "SIGINT"})
        );
        assert!(cx.update(|_, cx| panel.read(cx).pending_signal_confirmation.is_none()));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({
                        "pid": 101,
                        "signal": "SIGINT",
                        "signaled": true,
                        "message": {"_tag": "None"}
                    })),
                    cx,
                );
            });
        });
        super::super::test_support::expect_call(&calls, Call::GetProcessDiagnostics);
        assert!(cx.update(|_, cx| panel.read(cx).signal_request.is_none()));
    }

    #[gpui::test]
    fn sigkill_needs_confirmation_and_reports_a_stale_process(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx, (_, processes, _)) = ready_panel(
            cx,
            &[
                ScopeRequirement::DiagnosticsRead,
                ScopeRequirement::EnvironmentMaintain,
            ],
        );
        let notices = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = notices.clone();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(processes, CallEvent::Done(process_payload()), cx);
            });
            cx.subscribe(&panel, move |_, notice: &Notice, _| {
                captured.borrow_mut().push((
                    notice.title.clone(),
                    notice.description.clone(),
                    notice.error,
                ));
            })
            .detach();
        });
        super::super::test_support::draw(cx);

        super::super::test_support::click(cx, "diagnostics-process-kill-101");
        assert!(cx.update(|_, cx| panel.read(cx).pending_signal_confirmation.is_some()));
        assert!(calls.try_recv().is_err());
        super::super::test_support::click(cx, "diagnostics-signal-confirm-cancel");
        assert!(cx.update(|_, cx| panel.read(cx).pending_signal_confirmation.is_none()));
        assert!(calls.try_recv().is_err());

        super::super::test_support::click(cx, "diagnostics-process-kill-101");
        super::super::test_support::click(cx, "diagnostics-signal-confirm-confirm");
        let (token, payload) = super::super::test_support::expect_call(&calls, Call::SignalProcess);
        assert_eq!(
            payload,
            json!({"pid": 101, "startTimeMs": 111, "signal": "SIGKILL"})
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({
                        "pid": 101,
                        "signal": "SIGKILL",
                        "signaled": false,
                        "message": {
                            "_tag": "Some",
                            "value": "Process 101 is not a live descendant."
                        }
                    })),
                    cx,
                );
            });
        });
        super::super::test_support::expect_call(&calls, Call::GetProcessDiagnostics);
        let notices = notices.borrow();
        assert_eq!(
            notices
                .last()
                .map(|(title, _, error)| (title.as_str(), *error)),
            Some(("Process already exited", false))
        );
    }

    #[gpui::test]
    fn failed_process_and_resource_refreshes_keep_previous_data(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx, (_, processes, resources)) =
            ready_panel(cx, &[ScopeRequirement::DiagnosticsRead]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(processes, CallEvent::Done(process_payload()), cx);
                panel.on_call(resources, CallEvent::Done(resource_payload(900_000)), cx);
            });
        });
        super::super::test_support::draw(cx);

        super::super::test_support::click(cx, "diagnostics-refresh-processes");
        let (process_token, _) =
            super::super::test_support::expect_call(&calls, Call::GetProcessDiagnostics);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    process_token,
                    CallEvent::Failed("Process read failed".to_owned()),
                    cx,
                );
            });
        });
        let (processes, process_error) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.current_process_data().map(|data| data.process_count),
                panel.process_error.clone(),
            )
        });
        assert_eq!(processes, Some(2));
        assert_eq!(process_error.as_deref(), Some("Process read failed"));

        super::super::test_support::click(cx, "diagnostics-refresh-resources");
        let (resource_token, _) =
            super::super::test_support::expect_call(&calls, Call::GetProcessResourceHistory);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    resource_token,
                    CallEvent::Failed("History read failed".to_owned()),
                    cx,
                );
            });
        });
        let (resources, resource_error) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel
                    .current_resource_data()
                    .map(|data| data.retained_sample_count),
                panel.resource_error.clone(),
            )
        });
        assert_eq!(resources, Some(3));
        assert_eq!(resource_error.as_deref(), Some("History read failed"));
    }

    #[gpui::test]
    fn stale_process_and_resource_responses_do_not_leak_across_environments(
        cx: &mut TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = host(
            cx,
            scope(vec![
                environment("primary", permission(&[ScopeRequirement::DiagnosticsRead])),
                environment("linked", permission(&[ScopeRequirement::DiagnosticsRead])),
            ]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (_, old_processes, old_resources) = initial_tokens(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(old_processes, CallEvent::Done(process_payload()), cx);
                panel.on_call(
                    old_resources,
                    CallEvent::Done(resource_payload(900_000)),
                    cx,
                );
            });
        });

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_scope(
                        ScopeSearch {
                            project: None,
                            machine: Some("linked".to_owned()),
                        },
                        cx,
                    );
                });
            });
        });
        let (environment, data_cleared) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.environment.clone(),
                panel.process_data.is_none() && panel.resource_data.is_none(),
            )
        });
        assert_eq!(environment.as_deref(), Some("linked"));
        assert!(data_cleared);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(old_processes, CallEvent::Done(process_payload()), cx);
                panel.on_call(
                    old_resources,
                    CallEvent::Done(resource_payload(900_000)),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.process_data.is_none() && panel.resource_data.is_none()
        }));
    }

    fn operate_permission() -> PermissionState {
        permission(&[
            ScopeRequirement::DiagnosticsRead,
            ScopeRequirement::OrchestrationOperate,
        ])
    }

    fn machine(id: &str) -> ScopeSearch {
        ScopeSearch {
            project: None,
            machine: Some(id.to_owned()),
        }
    }

    fn paint_click(cx: &mut gpui::VisualTestContext, id: &'static str) {
        cx.simulate_resize(gpui::size(px(1400.), px(1800.)));
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();
        let point = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
    }

    fn take_open(calls: &async_channel::Receiver<Action>) -> (String, String, u64) {
        let mut found = None;
        while let Ok(action) = calls.try_recv() {
            if let Action::OpenInEditor { cwd, editor, token } = action {
                let token = token.expect("open logs reports its result");
                assert!(found.is_none(), "opened the logs folder twice");
                found = Some((cwd, editor, token));
            }
        }
        found.expect("server open")
    }

    fn assert_no_open(calls: &async_channel::Receiver<Action>) {
        while let Ok(action) = calls.try_recv() {
            assert!(
                !matches!(action, Action::OpenInEditor { .. }),
                "unexpected open: {action:?}"
            );
        }
    }

    #[gpui::test]
    fn clicking_open_logs_asks_that_server_to_open_its_folder(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment("primary", operate_permission())]),
            machine("primary"),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_logs_folder(
                    "primary".to_owned(),
                    Some("/var/t3/userdata/logs".to_owned()),
                    vec!["file-manager".to_owned()],
                    cx,
                );
                panel.set_last_editor(Some("cursor".to_owned()), cx);
                panel.set_active(true, cx);
            });
        });
        let _ = initial_tokens(&calls);

        paint_click(cx, "diagnostics-open-logs");

        let (cwd, editor, token) = take_open(&calls);
        assert_eq!(cwd, "/var/t3/userdata/logs");
        assert_eq!(editor, "file-manager");
        assert!(calls.try_recv().is_err());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Failed("no display".to_owned()), cx)
            })
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).open_logs_error.clone())
                .as_deref(),
            Some("no display")
        );

        paint_click(cx, "diagnostics-open-logs");
        let (_, _, token) = take_open(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Failed(String::new()), cx)
            })
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).open_logs_error.clone())
                .as_deref(),
            Some("Unable to open logs folder.")
        );

        paint_click(cx, "diagnostics-open-logs");
        let (_, _, token) = take_open(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({})), cx)
            })
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).open_logs_error.clone()),
            None
        );
    }

    #[gpui::test]
    fn a_linked_environment_does_not_open_the_attached_servers_logs(cx: &mut TestAppContext) {
        let (panel, primary, ref mut cx) = panel(
            cx,
            scope(vec![
                environment("primary", operate_permission()),
                environment("logs-linked", operate_permission()),
            ]),
            machine("primary"),
        );
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("logs-linked", Some(linked_sender));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_logs_folder(
                    "primary".to_owned(),
                    Some("/attached/logs".to_owned()),
                    vec!["file-manager".to_owned()],
                    cx,
                );
                panel.set_active(true, cx);
            });
        });
        let _ = initial_tokens(&primary);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_scope(machine("logs-linked"), cx);
                });
            });
        });
        assert_no_open(&linked);
        paint_click(cx, "diagnostics-open-logs");
        assert_no_open(&primary);
        assert_no_open(&linked);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_logs_folder(
                    "logs-linked".to_owned(),
                    Some("/linked/logs".to_owned()),
                    vec!["file-manager".to_owned()],
                    cx,
                );
            });
        });
        paint_click(cx, "diagnostics-open-logs");
        let (cwd, editor, _) = take_open(&linked);
        assert_eq!(cwd, "/linked/logs");
        assert_eq!(editor, "file-manager");
        assert_no_open(&primary);
        crate::environments::set_sender_for_test("logs-linked", None);
    }

    #[gpui::test]
    fn open_logs_does_not_launch_without_operate_scope_or_an_editor(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            machine("primary"),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_logs_folder(
                    "primary".to_owned(),
                    Some("/var/t3/userdata/logs".to_owned()),
                    vec!["file-manager".to_owned()],
                    cx,
                );
                panel.set_active(true, cx);
            });
        });
        let _ = initial_tokens(&calls);
        paint_click(cx, "diagnostics-open-logs");
        assert_no_open(&calls);

        let allowed = scope(vec![environment("primary", operate_permission())]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |bar, cx| {
                    bar.set_data(allowed, cx);
                });
                panel.set_logs_folder(
                    "primary".to_owned(),
                    Some("/var/t3/userdata/logs".to_owned()),
                    vec!["not-an-editor".to_owned()],
                    cx,
                );
            });
        });
        paint_click(cx, "diagnostics-open-logs");
        assert_no_open(&calls);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).open_logs_error.clone())
                .as_deref(),
            Some("Unable to open logs folder.")
        );
    }
}
