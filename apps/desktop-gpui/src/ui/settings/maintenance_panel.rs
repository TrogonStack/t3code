//! The Maintenance tab: `MaintenanceSettingsPanel` under the scope sentence. The panel owns its
//! server reads, optimistic writes and resets; the dialog drives it.

use super::add_to_machine::Notice;
use super::components::{
    Toggle, group, info_tip, note_row, reset_button_labeled, row, row_with_status_reset, section,
    select_menu_with_disabled, switch, tab_stop,
};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{Variant, button, dialog_of, icon_button, xs_button};
use super::scope_pickers::ScopeBar;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::ScopeRequirement;
use crate::settings_labs::{Scope, ScopeData};
use crate::settings_maintenance::{
    self as maintenance, BackgroundActivity, DatabaseStorageStatus, Reach, RetentionField,
    ServerConfig, ServerKey, StorageCleanupEntry, StorageCleanupReport,
};
use crate::settings_provider_extras as ext;
use crate::status::CallEvent;
use gpui::{ClipboardItem, ElementId, EventEmitter};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const CONTINUE_SUPPORT: &str =
    "All selected connected environments must support restart continuation.";
const PROFILE_WIDTH: f32 = 176.;
const POLICY_WIDTH: f32 = 176.;
const INTERVAL_WIDTH: f32 = 152.;
const MAX_WIRE_DURATION_MILLIS: i64 = (1_i64 << 53) - 1;

#[derive(Clone)]
enum PendingValue {
    Flag {
        key: ServerKey,
        /// `None` is a project reset to the inherited value.
        requested: Option<bool>,
    },
    BackgroundActivity(Value),
    StorageDays {
        field: RetentionField,
        /// `None` is a reset to the contract default.
        requested: Option<u32>,
    },
}

struct PendingWrite {
    environment: String,
    value: PendingValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackgroundMenu {
    Profile,
    SharedPolicy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntervalField {
    GitFetch,
    ProviderHealth,
    HostActive,
    HostIdle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StorageReadKind {
    CleanupReport,
    Database,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StorageReadRequest {
    environment: String,
    kind: StorageReadKind,
}

#[derive(Clone, Debug, PartialEq)]
enum CleanupReportState {
    Loading,
    Loaded(Option<StorageCleanupReport>),
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
enum DatabaseReadState {
    Loading,
    Loaded(Option<DatabaseStorageStatus>),
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RetentionEnabling {
    Draft,
    Edited,
}

#[derive(Clone, Debug, Default)]
struct RetentionState {
    enabling: Option<RetentionEnabling>,
    draft: Option<String>,
    switched_off: bool,
}

struct RetentionInputs {
    inputs: [Entity<InputState>; 2],
    shown: [Option<u32>; 2],
}

struct DatabaseRecommendation {
    environment: String,
    label: String,
    status: DatabaseStorageStatus,
    reclaimable: bool,
}

impl IntervalField {
    const ALL: [Self; 4] = [
        Self::GitFetch,
        Self::ProviderHealth,
        Self::HostActive,
        Self::HostIdle,
    ];

    fn index(self) -> usize {
        match self {
            Self::GitFetch => 0,
            Self::ProviderHealth => 1,
            Self::HostActive => 2,
            Self::HostIdle => 3,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::GitFetch => "automaticGitFetchInterval",
            Self::ProviderHealth => "providerHealthRefreshInterval",
            Self::HostActive => "hostPowerMonitorActiveInterval",
            Self::HostIdle => "hostPowerMonitorIdleInterval",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::GitFetch => "Git fetch interval",
            Self::ProviderHealth => "Provider health interval",
            Self::HostActive => "Host power monitor",
            Self::HostIdle => "Idle host monitor",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::GitFetch => "Refresh remote branch status in the background.",
            Self::ProviderHealth => {
                "Refresh provider availability, versions, and auth state. Model catalog updates follow Provider update checks."
            }
            Self::HostActive => "Poll host power state while clients are active.",
            Self::HostIdle => "Poll host power state when no foreground client is active.",
        }
    }

    fn min(self) -> i64 {
        match self {
            Self::GitFetch | Self::ProviderHealth => 0,
            Self::HostActive | Self::HostIdle => 5,
        }
    }

    fn step(self) -> i64 {
        match self {
            Self::GitFetch | Self::HostActive => 5,
            Self::ProviderHealth => ext::HEALTH_INTERVAL_STEP_SECONDS,
            Self::HostIdle => 30,
        }
    }

    fn debug_id(self) -> &'static str {
        match self {
            Self::GitFetch => "settings-background-git-fetch",
            Self::ProviderHealth => "settings-background-provider-health",
            Self::HostActive => "settings-background-host-active",
            Self::HostIdle => "settings-background-host-idle",
        }
    }

    fn seconds(self, activity: &BackgroundActivity) -> i64 {
        let millis = match self {
            Self::GitFetch => activity.automatic_git_fetch_interval,
            Self::ProviderHealth => activity.provider_health_refresh_interval,
            Self::HostActive => activity.host_power_monitor_active_interval,
            Self::HostIdle => activity.host_power_monitor_idle_interval,
        };
        (millis as f64 / 1000.).round() as i64
    }
}

struct IntervalInputs {
    inputs: [Entity<InputState>; 4],
    shown: [i64; 4],
}

fn profile_label(profile: &str) -> &'static str {
    match profile {
        "performance" => "Performance",
        "battery-saver" => "Battery saver",
        _ => "Balanced",
    }
}

fn profile_option_label(option: &str) -> &'static str {
    match option {
        "advanced" => "Advanced",
        other => profile_label(other),
    }
}

fn format_gib(bytes: f64) -> String {
    format!("{:.1} GiB", bytes / 1024f64.powi(3))
}

fn tagged(id: &'static str, element: AnyElement) -> AnyElement {
    div()
        .debug_selector(|| id.to_owned())
        .child(element)
        .into_any_element()
}

pub struct MaintenancePanel {
    actions: ActionSender,
    configs: HashMap<String, ServerConfig>,
    projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
    scope: Entity<ScopeBar>,
    active: bool,
    wide: bool,
    /// Server writes in flight; the displayed value is the base plus these in token order.
    pending: HashMap<u64, PendingWrite>,
    /// `server.getConfig` requests in flight, by token and environment.
    config_requests: HashMap<u64, String>,
    loading: HashSet<String>,
    background_menu: Option<BackgroundMenu>,
    background_highlight: usize,
    background_dialog: bool,
    intervals: IntervalInputs,
    retention: [RetentionState; 2],
    retention_inputs: RetentionInputs,
    storage_reads: HashMap<u64, StorageReadRequest>,
    cleanup_reports: HashMap<String, CleanupReportState>,
    database_storage: HashMap<String, DatabaseReadState>,
    cleanup_requests: HashMap<u64, String>,
    reclaim_requests: HashMap<u64, String>,
    reclaim_requested: HashSet<String>,
    reclaim_confirm: Option<String>,
    dismissed_databases: HashSet<String>,
    last_run_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Notice> for MaintenancePanel {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MaintenanceEvent {
    OpenDiagnostics { environment: Option<String> },
}

impl EventEmitter<MaintenanceEvent> for MaintenancePanel {}

impl MaintenancePanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observed = cx.observe(&scope, |this, _, cx| {
            this.refresh_configs(cx);
            cx.notify();
        });
        let inputs =
            std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx).placeholder("0")));
        let retention_inputs =
            std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx).placeholder("8")));
        let mut subscriptions = vec![observed];
        subscriptions.extend(IntervalField::ALL.into_iter().map(|field| {
            cx.subscribe_in(
                &inputs[field.index()],
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.commit_interval(field, window, cx);
                    }
                },
            )
        }));
        subscriptions.extend(RetentionField::ALL.into_iter().map(|field| {
            cx.subscribe_in(
                &retention_inputs[field.index()],
                window,
                move |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.retention_changed(field, cx),
                    InputEvent::Blur => this.commit_retention(field, true, window, cx),
                    InputEvent::PressEnter { .. } => {
                        this.commit_retention(field, false, window, cx)
                    }
                    _ => {}
                },
            )
        }));
        Self {
            actions,
            configs: HashMap::new(),
            projects: crate::settings_scheduled_tasks::ProjectsByEnvironment::new(),
            scope,
            active: false,
            wide: true,
            pending: HashMap::new(),
            config_requests: HashMap::new(),
            loading: HashSet::new(),
            background_menu: None,
            background_highlight: 0,
            background_dialog: false,
            intervals: IntervalInputs {
                inputs,
                shown: [0; 4],
            },
            retention: std::array::from_fn(|_| RetentionState::default()),
            retention_inputs: RetentionInputs {
                inputs: retention_inputs,
                shown: [None; 2],
            },
            storage_reads: HashMap::new(),
            cleanup_reports: HashMap::new(),
            database_storage: HashMap::new(),
            cleanup_requests: HashMap::new(),
            reclaim_requests: HashMap::new(),
            reclaim_requested: HashSet::new(),
            reclaim_confirm: None,
            dismissed_databases: crate::environment_prefs::load()
                .dismissed_database_notices
                .into_iter()
                .collect(),
            last_run_open: false,
            _subscriptions: subscriptions,
        }
    }

    /// The tab only loads other environments' settings while it is on screen.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            if active {
                self.refresh_configs(cx);
            } else {
                self.stop_storage_reads();
                self.cleanup_reports.clear();
                self.database_storage.clear();
                self.reclaim_confirm = None;
                self.background_menu = None;
                self.background_dialog = false;
            }
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.configs.is_empty()
            && self.pending.is_empty()
            && self.config_requests.is_empty()
            && self.loading.is_empty()
            && self.storage_reads.is_empty()
            && self.cleanup_requests.is_empty()
            && self.reclaim_requests.is_empty()
        {
            return;
        }
        self.stop_storage_reads();
        self.configs.clear();
        self.pending.clear();
        self.config_requests.clear();
        self.loading.clear();
        self.cleanup_reports.clear();
        self.database_storage.clear();
        self.cleanup_requests.clear();
        self.reclaim_requests.clear();
        self.reclaim_requested.clear();
        self.reclaim_confirm = None;
        self.retention = std::array::from_fn(|_| RetentionState::default());
        self.background_menu = None;
        self.background_dialog = false;
        cx.notify();
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub fn close_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.background_menu.take().is_some()
            || std::mem::take(&mut self.background_dialog)
            || self.reclaim_confirm.take().is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    pub fn set_projects(
        &mut self,
        projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        if self.projects != projects {
            self.projects = projects;
            cx.notify();
        }
    }

    /// The attached environment's decoded `server.getConfig`.
    pub fn set_primary_config(&mut self, config: Option<ServerConfig>, cx: &mut Context<Self>) {
        let changed = match &config {
            Some(config) => self.configs.get("primary") != Some(config),
            None => self.configs.contains_key("primary"),
        };
        if let Some(config) = config {
            self.configs.insert("primary".to_owned(), config);
        } else {
            self.configs.remove("primary");
        }
        self.refresh_configs(cx);
        if changed {
            cx.notify();
        }
    }

    /// The scope data with `writable` meaning this app holds a write channel for the environment.
    fn writable_data(&self, cx: &App) -> ScopeData {
        let mut data = self.scope.read(cx).data().clone();
        for environment in &mut data.environments {
            environment.writable = environment.connected
                && (environment.id == "primary"
                    || crate::environments::sender(&environment.id).is_some());
        }
        data
    }

    fn sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn project_ids(&self, environment: &str, cx: &App) -> Vec<String> {
        let Some(project) = self.scope.read(cx).search().project.as_ref() else {
            return Vec::new();
        };
        self.projects
            .get(environment)
            .and_then(|projects| projects.get(project))
            .cloned()
            .unwrap_or_default()
    }

    fn refresh_configs(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let data = self.scope.read(cx).data().clone();
        let connected: HashSet<String> = data
            .environments
            .iter()
            .filter(|environment| environment.connected)
            .map(|environment| environment.id.clone())
            .collect();
        self.configs
            .retain(|id, _| id == "primary" || connected.contains(id));
        self.loading.retain(|id| connected.contains(id));
        for id in connected {
            if self.configs.contains_key(&id) || self.loading.contains(&id) {
                continue;
            }
            let Some(sender) = self.sender(&id) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::GetConfig,
                payload: serde_json::json!({}),
            };
            if sender.try_send(action).is_ok() {
                self.loading.insert(id.clone());
                self.config_requests.insert(token, id);
            }
        }
        self.sync_storage_reads(cx);
    }

    /// The connected environments the scope names. Project scopes have no storage rows.
    fn scoped_connected(&self, cx: &App) -> Vec<crate::settings_labs::Environment> {
        let data = self.scope.read(cx).data().clone();
        let ids = match crate::settings_labs::resolve(self.scope.read(cx).search(), &data) {
            Scope::All => data
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
            Scope::Environment(id) => vec![id],
            Scope::Project(_) | Scope::Unavailable(_) => Vec::new(),
        };
        data.environments
            .into_iter()
            .filter(|environment| environment.connected && ids.contains(&environment.id))
            .collect()
    }

    fn cleanup_run_supported(&self, cx: &App) -> Vec<String> {
        self.scoped_connected(cx)
            .into_iter()
            .filter(|environment| {
                self.configs
                    .get(&environment.id)
                    .is_some_and(|config| config.storage_cleanup_run)
            })
            .map(|environment| environment.id)
            .collect()
    }

    fn database_supported(&self, cx: &App) -> Vec<String> {
        self.scoped_connected(cx)
            .into_iter()
            .filter(|environment| {
                self.configs
                    .get(&environment.id)
                    .is_some_and(|config| config.database_storage)
            })
            .map(|environment| environment.id)
            .collect()
    }

    fn storage_cleanup_supported(&self, cx: &App) -> bool {
        self.scoped_connected(cx).into_iter().all(|environment| {
            self.configs
                .get(&environment.id)
                .is_some_and(|config| config.storage_cleanup)
        })
    }

    fn storage_representative(&self, cx: &App) -> Option<String> {
        let ids: Vec<String> = self
            .scoped_connected(cx)
            .into_iter()
            .map(|environment| environment.id)
            .filter(|id| self.configs.contains_key(id))
            .collect();
        Self::preferred(&ids)
    }

    fn environment_label(&self, environment: &str, cx: &App) -> String {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| candidate.label.clone())
            .unwrap_or_else(|| environment.to_owned())
    }

    fn cancel_storage_read(&self, environment: &str, token: u64) {
        if let Some(sender) = self.sender(environment) {
            let _ = sender.try_send(Action::EndCall { token });
        }
    }

    fn stop_storage_reads(&mut self) {
        let reads: Vec<(u64, StorageReadRequest)> = self.storage_reads.drain().collect();
        for (token, request) in reads {
            self.cancel_storage_read(&request.environment, token);
        }
    }

    /// Keeps one read stream per eligible machine. Reads need `orchestration:read`; a machine
    /// that loses that grant, its capability, or its connection stops streaming and loses the
    /// cached result so no unauthorized data stays on screen.
    fn sync_storage_reads(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let mut wanted = Vec::new();
        for environment in self.scoped_connected(cx) {
            let Some(config) = self.configs.get(&environment.id) else {
                continue;
            };
            if !environment
                .permission
                .grants(ScopeRequirement::OrchestrationRead)
            {
                continue;
            }
            if config.storage_cleanup_run {
                wanted.push((environment.id.clone(), StorageReadKind::CleanupReport));
            }
            if config.database_storage {
                wanted.push((environment.id.clone(), StorageReadKind::Database));
            }
        }
        let wanted_set: HashSet<(String, StorageReadKind)> = wanted.iter().cloned().collect();
        let stale: Vec<(u64, StorageReadRequest)> = self
            .storage_reads
            .iter()
            .filter(|(_, request)| {
                !wanted_set.contains(&(request.environment.clone(), request.kind))
            })
            .map(|(token, request)| (*token, request.clone()))
            .collect();
        for (token, request) in stale {
            self.storage_reads.remove(&token);
            self.cancel_storage_read(&request.environment, token);
        }
        self.cleanup_reports
            .retain(|id, _| wanted_set.contains(&(id.clone(), StorageReadKind::CleanupReport)));
        self.database_storage
            .retain(|id, _| wanted_set.contains(&(id.clone(), StorageReadKind::Database)));
        for (environment, kind) in wanted {
            if self
                .storage_reads
                .values()
                .any(|request| request.environment == environment && request.kind == kind)
            {
                continue;
            }
            let Some(sender) = self.sender(&environment) else {
                continue;
            };
            let token = maintenance::next_token();
            let call = match kind {
                StorageReadKind::CleanupReport => Call::GetStorageCleanupReport,
                StorageReadKind::Database => Call::GetDatabaseStorage,
            };
            let action = Action::Call {
                token,
                call,
                payload: json!({}),
            };
            if sender.try_send(action).is_ok() {
                self.storage_reads.insert(
                    token,
                    StorageReadRequest {
                        environment: environment.clone(),
                        kind,
                    },
                );
                match kind {
                    StorageReadKind::CleanupReport => {
                        self.cleanup_reports
                            .insert(environment, CleanupReportState::Loading);
                    }
                    StorageReadKind::Database => {
                        self.database_storage
                            .insert(environment, DatabaseReadState::Loading);
                    }
                }
            } else {
                match kind {
                    StorageReadKind::CleanupReport => {
                        self.cleanup_reports
                            .insert(environment, CleanupReportState::Failed);
                    }
                    StorageReadKind::Database => {
                        self.database_storage
                            .insert(environment, DatabaseReadState::Failed);
                    }
                }
            }
        }
    }

    fn apply_storage_read(&mut self, request: &StorageReadRequest, value: &Value) {
        match request.kind {
            StorageReadKind::CleanupReport => {
                let state = if value.is_null() {
                    CleanupReportState::Loaded(None)
                } else {
                    match serde_json::from_value::<StorageCleanupReport>(value.clone()) {
                        Ok(report) => CleanupReportState::Loaded(Some(report)),
                        Err(_) => CleanupReportState::Failed,
                    }
                };
                self.cleanup_reports
                    .insert(request.environment.clone(), state);
            }
            StorageReadKind::Database => {
                let state = if value.is_null() {
                    DatabaseReadState::Loaded(None)
                } else {
                    match serde_json::from_value::<DatabaseStorageStatus>(value.clone()) {
                        Ok(status) => DatabaseReadState::Loaded(Some(status)),
                        Err(_) => DatabaseReadState::Failed,
                    }
                };
                if matches!(
                    &state,
                    DatabaseReadState::Loaded(Some(status)) if !status.should_recommend()
                ) {
                    self.reclaim_requested.remove(&request.environment);
                }
                self.database_storage
                    .insert(request.environment.clone(), state);
            }
        }
    }

    /// The outcome of a config read, a storage read, a settings write, a cleanup run or a reclaim.
    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if let Some(request) = self.storage_reads.get(&token).cloned() {
            match event {
                CallEvent::Progress(value) => self.apply_storage_read(&request, &value),
                CallEvent::Done(value) => {
                    if !value.is_null() {
                        self.apply_storage_read(&request, &value);
                    }
                    self.storage_reads.remove(&token);
                }
                CallEvent::Failed(_) => {
                    self.storage_reads.remove(&token);
                    match request.kind {
                        StorageReadKind::CleanupReport => {
                            self.cleanup_reports
                                .insert(request.environment, CleanupReportState::Failed);
                        }
                        StorageReadKind::Database => {
                            self.database_storage
                                .insert(request.environment, DatabaseReadState::Failed);
                        }
                    }
                }
            }
            cx.notify();
            return;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if let Some(environment) = self.cleanup_requests.remove(&token) {
            match event {
                CallEvent::Done(value) => self.finish_cleanup(&environment, &value, cx),
                CallEvent::Failed(message) => self.cleanup_failed(&environment, message, cx),
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if let Some(environment) = self.reclaim_requests.remove(&token) {
            match event {
                CallEvent::Done(_) => self.reclaim_succeeded(&environment, cx),
                CallEvent::Failed(message) => {
                    self.reclaim_requested.remove(&environment);
                    self.reclaim_failed(&environment, message, cx);
                }
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if let Some(environment) = self.config_requests.remove(&token) {
            self.loading.remove(&environment);
            if let CallEvent::Done(config) = event {
                self.configs
                    .insert(environment, ServerConfig::from_config(&config));
            }
            self.sync_storage_reads(cx);
            cx.notify();
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        match event {
            CallEvent::Done(settings) => {
                if let Some(config) = self.configs.get_mut(&pending.environment) {
                    config.apply_settings(&settings);
                }
            }
            CallEvent::Failed(message) => {
                if let PendingValue::StorageDays { field, .. } = &pending.value {
                    let state = &mut self.retention[field.index()];
                    state.switched_off = false;
                    state.enabling = None;
                    state.draft = None;
                }
                self.report(&pending.environment, message, cx);
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn finish_cleanup(&mut self, environment: &str, value: &Value, cx: &mut Context<Self>) {
        let label = self.environment_label(environment, cx);
        match serde_json::from_value::<StorageCleanupReport>(value.clone()) {
            Ok(report) => {
                if let Some(failure) = report
                    .entries
                    .iter()
                    .find(|entry| entry.outcome == "failed")
                {
                    cx.emit(Notice {
                        title: format!("Cleanup failed on {label}"),
                        description: Some(failure.reason.clone()),
                        error: true,
                    });
                }
                self.cleanup_reports.insert(
                    environment.to_owned(),
                    CleanupReportState::Loaded(Some(report)),
                );
            }
            Err(_) => self.cleanup_failed(environment, String::new(), cx),
        }
    }

    fn cleanup_failed(&mut self, environment: &str, message: String, cx: &mut Context<Self>) {
        let label = self.environment_label(environment, cx);
        cx.emit(Notice {
            title: format!("Could not run cleanup on {label}"),
            description: Some(if message.is_empty() {
                tr("An error occurred.")
            } else {
                message
            }),
            error: true,
        });
    }

    fn reclaim_failed(&mut self, environment: &str, message: String, cx: &mut Context<Self>) {
        let label = self.environment_label(environment, cx);
        cx.emit(Notice {
            title: format!("Could not reclaim space on {label}"),
            description: Some(if message.is_empty() {
                tr("An error occurred.")
            } else {
                message
            }),
            error: true,
        });
    }

    fn reclaim_succeeded(&self, environment: &str, cx: &mut Context<Self>) {
        let Some(DatabaseReadState::Loaded(Some(status))) = self.database_storage.get(environment)
        else {
            return;
        };
        let label = self.environment_label(environment, cx);
        let amount = format_gib(status.reclaimable_bytes);
        let minutes = status.reclaim_minutes();
        cx.emit(Notice {
            title: format!("Reclaiming {amount} on {label}"),
            description: Some(format!(
                "T3 Code there restarts and is back in about {minutes} min."
            )),
            error: false,
        });
    }

    fn report(&mut self, environment: &str, message: String, cx: &mut Context<Self>) {
        let label = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| candidate.label.clone())
            .unwrap_or_else(|| environment.to_owned());
        let detail = if message.is_empty() {
            tr("An error occurred.")
        } else {
            message
        };
        cx.emit(Notice {
            title: tr("Setting not saved"),
            description: Some(format!("Could not save on {label}: {detail}")),
            error: true,
        });
    }

    /// The environments a write reaches, after the scope, capability data and loaded config.
    fn target_ids(&self, key: ServerKey, cx: &App) -> Result<Vec<String>, String> {
        let data = self.writable_data(cx);
        let scope = self.scope.read(cx);
        let search = scope.search();
        let resolved = crate::settings_labs::resolve(search, &data);
        let in_project = matches!(resolved, Scope::Project(_));
        let ids = match maintenance::reach(key, search, &data) {
            Reach::Inert(message) => return Err(message),
            Reach::Targets(ids) => ids,
        };
        if let Some(message) = maintenance::permission_block(&data, &ids) {
            return Err(message);
        }
        let project = search.project.clone();
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| {
                if !self.configs.contains_key(id) {
                    return false;
                }
                if in_project && key.project_scoped() {
                    project
                        .as_ref()
                        .and_then(|project| self.projects.get(id)?.get(project))
                        .is_some_and(|ids| !ids.is_empty())
                } else {
                    true
                }
            })
            .collect();
        if ids.is_empty() {
            return Err(if in_project {
                tr(
                    "Connect the selected checkouts, or update their environments, to save a project override.",
                )
            } else {
                "Loading server settings…".to_owned()
            });
        }
        Ok(ids)
    }

    fn preferred(ids: &[String]) -> Option<String> {
        ids.iter()
            .find(|id| id.as_str() == "primary")
            .cloned()
            .or_else(|| ids.first().cloned())
    }

    /// The representative environment whose value the row shows.
    fn representative(&self, cx: &App) -> Option<String> {
        let data = self.writable_data(cx);
        let ids = match crate::settings_labs::resolve(self.scope.read(cx).search(), &data) {
            Scope::Unavailable(_) => return None,
            Scope::Environment(id) => vec![id],
            Scope::Project(ids) => ids,
            Scope::All => data
                .environments
                .iter()
                .filter(|environment| environment.connected)
                .map(|environment| environment.id.clone())
                .collect(),
        };
        Self::preferred(
            &ids.into_iter()
                .filter(|id| self.configs.contains_key(id))
                .collect::<Vec<_>>(),
        )
    }

    /// The value a row shows: the server's value with this tab's pending writes applied in order.
    fn displayed(&self, key: ServerKey, environment: &str, cx: &App) -> bool {
        let Some(config) = self.configs.get(environment) else {
            return key.default_value();
        };
        let in_project = matches!(
            crate::settings_labs::resolve(self.scope.read(cx).search(), &self.writable_data(cx)),
            Scope::Project(_)
        );
        let mut value = if in_project && key.project_scoped() {
            config.effective(key, &self.project_ids(environment, cx)).0
        } else {
            config.flags.get(key)
        };
        let mut pending: Vec<(u64, &PendingWrite)> = self
            .pending
            .iter()
            .filter(|(_, pending)| {
                pending.environment == environment
                    && matches!(&pending.value, PendingValue::Flag { key: pending_key, .. } if *pending_key == key)
            })
            .map(|(token, pending)| (*token, pending))
            .collect();
        pending.sort_by_key(|(token, _)| *token);
        for (_, pending) in pending {
            if let PendingValue::Flag { requested, .. } = &pending.value {
                value = match requested {
                    Some(requested) => *requested,
                    None => config.flags.get(key),
                };
            }
        }
        value
    }

    fn managed_lock(&self, key: ServerKey, targets: &[String]) -> Option<String> {
        targets.iter().find_map(|id| {
            self.configs
                .get(id)
                .filter(|config| config.is_locked(key))
                .map(|config| config.managed_message())
        })
    }

    fn continuation_supported(&self, targets: &[String]) -> bool {
        targets.iter().all(|id| {
            self.configs
                .get(id)
                .is_some_and(|config| config.thread_restart_continuation)
        })
    }

    fn continuation_status(&self, cx: &App) -> Option<SharedString> {
        if !maintenance::has_server_targets(&self.writable_data(cx)) {
            return Some(SharedString::new_static(CONTINUE_SUPPORT));
        }
        match self.target_ids(ServerKey::ContinueThreadsAfterServerUpdate, cx) {
            Ok(targets) if !targets.is_empty() && self.continuation_supported(&targets) => None,
            _ => Some(SharedString::new_static(CONTINUE_SUPPORT)),
        }
    }

    fn toggle_server(&mut self, key: ServerKey, cx: &mut Context<Self>) {
        let Ok(targets) = self.target_ids(key, cx) else {
            return;
        };
        if self.managed_lock(key, &targets).is_some()
            || (key == ServerKey::ContinueThreadsAfterServerUpdate
                && !self.continuation_supported(&targets))
        {
            return;
        }
        let Some(representative) = Self::preferred(&targets) else {
            return;
        };
        let requested = !self.displayed(key, &representative, cx);
        let in_project = matches!(
            crate::settings_labs::resolve(self.scope.read(cx).search(), &self.writable_data(cx)),
            Scope::Project(_)
        );
        if in_project && key.project_scoped() {
            self.write_project(key, &targets, Some(requested), cx);
        } else {
            self.write_environment(key, &targets, requested, cx);
        }
    }

    fn reset_server(&mut self, key: ServerKey, cx: &mut Context<Self>) {
        let Ok(targets) = self.target_ids(key, cx) else {
            return;
        };
        if self.managed_lock(key, &targets).is_some()
            || (key == ServerKey::ContinueThreadsAfterServerUpdate
                && !self.continuation_supported(&targets))
        {
            return;
        }
        let in_project = matches!(
            crate::settings_labs::resolve(self.scope.read(cx).search(), &self.writable_data(cx)),
            Scope::Project(_)
        );
        if in_project && key.project_scoped() {
            self.write_project(key, &targets, None, cx);
        } else {
            self.write_environment(key, &targets, key.default_value(), cx);
        }
    }

    fn write_environment(
        &mut self,
        key: ServerKey,
        targets: &[String],
        value: bool,
        cx: &mut Context<Self>,
    ) {
        for environment in targets {
            let Some(sender) = self.sender(environment) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: key.patch(value),
            };
            if sender.try_send(action).is_ok() {
                self.pending.insert(
                    token,
                    PendingWrite {
                        environment: environment.clone(),
                        value: PendingValue::Flag {
                            key,
                            requested: Some(value),
                        },
                    },
                );
            } else {
                self.report(environment, "the connection is unavailable.".to_owned(), cx);
            }
        }
        cx.notify();
    }

    fn write_project(
        &mut self,
        key: ServerKey,
        targets: &[String],
        value: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        for environment in targets {
            let project_ids = self.project_ids(environment, cx);
            if project_ids.is_empty() {
                continue;
            }
            let Some(config) = self.configs.get(environment) else {
                continue;
            };
            let payload =
                maintenance::project_patch(&config.project_entries(&project_ids), key, value);
            let Some(sender) = self.sender(environment) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload,
            };
            if sender.try_send(action).is_ok() {
                self.pending.insert(
                    token,
                    PendingWrite {
                        environment: environment.clone(),
                        value: PendingValue::Flag {
                            key,
                            requested: value,
                        },
                    },
                );
            } else {
                self.report(environment, "the connection is unavailable.".to_owned(), cx);
            }
        }
        cx.notify();
    }

    fn storage_write_targets(&self, cx: &App) -> Result<Vec<String>, String> {
        let data = self.writable_data(cx);
        let scope = self.scope.read(cx);
        let ids = match maintenance::background_reach(scope.search(), &data) {
            Reach::Inert(message) => return Err(message),
            Reach::Targets(ids) => ids,
        };
        if let Some(message) = maintenance::permission_block(&data, &ids) {
            return Err(message);
        }
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| self.configs.contains_key(id))
            .collect();
        if ids.is_empty() {
            return Err("Loading server settings…".to_owned());
        }
        Ok(ids)
    }

    fn storage_block(&self, field: RetentionField, cx: &App) -> Option<String> {
        match self.storage_write_targets(cx) {
            Err(message) => Some(message),
            Ok(targets) => targets.iter().find_map(|id| {
                let config = self.configs.get(id)?;
                config
                    .is_locked_path(&format!("storageCleanup.{}", field.wire()))
                    .then(|| config.managed_message())
            }),
        }
    }

    fn displayed_retention(
        &self,
        field: RetentionField,
        environment: &str,
        _cx: &App,
    ) -> Option<u32> {
        let mut value = self
            .configs
            .get(environment)
            .and_then(|config| config.retention_days(field));
        let mut pending: Vec<(u64, &PendingWrite)> = self
            .pending
            .iter()
            .filter(|(_, pending)| {
                pending.environment == environment
                    && matches!(&pending.value, PendingValue::StorageDays { field: pending_field, .. } if *pending_field == field)
            })
            .map(|(token, pending)| (*token, pending))
            .collect();
        pending.sort_by_key(|(token, _)| *token);
        for (_, pending) in pending {
            if let PendingValue::StorageDays { requested, .. } = &pending.value {
                value = *requested;
            }
        }
        value
    }

    fn retention_mixed(&self, field: RetentionField, cx: &App) -> bool {
        let ids: Vec<String> = self
            .scoped_connected(cx)
            .into_iter()
            .map(|environment| environment.id)
            .filter(|id| self.configs.contains_key(id))
            .collect();
        if ids.len() <= 1 {
            return false;
        }
        let Some(representative) = Self::preferred(&ids) else {
            return false;
        };
        let value = self.displayed_retention(field, &representative, cx);
        ids.iter()
            .any(|id| self.displayed_retention(field, id, cx) != value)
    }

    fn retention_changed(&mut self, field: RetentionField, cx: &mut Context<Self>) {
        let text = self.retention_inputs.inputs[field.index()]
            .read(cx)
            .value()
            .to_string();
        let state = &mut self.retention[field.index()];
        state.draft = Some(text);
        if state.enabling == Some(RetentionEnabling::Draft) {
            state.enabling = Some(RetentionEnabling::Edited);
        }
    }

    fn sync_retention_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(representative) = self.storage_representative(cx) else {
            return;
        };
        for field in RetentionField::ALL {
            let index = field.index();
            let saved = self.displayed_retention(field, &representative, cx);
            let state = &self.retention[index];
            let (shown, text) = if state.enabling.is_some() {
                (
                    None,
                    state.draft.clone().unwrap_or_else(|| {
                        crate::settings_worktrees::RETENTION_DEFAULT_DAYS.to_string()
                    }),
                )
            } else if state.switched_off {
                (None, String::new())
            } else {
                (
                    saved,
                    saved.map(|days| days.to_string()).unwrap_or_default(),
                )
            };
            let input = &self.retention_inputs.inputs[index];
            let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
            if self.retention_inputs.shown[index] != shown && !focused {
                self.retention_inputs.shown[index] = shown;
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
    }

    fn toggle_retention(
        &mut self,
        field: RetentionField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(representative) = self.storage_representative(cx) else {
            return;
        };
        let saved = self.displayed_retention(field, &representative, cx);
        let index = field.index();
        let on = saved.is_some() || self.retention[index].enabling.is_some();
        let state = &mut self.retention[index];
        if on {
            state.enabling = None;
            state.draft = None;
            state.switched_off = true;
            self.retention_inputs.shown[index] = None;
            self.retention_inputs.inputs[index]
                .update(cx, |input, cx| input.set_value(String::new(), window, cx));
            if saved.is_some() {
                self.write_retention(field, None, cx);
            } else {
                cx.notify();
            }
        } else {
            state.enabling = Some(RetentionEnabling::Draft);
            state.switched_off = false;
            state.draft = Some(crate::settings_worktrees::RETENTION_DEFAULT_DAYS.to_string());
            self.retention_inputs.shown[index] = None;
            self.retention_inputs.inputs[index].update(cx, |input, cx| {
                input.set_value(
                    crate::settings_worktrees::RETENTION_DEFAULT_DAYS.to_string(),
                    window,
                    cx,
                )
            });
            let focus = self.retention_inputs.inputs[index]
                .read(cx)
                .focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    fn commit_retention(
        &mut self,
        field: RetentionField,
        from_row_blur: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(representative) = self.storage_representative(cx) else {
            return;
        };
        let saved = self.displayed_retention(field, &representative, cx);
        let index = field.index();
        let (typed, enabling) = {
            let state = &mut self.retention[index];
            let typed = state.draft.take().unwrap_or_else(|| {
                self.retention_inputs.inputs[index]
                    .read(cx)
                    .value()
                    .to_string()
            });
            (typed, state.enabling)
        };
        let Some(days) = crate::settings_worktrees::clamp_days(&typed, 1) else {
            let state = &mut self.retention[index];
            if from_row_blur {
                state.enabling = None;
            }
            state.draft = None;
            self.retention_inputs.shown[index] = saved;
            self.retention_inputs.inputs[index].update(cx, |input, cx| {
                input.set_value(
                    saved.map(|days| days.to_string()).unwrap_or_default(),
                    window,
                    cx,
                )
            });
            cx.notify();
            return;
        };
        if enabling == Some(RetentionEnabling::Draft) && from_row_blur {
            let state = &mut self.retention[index];
            state.enabling = None;
            state.draft = None;
            self.retention_inputs.shown[index] = None;
            self.retention_inputs.inputs[index]
                .update(cx, |input, cx| input.set_value(String::new(), window, cx));
            cx.notify();
            return;
        }
        if saved == Some(days) && enabling.is_none() {
            self.retention_inputs.shown[index] = saved;
            self.retention_inputs.inputs[index].update(cx, |input, cx| {
                input.set_value(days.to_string(), window, cx)
            });
            return;
        }
        let state = &mut self.retention[index];
        state.enabling = None;
        state.draft = None;
        state.switched_off = false;
        self.retention_inputs.shown[index] = Some(days);
        self.retention_inputs.inputs[index].update(cx, |input, cx| {
            input.set_value(days.to_string(), window, cx)
        });
        self.write_retention(field, Some(days), cx);
    }

    fn step_retention(
        &mut self,
        field: RetentionField,
        delta: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(representative) = self.storage_representative(cx) else {
            return;
        };
        let saved = self.displayed_retention(field, &representative, cx);
        let index = field.index();
        let current = self.retention[index]
            .draft
            .as_deref()
            .and_then(|text| crate::settings_worktrees::clamp_days(text, 1))
            .or(saved)
            .unwrap_or(crate::settings_worktrees::RETENTION_DEFAULT_DAYS);
        let next = (i64::from(current) + i64::from(delta))
            .clamp(1, i64::from(crate::settings_worktrees::RETENTION_MAX_DAYS))
            as u32;
        let enabling = self.retention[index].enabling;
        let state = &mut self.retention[index];
        state.draft = Some(next.to_string());
        self.retention_inputs.inputs[index].update(cx, |input, cx| {
            input.set_value(next.to_string(), window, cx)
        });
        if enabling.is_some() {
            state.enabling = Some(RetentionEnabling::Edited);
            self.retention_inputs.shown[index] = None;
            cx.notify();
        } else {
            state.enabling = None;
            self.retention_inputs.shown[index] = Some(next);
            self.write_retention(field, Some(next), cx);
        }
    }

    fn write_retention(
        &mut self,
        field: RetentionField,
        value: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let Ok(targets) = self.storage_write_targets(cx) else {
            return;
        };
        if self.storage_block(field, cx).is_some() {
            return;
        }
        let payload = json!({"patch": {"storageCleanup": {field.wire(): value}}});
        for environment in targets {
            let Some(sender) = self.sender(&environment) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: payload.clone(),
            };
            if sender.try_send(action).is_ok() {
                self.pending.insert(
                    token,
                    PendingWrite {
                        environment: environment.clone(),
                        value: PendingValue::StorageDays {
                            field,
                            requested: value,
                        },
                    },
                );
            } else {
                self.report(
                    &environment,
                    "the connection is unavailable.".to_owned(),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn retention_reset_button(
        &self,
        field: RetentionField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let targets = self.storage_write_targets(cx).ok()?;
        if targets.is_empty() || self.storage_block(field, cx).is_some() {
            return None;
        }
        let representative = Self::preferred(&targets)?;
        if !self.retention_mixed(field, cx)
            && self
                .displayed_retention(field, &representative, cx)
                .is_none()
        {
            return None;
        }
        let view = cx.entity();
        Some(reset_button_labeled(
            field.reset_id(),
            "Reset to default",
            move |_, _, cx| {
                view.update(cx, |this, cx| this.write_retention(field, None, cx));
            },
            window,
            cx,
        ))
    }

    fn retention_step(
        &self,
        field: RetentionField,
        delta: i32,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let id = if delta > 0 {
            field.increment_id()
        } else {
            field.decrement_id()
        };
        let icon = if delta > 0 { Icons::Plus } else { Icons::Minus };
        let mut button = div()
            .id(ElementId::from(id))
            .size(px(24.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .text_color(theme.muted_foreground)
            .child(Icon::new(icon).size(px(14.)));
        if disabled {
            button = button.opacity(0.5);
        } else {
            button = button
                .cursor_pointer()
                .hover(move |style| style.bg(theme.accent))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.step_retention(field, delta, window, cx)
                }));
        }
        tagged(id, button.into_any_element())
    }

    fn retention_control(
        &mut self,
        field: RetentionField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let saved = self
            .storage_representative(cx)
            .and_then(|representative| self.displayed_retention(field, &representative, cx));
        let state = self.retention[field.index()].clone();
        let on = saved.is_some() || (state.enabling.is_some() && !state.switched_off);
        let block = self.storage_block(field, cx);
        let body = if on {
            let input = &self.retention_inputs.inputs[field.index()];
            h_flex()
                .gap_1()
                .items_center()
                .child(self.retention_step(field, -1, block.is_some(), cx))
                .child(
                    div()
                        .id(field.input_id())
                        .debug_selector(|| field.input_id().to_owned())
                        .w(px(56.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.input)
                        .bg(if theme.dark {
                            theme.input.opacity(0.32)
                        } else {
                            theme.background
                        })
                        .child(
                            Input::new(input)
                                .appearance(false)
                                .bordered(false)
                                .disabled(block.is_some())
                                .h(px(26.))
                                .px_0(),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(crate::localization::key("fa0ad46087381b40")),
                )
                .child(self.retention_step(field, 1, block.is_some(), cx))
                .into_any_element()
        } else {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr("Off"))
                .into_any_element()
        };
        let view = cx.entity();
        let toggle: Toggle = if block.is_some() {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |window, cx| {
                view.update(cx, |this, cx| this.toggle_retention(field, window, cx))
            })
        };
        let control = tagged(
            field.switch_id(),
            switch(field.switch_id(), on, toggle, window, cx),
        );
        let control = match block {
            Some(message) => div()
                .id(("storage-retention-block", field.index()))
                .opacity(0.5)
                .tooltip(tooltip(message))
                .child(control)
                .into_any_element(),
            None => control,
        };
        h_flex()
            .gap_3()
            .items_center()
            .child(body)
            .child(control)
            .into_any_element()
    }

    fn background_targets(&self, cx: &App) -> Vec<String> {
        let data = self.scope.read(cx).data().clone();
        let ids = match crate::settings_labs::resolve(self.scope.read(cx).search(), &data) {
            Scope::Unavailable(_) => Vec::new(),
            Scope::Environment(id) => vec![id],
            Scope::Project(ids) => ids,
            Scope::All => data
                .environments
                .iter()
                .filter(|environment| environment.connected)
                .map(|environment| environment.id.clone())
                .collect(),
        };
        ids.into_iter()
            .filter(|id| self.configs.contains_key(id))
            .collect()
    }

    fn background_target_ids(&self, cx: &App) -> Result<Vec<String>, String> {
        let data = self.writable_data(cx);
        let search = self.scope.read(cx).search();
        let in_project = matches!(
            crate::settings_labs::resolve(search, &data),
            Scope::Project(_)
        );
        let ids = match maintenance::background_reach(search, &data) {
            Reach::Inert(message) => return Err(message),
            Reach::Targets(ids) => ids,
        };
        if let Some(message) = maintenance::permission_block(&data, &ids) {
            return Err(message);
        }
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| self.configs.contains_key(id))
            .collect();
        if ids.is_empty() {
            return Err(if in_project {
                tr(
                    "Connect the selected checkouts, or update their environments, to save a project override.",
                )
            } else {
                "Loading server settings…".to_owned()
            });
        }
        Ok(ids)
    }

    fn background_managed_lock(&self, targets: &[String]) -> Option<String> {
        targets.iter().find_map(|id| {
            self.configs
                .get(id)
                .filter(|config| config.background_activity_locked())
                .map(|config| config.managed_message())
        })
    }

    /// Why the background activity controls are inert, if they are.
    fn background_block(&self, cx: &App) -> Option<String> {
        match self.background_target_ids(cx) {
            Err(message) => Some(message),
            Ok(targets) => self.background_managed_lock(&targets),
        }
    }

    fn environment_scope_id(&self, cx: &App) -> Option<String> {
        let data = self.writable_data(cx);
        match crate::settings_labs::resolve(self.scope.read(cx).search(), &data) {
            Scope::Environment(id) => Some(id),
            _ => None,
        }
    }

    fn is_environment_scope(&self, cx: &App) -> bool {
        self.environment_scope_id(cx).is_some()
    }

    /// The environment the web's `/settings/diagnostics?machine=...` link opens.
    fn diagnostics_environment(&self, cx: &App) -> Option<String> {
        let data = self.scope.read(cx).data();
        let ids = match crate::settings_labs::resolve(self.scope.read(cx).search(), data) {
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
        Self::preferred(&connected)
    }

    fn diagnostics_is_environment_scope(&self, cx: &App) -> bool {
        let data = self.scope.read(cx).data();
        let selected = match crate::settings_labs::resolve(self.scope.read(cx).search(), data) {
            Scope::Unavailable(_) => Vec::new(),
            Scope::Environment(id) => vec![id],
            Scope::Project(ids) => ids,
            Scope::All => data
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
        };
        selected.len() == 1 && self.diagnostics_environment(cx).is_some()
    }

    pub(super) fn show_diagnostics(&mut self, cx: &mut Context<Self>) {
        cx.emit(MaintenanceEvent::OpenDiagnostics {
            environment: self.diagnostics_environment(cx),
        });
    }

    /// The raw `backgroundActivity` with this tab's pending writes applied in token order.
    fn background_activity(&self, environment: &str, _cx: &App) -> Value {
        let mut activity = self
            .configs
            .get(environment)
            .map(ServerConfig::background_activity)
            .unwrap_or_else(maintenance::default_background_activity);
        let mut pending: Vec<(u64, &PendingWrite)> = self
            .pending
            .iter()
            .filter(|(_, pending)| {
                pending.environment == environment
                    && matches!(pending.value, PendingValue::BackgroundActivity(_))
            })
            .map(|(token, pending)| (*token, pending))
            .collect();
        pending.sort_by_key(|(token, _)| *token);
        for (_, pending) in pending {
            if let PendingValue::BackgroundActivity(requested) = &pending.value {
                activity = requested.clone();
            }
        }
        activity
    }

    /// The environment's decoded settings with the displayed background activity applied, which
    /// is what the web's helpers resolve and patch.
    fn background_settings(&self, environment: &str, cx: &App) -> Value {
        let mut settings = self
            .configs
            .get(environment)
            .and_then(|config| config.background_activity_settings().as_object().cloned())
            .map(Value::Object)
            .unwrap_or_else(|| json!({}));
        settings["backgroundActivity"] = self.background_activity(environment, cx);
        settings
    }

    fn background_mixed(&self, cx: &App) -> bool {
        let targets = self.background_targets(cx);
        let mut activities = targets
            .iter()
            .map(|environment| self.background_activity(environment, cx));
        let Some(first) = activities.next() else {
            return false;
        };
        activities.any(|activity| activity != first)
    }

    fn background_profile_option(&self, cx: &App) -> String {
        let Some(environment) = self.representative(cx) else {
            return "balanced".to_owned();
        };
        BackgroundActivity::profile_option(&self.background_settings(&environment, cx))
    }

    fn background_trigger_label(&self, cx: &App) -> String {
        if self.background_mixed(cx) {
            tr("Mixed")
        } else {
            tr(profile_option_label(&self.background_profile_option(cx)))
        }
    }

    fn background_description(&self, option: &str, cx: &App) -> String {
        let resolved = self
            .representative(cx)
            .map(|environment| {
                BackgroundActivity::resolve(&self.background_settings(&environment, cx))
            })
            .unwrap_or_else(|| BackgroundActivity::resolve(&json!({})));
        if option == "advanced" {
            let profile = tr(profile_label(&resolved.profile));
            return crate::localization::format("e593fe77f4223f91", &[("profile", &profile)])
                .unwrap_or(profile);
        }
        match option {
            "performance" => {
                tr("Allows scoped background probes while any subscribed client remains connected.")
            }
            "battery-saver" => {
                tr("Also pauses background probes when the host or client is on battery.")
            }
            _ => tr("Pauses probes for idle clients, locked hosts, or low power mode."),
        }
    }

    fn write_background_activity(&mut self, activity: Value, cx: &mut Context<Self>) {
        let Ok(targets) = self.background_target_ids(cx) else {
            return;
        };
        if self.background_managed_lock(&targets).is_some() {
            return;
        }
        for environment in targets {
            let Some(sender) = self.sender(&environment) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: json!({"patch": {"backgroundActivity": activity.clone()}}),
            };
            if sender.try_send(action).is_ok() {
                self.pending.insert(
                    token,
                    PendingWrite {
                        environment: environment.clone(),
                        value: PendingValue::BackgroundActivity(activity.clone()),
                    },
                );
            } else {
                self.report(
                    &environment,
                    "the connection is unavailable.".to_owned(),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn write_background_patch(&mut self, patch: Value, cx: &mut Context<Self>) {
        if let Some(activity) = patch.get("backgroundActivity") {
            self.write_background_activity(activity.clone(), cx);
        }
    }

    fn set_background_profile(&mut self, profile: &str, cx: &mut Context<Self>) {
        self.write_background_activity(BackgroundActivity::profile_activity(profile), cx);
    }

    fn set_shared_policy(&mut self, profile: &str, cx: &mut Context<Self>) {
        let Some(environment) = self.representative(cx) else {
            return;
        };
        let settings = self.background_settings(&environment, cx);
        self.write_background_activity(
            BackgroundActivity::shared_policy_activity(&settings, profile),
            cx,
        );
    }

    fn reset_background_activity(&mut self, cx: &mut Context<Self>) {
        self.write_background_activity(maintenance::default_background_activity(), cx);
    }

    fn toggle_pause(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(environment) = self.representative(cx) else {
            return;
        };
        let settings = self.background_settings(&environment, cx);
        let resolved = BackgroundActivity::resolve(&settings);
        let current = match key {
            "pauseWhenHostLocked" => resolved.pause_when_host_locked,
            "pauseWhenHostLowPower" => resolved.pause_when_host_low_power,
            "pauseWhenClientLowPower" => resolved.pause_when_client_low_power,
            _ => resolved.pause_when_on_battery,
        };
        let patch = ext::override_patch(&settings, &[(key, Some(json!(!current)))]);
        self.write_background_patch(patch, cx);
    }

    fn set_interval(
        &mut self,
        field: IntervalField,
        seconds: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(environment) = self.representative(cx) else {
            return;
        };
        let settings = self.background_settings(&environment, cx);
        let resolved = BackgroundActivity::resolve(&settings);
        let current = field.seconds(&resolved);
        let millis = seconds
            .checked_mul(1000)
            .filter(|millis| *millis <= MAX_WIRE_DURATION_MILLIS);
        if let Some(millis) = millis
            && current != seconds
        {
            let patch = ext::override_patch(&settings, &[(field.key(), Some(json!(millis)))]);
            self.write_background_patch(patch, cx);
        }
        let seconds = if millis.is_some() { seconds } else { current };
        self.intervals.shown[field.index()] = seconds;
        self.intervals.inputs[field.index()].update(cx, |input, cx| {
            input.set_value(seconds.to_string(), window, cx)
        });
    }

    fn commit_interval(
        &mut self,
        field: IntervalField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(environment) = self.representative(cx) else {
            return;
        };
        let settings = self.background_settings(&environment, cx);
        let current = field.seconds(&BackgroundActivity::resolve(&settings));
        let typed = self.intervals.inputs[field.index()]
            .read(cx)
            .value()
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite());
        let seconds = typed.map_or(current, |value| ext::normalize_seconds(value, field.min()));
        self.set_interval(field, seconds, window, cx);
    }

    fn step_interval(
        &mut self,
        field: IntervalField,
        direction: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(environment) = self.representative(cx) else {
            return;
        };
        let settings = self.background_settings(&environment, cx);
        let current = field.seconds(&BackgroundActivity::resolve(&settings));
        let typed = self.intervals.inputs[field.index()]
            .read(cx)
            .value()
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite());
        let base = typed.map_or(current, |value| ext::normalize_seconds(value, field.min()));
        self.set_interval(
            field,
            base.saturating_add(direction * field.step())
                .max(field.min()),
            window,
            cx,
        );
    }

    fn sync_interval_inputs(
        &mut self,
        activity: &BackgroundActivity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for field in IntervalField::ALL {
            let value = field.seconds(activity);
            let input = &self.intervals.inputs[field.index()];
            let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
            if self.intervals.shown[field.index()] != value && !focused {
                self.intervals.shown[field.index()] = value;
                input.update(cx, |input, cx| {
                    input.set_value(value.to_string(), window, cx)
                });
            }
        }
    }

    /// `SettingResetButton`: the environment default, or the inherited value for a project
    /// override, shown only while the row's value is not already that.
    fn reset_button(
        &self,
        id: &'static str,
        key: ServerKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let targets = self.target_ids(key, cx).ok()?;
        if targets.is_empty()
            || self.managed_lock(key, &targets).is_some()
            || (key == ServerKey::ContinueThreadsAfterServerUpdate
                && !self.continuation_supported(&targets))
        {
            return None;
        }
        let data = self.writable_data(cx);
        let scope = crate::settings_labs::resolve(self.scope.read(cx).search(), &data);
        let (label, visible) = match scope {
            Scope::Project(_) if !key.project_scoped() => return None,
            Scope::Project(_) => {
                let overridden = targets.iter().any(|environment| {
                    let ids = self.project_ids(environment, cx);
                    self.configs
                        .get(environment)
                        .is_some_and(|config| config.has_override(key, &ids))
                });
                ("Reset to inherited value", overridden)
            }
            _ => {
                let representative = Self::preferred(&targets)?;
                (
                    "Reset to default",
                    self.displayed(key, &representative, cx) != key.default_value(),
                )
            }
        };
        if !visible {
            return None;
        }
        let view = cx.entity();
        Some(reset_button_labeled(
            id,
            label,
            move |_, _, cx| {
                view.update(cx, |this, cx| this.reset_server(key, cx));
            },
            window,
            cx,
        ))
    }

    /// `ScopedSwitch`: inert, at half opacity under a tooltip, when the scope, capability or
    /// managed policy does not let this app write it.
    fn server_switch(
        &self,
        id: &'static str,
        key: ServerKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let checked = self
            .representative(cx)
            .map(|environment| self.displayed(key, &environment, cx))
            .unwrap_or_else(|| key.default_value());
        let reason = match self.target_ids(key, cx) {
            Err(message) => Some(message),
            Ok(targets) => self.managed_lock(key, &targets).or_else(|| {
                (key == ServerKey::ContinueThreadsAfterServerUpdate
                    && !self.continuation_supported(&targets))
                .then(|| CONTINUE_SUPPORT.to_owned())
            }),
        };
        let control = match reason {
            None => switch(
                id,
                checked,
                Rc::new(move |_, cx| view.update(cx, |this, cx| this.toggle_server(key, cx))),
                window,
                cx,
            ),
            Some(message) => div()
                .id((id, 1usize))
                .opacity(0.5)
                .tooltip(tooltip(message))
                .child(switch(id, checked, Rc::new(|_, _| {}), window, cx))
                .into_any_element(),
        };
        tagged(id, control)
    }
    fn background_reset_button(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let targets = self.background_target_ids(cx).ok()?;
        if targets.is_empty() || self.background_managed_lock(&targets).is_some() {
            return None;
        }
        let environment = Self::preferred(&targets)?;
        if self.background_activity(&environment, cx) == maintenance::default_background_activity()
        {
            return None;
        }
        let view = cx.entity();
        Some(reset_button_labeled(
            "settings-background-activity-reset",
            "Reset background activity to default",
            move |_, _, cx| {
                view.update(cx, |this, cx| this.reset_background_activity(cx));
            },
            window,
            cx,
        ))
    }

    fn profile_select(
        &self,
        option: &str,
        label: &str,
        mixed: bool,
        block: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = "settings-background-activity-profile";
        let view = cx.entity();
        let handle = tab_stop(&ElementId::from(id), window, cx);
        let selected = if mixed {
            usize::MAX
        } else {
            profile_index(option)
        };
        let on_key = Self::background_select_keys(BackgroundMenu::Profile, selected, view.clone());
        let trigger = SelectTrigger::new(id, label, PROFILE_WIDTH, handle, on_key).debug_id(id);
        if let Some(message) = block {
            return div()
                .id((id, 1usize))
                .opacity(0.5)
                .tooltip(tooltip(message))
                .child(trigger)
                .into_any_element();
        }
        let open = self.background_menu == Some(BackgroundMenu::Profile);
        let highlighted = if open {
            self.background_highlight
        } else {
            usize::MAX
        };
        let advanced_enabled = self.is_environment_scope(cx);
        let advanced_label = if advanced_enabled {
            "Advanced"
        } else {
            "Advanced (one environment)"
        };
        let labels = vec![
            tr("Balanced").into(),
            tr("Performance").into(),
            tr("Battery saver").into(),
            tr(advanced_label).into(),
        ];
        let on_pick: PickHandler = {
            let view = view.clone();
            Rc::new(move |index, _, cx| {
                view.update(cx, |this, cx| this.pick_background_profile(index, cx))
            })
        };
        let on_hover: HoverHandler = {
            let view = view.clone();
            Rc::new(move |index, cx| {
                view.update(cx, |this, cx| {
                    if this.background_menu == Some(BackgroundMenu::Profile)
                        && this.background_highlight != index
                    {
                        this.background_highlight = index;
                        cx.notify();
                    }
                })
            })
        };
        let menu = Menu {
            id: "maintenance-background-profile-menu",
            labels,
            icons: vec![None; 4],
            headings: Vec::new(),
            descriptions: vec![None; 4],
            selected,
            highlighted,
            width: PROFILE_WIDTH,
            on_pick,
            on_hover,
        };
        Popover::new("maintenance-background-profile-popover")
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change({
                let view = view.clone();
                move |opened, _, cx| {
                    view.update(cx, |this, cx| {
                        if *opened {
                            this.background_menu = Some(BackgroundMenu::Profile);
                            this.background_highlight = selected;
                        } else if this.background_menu == Some(BackgroundMenu::Profile) {
                            this.background_menu = None;
                        }
                        cx.notify();
                    });
                }
            })
            .trigger(trigger)
            .content(move |_, _, cx| {
                select_menu_with_disabled(&menu, (!advanced_enabled).then_some(3), cx)
            })
            .into_any_element()
    }

    fn background_select_keys(
        menu: BackgroundMenu,
        selected: usize,
        view: Entity<Self>,
    ) -> KeyHandler {
        Rc::new(move |event, _, cx| {
            if !matches!(
                event.keystroke.key.as_str(),
                "enter" | "space" | "down" | "up"
            ) {
                return;
            }
            view.update(cx, |this, cx| {
                if this.background_menu == Some(menu) || this.background_block(cx).is_some() {
                    return;
                }
                this.background_menu = Some(menu);
                this.background_highlight = if selected == usize::MAX { 0 } else { selected };
                cx.stop_propagation();
                cx.notify();
            });
        })
    }

    fn background_menu_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(menu) = self.background_menu else {
            return;
        };
        if self.background_block(cx).is_some() {
            return;
        }
        let count = if menu == BackgroundMenu::Profile && self.is_environment_scope(cx) {
            4
        } else {
            3
        };
        let index = if self.background_highlight < count {
            self.background_highlight
        } else {
            0
        };
        match event.keystroke.key.as_str() {
            "down" => self.background_highlight = (index + 1) % count,
            "up" => self.background_highlight = (index + count - 1) % count,
            "home" => self.background_highlight = 0,
            "end" => self.background_highlight = count - 1,
            "enter" | "space" => match menu {
                BackgroundMenu::Profile => self.pick_background_profile(index, cx),
                BackgroundMenu::SharedPolicy => self.pick_shared_policy(index, cx),
            },
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pick_background_profile(&mut self, index: usize, cx: &mut Context<Self>) {
        self.background_menu = None;
        match index {
            0 => self.set_background_profile("balanced", cx),
            1 => self.set_background_profile("performance", cx),
            2 => self.set_background_profile("battery-saver", cx),
            3 if self.is_environment_scope(cx) => {
                self.background_dialog = true;
                self.background_highlight = 0;
            }
            _ => {}
        }
        cx.notify();
    }

    fn shared_policy_select(
        &self,
        resolved: &BackgroundActivity,
        block: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = "settings-background-shared-policy";
        let view = cx.entity();
        let handle = tab_stop(&ElementId::from(id), window, cx);
        let label = tr(profile_label(&resolved.profile));
        let selected = profile_index(&resolved.profile);
        let on_key =
            Self::background_select_keys(BackgroundMenu::SharedPolicy, selected, view.clone());
        let trigger = SelectTrigger::new(id, label, POLICY_WIDTH, handle, on_key).debug_id(id);
        if let Some(message) = block {
            return div()
                .id((id, 1usize))
                .opacity(0.5)
                .tooltip(tooltip(message))
                .child(trigger)
                .into_any_element();
        }
        let open = self.background_menu == Some(BackgroundMenu::SharedPolicy);
        let highlighted = if open {
            self.background_highlight
        } else {
            usize::MAX
        };
        let on_pick: PickHandler = {
            let view = view.clone();
            Rc::new(move |index, _, cx| {
                view.update(cx, |this, cx| this.pick_shared_policy(index, cx))
            })
        };
        let on_hover: HoverHandler = {
            let view = view.clone();
            Rc::new(move |index, cx| {
                view.update(cx, |this, cx| {
                    if this.background_menu == Some(BackgroundMenu::SharedPolicy)
                        && this.background_highlight != index
                    {
                        this.background_highlight = index;
                        cx.notify();
                    }
                })
            })
        };
        let menu = Menu {
            id: "maintenance-background-policy-menu",
            labels: vec![
                tr("Balanced").into(),
                tr("Performance").into(),
                tr("Battery saver").into(),
            ],
            icons: vec![None; 3],
            headings: Vec::new(),
            descriptions: vec![None; 3],
            selected,
            highlighted,
            width: POLICY_WIDTH,
            on_pick,
            on_hover,
        };
        Popover::new("maintenance-background-policy-popover")
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change({
                let view = view.clone();
                move |opened, _, cx| {
                    view.update(cx, |this, cx| {
                        if *opened {
                            this.background_menu = Some(BackgroundMenu::SharedPolicy);
                            this.background_highlight = selected;
                        } else if this.background_menu == Some(BackgroundMenu::SharedPolicy) {
                            this.background_menu = None;
                        }
                        cx.notify();
                    });
                }
            })
            .trigger(trigger)
            .content(move |_, _, cx| select_menu(&menu, cx))
            .into_any_element()
    }

    fn pick_shared_policy(&mut self, index: usize, cx: &mut Context<Self>) {
        self.background_menu = None;
        if let Some(profile) = ["balanced", "performance", "battery-saver"].get(index) {
            self.set_shared_policy(profile, cx);
        }
        cx.notify();
    }

    fn interval_step(
        &self,
        field: IntervalField,
        direction: i64,
        block: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!(
            "{}-{}",
            field.debug_id(),
            if direction > 0 {
                "increment"
            } else {
                "decrement"
            }
        );
        let theme = Tokens::of(cx);
        let icon = if direction > 0 {
            Icons::Plus
        } else {
            Icons::Minus
        };
        let mut button = div()
            .id(ElementId::from(SharedString::from(id.clone())))
            .debug_selector(|| id.clone())
            .size(px(26.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .text_color(theme.muted_foreground)
            .child(Icon::new(icon).size(px(14.)));
        if block {
            button = button.opacity(0.5);
        } else {
            button = button
                .cursor_pointer()
                .hover(move |style| style.bg(theme.accent))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.step_interval(field, direction, window, cx)
                }));
        }
        button.into_any_element()
    }

    fn interval_control(
        &self,
        field: IntervalField,
        block: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        let input = &self.intervals.inputs[field.index()];
        let frame = h_flex()
            .id(ElementId::from(SharedString::from(format!(
                "{}-input",
                field.debug_id()
            ))))
            .debug_selector(|| format!("{}-input", field.debug_id()))
            .w(px(INTERVAL_WIDTH))
            .h(px(28.))
            .items_center()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.input)
            .bg(background)
            .text_size(px(14.))
            .child(self.interval_step(field, -1, block.is_some(), cx))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(input)
                        .appearance(false)
                        .bordered(false)
                        .disabled(block.is_some())
                        .h(px(26.))
                        .px_0(),
                ),
            )
            .child(self.interval_step(field, 1, block.is_some(), cx));
        h_flex()
            .items_center()
            .gap_2()
            .when(block.is_some(), |control| control.opacity(0.5))
            .child(frame)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("seconds")),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn pause_row(
        &self,
        key: &'static str,
        label: &'static str,
        id: &'static str,
        value: bool,
        block: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let toggle: Toggle = if block.is_some() {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| view.update(cx, |this, cx| this.toggle_pause(key, cx)))
        };
        let control = tagged(id, switch(id, value, toggle, window, cx));
        let control = match block {
            Some(message) => div()
                .id((id, 2usize))
                .opacity(0.5)
                .tooltip(tooltip(message))
                .child(control)
                .into_any_element(),
            None => control,
        };
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_3()
            .child(div().text_sm().child(label))
            .child(control)
            .into_any_element()
    }

    fn background_dialog_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(environment) = self.environment_scope_id(cx) else {
            return div().into_any_element();
        };
        let settings = self.background_settings(&environment, cx);
        let resolved = BackgroundActivity::resolve(&settings);
        self.sync_interval_inputs(&resolved, window, cx);
        let block = self.background_block(cx);
        let mut rows = vec![
            row(
                tr("Shared policy"),
                tr("Controls whether background work may run after a subscribed interval fires."),
                None,
                self.shared_policy_select(&resolved, block.clone(), window, cx),
                true,
                cx,
            )
            .into_any_element(),
        ];
        rows.extend(IntervalField::ALL.into_iter().map(|field| {
            row(
                field.title(),
                field.description(),
                None,
                self.interval_control(field, block.clone(), cx),
                true,
                cx,
            )
            .into_any_element()
        }));
        let pause = v_flex()
            .child(self.pause_row(
                "pauseWhenHostLocked",
                "Pause when host is locked",
                "settings-background-pause-host-locked",
                resolved.pause_when_host_locked,
                block.clone(),
                window,
                cx,
            ))
            .child(self.pause_row(
                "pauseWhenHostLowPower",
                "Pause on host low power",
                "settings-background-pause-host-low-power",
                resolved.pause_when_host_low_power,
                block.clone(),
                window,
                cx,
            ))
            .child(self.pause_row(
                "pauseWhenClientLowPower",
                "Pause on client low power",
                "settings-background-pause-client-low-power",
                resolved.pause_when_client_low_power,
                block.clone(),
                window,
                cx,
            ))
            .child(self.pause_row(
                "pauseWhenOnBattery",
                "Pause on battery",
                "settings-background-pause-on-battery",
                resolved.pause_when_on_battery,
                block.clone(),
                window,
                cx,
            ));
        let body = vec![
            group(rows, cx)
                .on_key_down(cx.listener(|this, event, _, cx| this.background_menu_key(event, cx)))
                .into_any_element(),
            group(vec![pause.into_any_element()], cx).into_any_element(),
        ];
        let view = cx.entity();
        let (reset, done, dismiss) = (view.clone(), view.clone(), view);
        let reset_action = reset.clone();
        let reset = button(
            "settings-background-reset-all",
            Variant::Outline,
            block.is_none(),
            cx,
        )
        .debug_selector(|| "settings-background-reset-all".to_owned())
        .child(tr("Reset all"))
        .when(block.is_none(), |button| {
            button.on_click(move |_, _, cx| {
                reset_action.update(cx, |this, cx| this.reset_background_activity(cx))
            })
        });
        let done_action = done.clone();
        let done = button("settings-background-done", Variant::Primary, true, cx)
            .debug_selector(|| "settings-background-done".to_owned())
            .child(tr("Done"))
            .on_click(move |_, _, cx| {
                done_action.update(cx, |this, cx| {
                    this.background_dialog = false;
                    this.background_menu = None;
                    cx.notify();
                })
            });
        dialog_of(
            "background-activity-dialog",
            576.,
            "Background Activity",
            "Tune the shared power policy and the background intervals that feed it.",
            body,
            vec![reset.into_any_element(), done.into_any_element()],
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.background_dialog = false;
                    this.background_menu = None;
                    cx.notify();
                })
            },
            cx,
        )
    }

    /// The advanced background activity dialog, above the Settings route.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.background_dialog {
            if !self.is_environment_scope(cx) || self.background_target_ids(cx).is_err() {
                self.background_dialog = false;
                self.background_menu = None;
            }
        }
        let background = self
            .background_dialog
            .then(|| self.background_dialog_view(window, cx));
        if self.reclaim_confirm.is_some() && self.reclaim_dialog(window, cx).is_none() {
            self.reclaim_confirm = None;
        }
        let reclaim = self.reclaim_dialog(window, cx);
        match (background, reclaim) {
            (Some(background), Some(reclaim)) => Some(
                div()
                    .absolute()
                    .inset_0()
                    .child(background)
                    .child(reclaim)
                    .into_any_element(),
            ),
            (Some(background), None) => Some(background),
            (None, Some(reclaim)) => Some(reclaim),
            (None, None) => None,
        }
    }

    fn cleanup_has_rules(&self, cx: &App) -> bool {
        self.cleanup_run_supported(cx).iter().any(|id| {
            self.configs
                .get(id)
                .is_some_and(|config| config.has_cleanup_rules())
        })
    }

    fn cleanup_allowed(&self, environment: &str, cx: &App) -> bool {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .is_some_and(|candidate| candidate.permission.grants(ScopeRequirement::SettingsWrite))
    }

    fn run_cleanup(&mut self, cx: &mut Context<Self>) {
        if !self.cleanup_requests.is_empty() || !self.cleanup_has_rules(cx) {
            return;
        }
        let mut sent = 0;
        for environment in self.cleanup_run_supported(cx) {
            if !self.cleanup_allowed(&environment, cx) {
                continue;
            }
            let Some(sender) = self.sender(&environment) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::RunStorageCleanup,
                payload: json!({}),
            };
            if sender.try_send(action).is_ok() {
                self.cleanup_requests.insert(token, environment);
                sent += 1;
            } else {
                self.cleanup_failed(
                    &environment,
                    "the connection is unavailable.".to_owned(),
                    cx,
                );
            }
        }
        if sent > 0 {
            cx.notify();
        }
    }

    fn cleanup_counts(report: &StorageCleanupReport) -> String {
        let mut text = format!(
            "{} removed, {} kept",
            report.counts.removed, report.counts.kept
        );
        if report.counts.failed > 0 {
            text.push_str(&format!(", {} failed", report.counts.failed));
        }
        text
    }

    fn cleanup_last_run_description(&self, environment: &str, _cx: &App) -> String {
        let report = match self.cleanup_reports.get(environment) {
            Some(CleanupReportState::Loaded(Some(report))) => report,
            Some(CleanupReportState::Loaded(None)) | None => {
                return tr("Cleanup hasn't run yet.");
            }
            Some(CleanupReportState::Loading) => return tr("Loading last run…"),
            Some(CleanupReportState::Failed) => {
                return tr("Could not load the last run.");
            }
        };
        let when = crate::settings_scheduled_tasks::relative_label(
            Some(&report.finished_at),
            crate::auth::now_ms() as i64,
        );
        let bytes = crate::clone_flow::format_bytes(report.bytes_freed);
        if report.counts.failed > 0 {
            format!(
                "Last run {when}. {bytes} recovered. {} {} couldn't be removed.",
                report.counts.failed,
                if report.counts.failed == 1 {
                    "item"
                } else {
                    "items"
                }
            )
        } else {
            format!("Last run {when}. {bytes} recovered.")
        }
    }

    fn cleanup_last_run_summary(&self, cx: &App) -> String {
        let entries: Vec<(String, String)> = self
            .cleanup_run_supported(cx)
            .into_iter()
            .filter_map(|environment| {
                let Some(CleanupReportState::Loaded(Some(report))) =
                    self.cleanup_reports.get(&environment)
                else {
                    return None;
                };
                Some((
                    self.environment_label(&environment, cx),
                    Self::cleanup_counts(report),
                ))
            })
            .collect();
        let Some(first) = entries.first() else {
            return String::new();
        };
        let machine_count = self.scoped_connected(cx).len();
        if machine_count <= 1 {
            return first.1.clone();
        }
        if entries.len() == machine_count && entries.iter().all(|(_, counts)| counts == &first.1) {
            return format!("{} on every machine", first.1);
        }
        entries
            .into_iter()
            .map(|(label, counts)| format!("{label}: {counts}"))
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn cleanup_entry_row(
        &self,
        entry: &StorageCleanupEntry,
        environment: &str,
        environment_label: &str,
        index: usize,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let name = match entry.kind.as_str() {
            "worktree" => {
                let name = if entry.thread_id.is_some() {
                    entry
                        .path
                        .as_deref()
                        .and_then(|path| {
                            path.split(['/', '\\'])
                                .filter(|segment| !segment.is_empty())
                                .next_back()
                        })
                        .map(str::to_owned)
                } else {
                    entry.path.clone()
                };
                name.unwrap_or_else(|| tr("Worktrees"))
            }
            "logs" => tr("Rotated logs"),
            _ => tr("Browser artifacts"),
        };
        let reason = div()
            .text_color(if entry.outcome == "failed" {
                theme.destructive
            } else {
                theme.muted_foreground
            })
            .child(entry.reason.clone());
        let mut details = v_flex()
            .gap_1()
            .pl_3()
            .border_l_1()
            .border_color(theme.border);
        let detail = |label: &str, value: String| {
            h_flex()
                .gap_3()
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(label.to_owned()),
                )
                .child(div().text_color(theme.foreground).child(value))
                .into_any_element()
        };
        details = details.child(detail("Machine", environment_label.to_owned()));
        if let Some(project) = &entry.project_path {
            details = details.child(detail("Project", project.clone()));
        }
        if let Some(path) = &entry.path {
            details = details.child(detail("Folder", path.clone()));
        }
        if let Some(thread) = &entry.thread_title {
            details = details.child(detail("Thread", thread.clone()));
        }
        let description = v_flex()
            .gap_2()
            .child(reason)
            .child(details)
            .into_any_element();
        let show_amount =
            entry.outcome == "removed" || (entry.outcome == "kept" && entry.bytes.is_some());
        let mut amounts = Vec::new();
        if show_amount {
            if entry.kind != "worktree"
                && let Some(files) = entry.files
            {
                amounts.push(format!(
                    "{files} {}",
                    if files == 1 { "file" } else { "files" }
                ));
            }
            if let Some(bytes) = entry.bytes {
                amounts.push(crate::clone_flow::format_bytes(bytes.max(0.) as u64));
            }
        }
        let control = div()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(amounts.join(" · "))
            .into_any_element();
        let selector = format!("settings-cleanup-entry-{environment}-{index}");
        div()
            .debug_selector(move || selector.clone())
            .child(row(name, description, None, control, wide, cx))
            .into_any_element()
    }

    fn cleanup_results(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for environment in self.cleanup_run_supported(cx) {
            let Some(CleanupReportState::Loaded(Some(report))) =
                self.cleanup_reports.get(&environment)
            else {
                continue;
            };
            let label = self.environment_label(&environment, cx);
            for (index, entry) in report.entries.iter().enumerate() {
                rows.push(self.cleanup_entry_row(
                    entry,
                    &environment,
                    &label,
                    index,
                    self.wide,
                    cx,
                ));
            }
            if report.omitted_count > 0 {
                rows.push(
                    note_row(
                        format!(
                            "{label}: {} more {}.",
                            report.omitted_count,
                            if report.omitted_count == 1 {
                                "result"
                            } else {
                                "results"
                            }
                        ),
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            if report.entries.is_empty() && report.omitted_count == 0 {
                rows.push(
                    note_row(format!("{label}: Nothing needed cleanup."), true, cx)
                        .into_any_element(),
                );
            }
        }
        rows
    }

    fn cleanup_section(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let supported = self.cleanup_run_supported(cx);
        if supported.is_empty() {
            return None;
        }
        let has_rules = self.cleanup_has_rules(cx);
        let any_allowed = supported
            .iter()
            .any(|environment| self.cleanup_allowed(environment, cx));
        let pending = !self.cleanup_requests.is_empty();
        let description = if !has_rules {
            div()
                .child(tr("Turn on a cleanup rule to use this."))
                .into_any_element()
        } else {
            let mut lines = Vec::new();
            for environment in &supported {
                let prefix = if supported.len() > 1 {
                    format!("{}: ", self.environment_label(environment, cx))
                } else {
                    String::new()
                };
                lines.push(
                    div()
                        .child(format!(
                            "{prefix}{}",
                            self.cleanup_last_run_description(environment, cx)
                        ))
                        .into_any_element(),
                );
            }
            v_flex().children(lines).into_any_element()
        };
        let enabled = !pending && has_rules && any_allowed;
        let mut delete = button("settings-storage-delete-now", Variant::Outline, enabled, cx)
            .debug_selector(|| "settings-storage-delete-now".to_owned())
            .child(if pending {
                tr("Deleting…")
            } else {
                tr("Delete now")
            });
        if enabled {
            delete = delete.on_click(cx.listener(|this, _, _, cx| this.run_cleanup(cx)));
        }
        let mut rows = vec![
            row(
                tr("Delete now"),
                description,
                None,
                delete.into_any_element(),
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        if supported.iter().any(|environment| {
            matches!(
                self.cleanup_reports.get(environment),
                Some(CleanupReportState::Loaded(Some(_)))
            )
        }) {
            let summary = self.cleanup_last_run_summary(cx);
            let results = self.cleanup_results(cx);
            rows.push(self.last_run_disclosure(summary, results, _window, cx));
        }
        Some(section(tr("Cleanup"), group(rows, cx)).into_any_element())
    }

    fn last_run_disclosure(
        &self,
        summary: String,
        results: Vec<AnyElement>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let open = self.last_run_open;
        let view = cx.entity();
        let chevron = Icon::new(IconName::ChevronRight).size(px(14.));
        let chevron = if open {
            chevron.rotate(gpui::radians(std::f32::consts::FRAC_PI_2))
        } else {
            chevron
        };
        let trigger = h_flex()
            .id("settings-storage-last-run")
            .debug_selector(|| "settings-storage-last-run".to_owned())
            .min_h(px(40.))
            .w_full()
            .items_center()
            .gap(px(6.))
            .px_4()
            .when(!open, |trigger| trigger.rounded_b(px(12.)))
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .cursor_pointer()
            .hover(move |style| style.text_color(theme.foreground))
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.last_run_open = !this.last_run_open;
                    cx.notify();
                })
            })
            .child(div().flex_shrink_0().child(chevron))
            .child(tr("Last run"))
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(summary),
            );
        let mut panel = v_flex()
            .border_t_1()
            .border_color(theme.border.opacity(0.5));
        for (index, result) in results.into_iter().enumerate() {
            if index > 0 {
                panel = panel.child(div().h(px(1.)).w_full().bg(theme.border.opacity(0.5)));
            }
            panel = panel.child(result);
        }
        v_flex()
            .child(trigger)
            .when(open, |disclosure| disclosure.child(panel))
            .into_any_element()
    }

    fn database_recommendations(&self, cx: &App) -> Vec<DatabaseRecommendation> {
        let mut recommendations = Vec::new();
        for environment in self.database_supported(cx) {
            if self.dismissed_databases.contains(&environment) {
                continue;
            }
            let Some(DatabaseReadState::Loaded(Some(status))) =
                self.database_storage.get(&environment)
            else {
                continue;
            };
            if !status.should_recommend() {
                continue;
            }
            let permission = self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .find(|candidate| candidate.id == environment)
                .is_some_and(|candidate| candidate.permission.grants_named("environment:maintain"));
            recommendations.push(DatabaseRecommendation {
                label: self.environment_label(&environment, cx),
                reclaimable: status.can_reclaim && permission,
                environment,
                status: status.clone(),
            });
        }
        recommendations.sort_by(|left, right| {
            right
                .status
                .reclaimable_bytes
                .partial_cmp(&left.status.reclaimable_bytes)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        recommendations
    }

    fn dismiss_database(&mut self, environment: &str, cx: &mut Context<Self>) {
        self.dismissed_databases.insert(environment.to_owned());
        crate::environment_prefs::update(|prefs| {
            prefs
                .dismissed_database_notices
                .insert(environment.to_owned());
        });
        if self.reclaim_confirm.as_deref() == Some(environment) {
            self.reclaim_confirm = None;
        }
        cx.notify();
    }

    fn dismiss_database_button(&self, environment: &str, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("settings-database-dismiss-{environment}");
        let selector = id.clone();
        let environment = environment.to_owned();
        xs_button(id, Variant::Ghost, true, cx)
            .debug_selector(move || selector.clone())
            .child(tr("Dismiss"))
            .on_click(cx.listener(move |this, _, _, cx| this.dismiss_database(&environment, cx)))
            .into_any_element()
    }

    fn reclaim_row(
        &self,
        recommendation: &DatabaseRecommendation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let DatabaseRecommendation {
            environment,
            label,
            status,
            ..
        } = recommendation;
        let amount = format_gib(status.reclaimable_bytes);
        let minutes = status.reclaim_minutes();
        let restarting = self.reclaim_busy(environment, status);
        let description = match &status.reclaim_failure {
            Some(reason) => format!("The last attempt failed: {reason}"),
            None => format!("Restarts T3 Code there. It will be offline for about {minutes} min."),
        };
        let id = format!("settings-database-reclaim-{environment}");
        let selector = id.clone();
        let environment_for_click = environment.clone();
        let mut reclaim = xs_button(id, Variant::Outline, !restarting, cx)
            .debug_selector(move || selector.clone())
            .child(if restarting {
                tr("Restarting…")
            } else {
                tr("Reclaim")
            });
        if !restarting {
            reclaim = reclaim.on_click(cx.listener(move |this, _, _, cx| {
                this.reclaim_confirm = Some(environment_for_click.clone());
                cx.notify();
            }));
        }
        let control = h_flex()
            .gap_1()
            .child(reclaim)
            .child(self.dismiss_database_button(environment, cx))
            .into_any_element();
        row(
            format!("{amount} on {label}"),
            description,
            None,
            control,
            self.wide,
            cx,
        )
        .into_any_element()
    }

    fn compact_row(
        &self,
        recommendation: &DatabaseRecommendation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let DatabaseRecommendation {
            environment,
            label,
            status,
            ..
        } = recommendation;
        let amount = format_gib(status.reclaimable_bytes);
        let command = status.compact_command.clone();
        let id = format!("settings-database-copy-{environment}");
        let selector = id.clone();
        let copy = xs_button(id, Variant::Outline, true, cx)
            .debug_selector(move || selector.clone())
            .child(tr("Copy command"))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    ClipboardItem::new_string(command.clone()),
                );
            }))
            .into_any_element();
        let control = h_flex()
            .gap_1()
            .child(copy)
            .child(self.dismiss_database_button(environment, cx))
            .into_any_element();
        let description = div()
            .font_family("monospace")
            .text_color(theme.foreground)
            .child(status.compact_command.clone())
            .into_any_element();
        row(
            format!("{amount} on {label}"),
            description,
            None,
            control,
            self.wide,
            cx,
        )
        .into_any_element()
    }

    fn database_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let recommendations = self.database_recommendations(cx);
        if recommendations.is_empty() {
            return None;
        }
        let description = if recommendations
            .iter()
            .all(|recommendation| recommendation.reclaimable)
        {
            "These databases still hold space freed by history cleanup."
        } else {
            "These databases still hold space freed by history cleanup. Run the command on each machine to reclaim it. It restarts the background service. Quit the desktop app first if it hosts the environment."
        };
        let mut rows = vec![
            row(
                tr("Reclaim freed database space"),
                description,
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        for recommendation in &recommendations {
            rows.push(if recommendation.reclaimable {
                self.reclaim_row(recommendation, cx)
            } else {
                self.compact_row(recommendation, cx)
            });
        }
        Some(section(tr("Database"), group(rows, cx)).into_any_element())
    }

    fn reclaim_busy(&self, environment: &str, status: &DatabaseStorageStatus) -> bool {
        self.reclaim_requests
            .values()
            .any(|pending| pending == environment)
            || (self.reclaim_requested.contains(environment) && status.reclaim_failure.is_none())
    }

    fn reclaimable_status(&self, environment: &str, cx: &App) -> Option<&DatabaseStorageStatus> {
        if !self.active
            || self.dismissed_databases.contains(environment)
            || !self
                .configs
                .get(environment)
                .is_some_and(|config| config.database_storage)
            || !self.scoped_connected(cx).iter().any(|candidate| {
                candidate.id == environment
                    && candidate
                        .permission
                        .grants(ScopeRequirement::OrchestrationRead)
                    && candidate.permission.grants_named("environment:maintain")
            })
        {
            return None;
        }
        match self.database_storage.get(environment) {
            Some(DatabaseReadState::Loaded(Some(status)))
                if status.can_reclaim
                    && status.should_recommend()
                    && !self.reclaim_busy(environment, status) =>
            {
                Some(status)
            }
            _ => None,
        }
    }

    fn start_reclaim(&mut self, environment: &str, cx: &mut Context<Self>) {
        self.reclaim_confirm = None;
        if self.reclaimable_status(environment, cx).is_none() {
            cx.notify();
            return;
        }
        let Some(sender) = self.sender(environment) else {
            cx.notify();
            return;
        };
        self.reclaim_requested.insert(environment.to_owned());
        let token = maintenance::next_token();
        let action = Action::Call {
            token,
            call: Call::ReclaimDatabaseSpace,
            payload: json!({}),
        };
        if sender.try_send(action).is_ok() {
            self.reclaim_requests.insert(token, environment.to_owned());
        } else {
            self.reclaim_requested.remove(environment);
            self.reclaim_failed(environment, "the connection is unavailable.".to_owned(), cx);
        }
        cx.notify();
    }

    fn reclaim_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let environment = self.reclaim_confirm.clone()?;
        let status = self.reclaimable_status(&environment, cx)?;
        let label = self.environment_label(&environment, cx);
        let amount = format_gib(status.reclaimable_bytes);
        let minutes = status.reclaim_minutes();
        let title = format!("Reclaim {amount} on {label}?");
        let description = format!(
            "T3 Code on {label} stops, rebuilds its database, and starts again. It will be offline for about {minutes} min. Running agents stop when it restarts."
        );
        let view = cx.entity();
        let cancel_view = view.clone();
        let confirm_environment = environment.clone();
        let dialog = confirm_dialog(
            ConfirmSpec::titled("settings-reclaim-confirm", title, description)
                .confirm_label(tr("Restart and reclaim")),
            move |_, cx| {
                let environment = confirm_environment.clone();
                view.update(cx, |this, cx| this.start_reclaim(&environment, cx));
            },
            move |_, cx| {
                cancel_view.update(cx, |this, cx| {
                    this.reclaim_confirm = None;
                    cx.notify();
                });
            },
            window,
            cx,
        );
        Some(dialog)
    }

    fn background_row(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let option = self.background_profile_option(cx);
        let mixed = self.background_mixed(cx);
        let description = self.background_description(&option, cx);
        let block = self.background_block(cx);
        let title = h_flex()
            .items_center()
            .gap(px(6.))
            .child(tr("Background activity"))
            .child(info_tip(
                "background-activity-tip",
                "This shared policy gates background work such as Git refreshes and provider health probes after their individual intervals elapse.",
                window,
                cx,
            ));
        let trigger_label = self.background_trigger_label(cx);
        let mut control = h_flex().gap_2().items_center().child(self.profile_select(
            &option,
            &trigger_label,
            mixed,
            block.clone(),
            window,
            cx,
        ));
        if option == "advanced" && self.is_environment_scope(cx) {
            let view = cx.entity();
            let enabled = block.is_none();
            let mut button = icon_button(
                "settings-background-activity-advanced",
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(|| "settings-background-activity-advanced".to_owned())
            .tooltip(tooltip(tr("Configure background activity")))
            .child(Icon::new(Icons::Settings2).size(px(14.)));
            if enabled {
                button = button.on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.background_dialog = true;
                        this.background_menu = None;
                        cx.notify();
                    })
                });
            }
            control = control.child(button);
        }
        row(
            title,
            description,
            self.background_reset_button(window, cx),
            control.into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }

    fn artifacts_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scope =
            crate::settings_labs::resolve(self.scope.read(cx).search(), self.scope.read(cx).data());
        if matches!(scope, Scope::Project(_) | Scope::Unavailable(_)) {
            return None;
        }
        if !self.storage_cleanup_supported(cx) {
            return Some(
                section(
                    tr("Artifacts and logs"),
                    group(
                        vec![
                            note_row(
                                tr("Update the selected environments to use storage cleanup, or choose a machine that supports it."),
                                true,
                                cx,
                            )
                            .into_any_element(),
                        ],
                        cx,
                    ),
                )
                .into_any_element(),
            );
        }
        let mut rows = Vec::new();
        for field in RetentionField::ALL {
            let status = self
                .retention_mixed(field, cx)
                .then(|| SharedString::from(tr("Mixed across selected machines")));
            rows.push(
                row_with_status_reset(
                    field.title(),
                    field.description(),
                    status,
                    self.retention_reset_button(field, window, cx),
                    self.retention_control(field, window, cx),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        Some(section(tr("Artifacts and logs"), group(rows, cx)).into_any_element())
    }
}

fn profile_index(profile: &str) -> usize {
    match profile {
        "performance" => 1,
        "battery-saver" => 2,
        "advanced" => 3,
        _ => 0,
    }
}

impl Render for MaintenancePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.wide;
        self.sync_retention_inputs(window, cx);
        let rows = |items: Vec<gpui::Div>| -> Vec<AnyElement> {
            items
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };
        let updates = group(
            rows(vec![
                row(
                    tr("Check provider versions"),
                    tr(
                        "Check installed provider CLIs for newer available versions and fetch model catalog updates. When off, new models may not appear.",
                    ),
                    self.reset_button(
                        "settings-provider-update-checks-reset",
                        ServerKey::EnableProviderUpdateChecks,
                        window,
                        cx,
                    ),
                    self.server_switch(
                        "settings-provider-update-checks",
                        ServerKey::EnableProviderUpdateChecks,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                row_with_status_reset(
                    "Continue threads after restarts",
                    "Automatically resume interrupted threads after an update, crash, or machine restart on the selected environments.",
                    self.continuation_status(cx),
                    self.reset_button(
                        "settings-continue-threads-reset",
                        ServerKey::ContinueThreadsAfterServerUpdate,
                        window,
                        cx,
                    ),
                    self.server_switch(
                        "settings-continue-threads-after-server-update",
                        ServerKey::ContinueThreadsAfterServerUpdate,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
            ]),
            cx,
        );
        let background = group(
            vec![
                self.background_row(window, cx),
                row(
                    tr("Keep awake while agents work"),
                    tr("Stop the computer from going to sleep while agents are working, and let it sleep once they finish. Closing a laptop lid still puts it to sleep."),
                    self.reset_button(
                        "settings-keep-awake-while-agents-work-reset",
                        ServerKey::KeepAwakeWhileAgentsWork,
                        window,
                        cx,
                    ),
                    self.server_switch(
                        "settings-keep-awake-while-agents-work",
                        ServerKey::KeepAwakeWhileAgentsWork,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );
        let diagnostics =
            group(
                vec![row(
                tr("Diagnostics"),
                if self.diagnostics_is_environment_scope(cx) {
                    "Inspect processes, resource use, and logs on this environment."
                } else {
                    "Inspect processes, resource use, and logs on one environment at a time."
                },
                None,
                button("settings-view-diagnostics", Variant::Outline, true, cx)
                    .debug_selector(|| "settings-view-diagnostics".to_owned())
                    .child(tr("View diagnostics"))
                    .on_click(cx.listener(|this, _, _, cx| this.show_diagnostics(cx)))
                    .into_any_element(),
                wide,
                cx,
            )
            .into_any_element()],
                cx,
            );
        let mut sections = vec![
            section(tr("Updates"), updates).into_any_element(),
            section(tr("Background activity"), background).into_any_element(),
        ];
        sections.extend(self.artifacts_section(window, cx));
        sections.extend(self.cleanup_section(window, cx));
        sections.extend(self.database_section(cx));
        sections.push(section(tr("Diagnostics"), diagnostics).into_any_element());
        v_flex()
            .w_full()
            .gap_8()
            .on_key_down(cx.listener(|this, event, _, cx| this.background_menu_key(event, cx)))
            .children(sections)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData, ScopeSearch};
    use gpui::{EntityInputHandler, Modifiers};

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

    fn data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    struct Host {
        panel: Entity<MaintenancePanel>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div()
                .absolute()
                .inset_0()
                .child(self.panel.clone())
                .children(overlay)
        }
    }

    fn open_panel(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
        configs: Vec<(&str, Value)>,
        search: ScopeSearch,
    ) -> (
        Entity<MaintenancePanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        open_panel_with_configs(
            cx,
            data,
            configs
                .into_iter()
                .map(|(id, settings)| (id, json!({"settings": settings})))
                .collect(),
            search,
        )
    }

    fn open_panel_with_configs(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
        configs: Vec<(&str, Value)>,
        search: ScopeSearch,
    ) -> (
        Entity<MaintenancePanel>,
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
            let panel = cx.new(|cx| MaintenancePanel::new(actions.clone(), scope, window, cx));
            Host { panel }
        });
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                for (id, config) in configs {
                    panel
                        .configs
                        .insert(id.to_owned(), ServerConfig::from_config(&config));
                }
                panel.set_active(true, cx);
            });
        });
        draw(&mut cx);
        (panel, calls, cx)
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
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

    fn updates(calls: &async_channel::Receiver<Action>) -> Vec<(u64, Value)> {
        let mut updates = Vec::new();
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call: Call::UpdateSettings,
                payload,
            } = action
            {
                updates.push((token, payload));
            }
        }
        updates
    }

    fn take_calls(calls: &async_channel::Receiver<Action>) -> Vec<(u64, Call, Value)> {
        let mut taken = Vec::new();
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call,
                payload,
            } = action
            {
                taken.push((token, call, payload));
            }
        }
        taken
    }

    fn permission(scopes: &[&str]) -> PermissionState {
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
            scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        ))
    }

    fn storage_config(settings: Value, cleanup_run: bool, database: bool) -> Value {
        json!({
            "settings": settings,
            "environment": {"capabilities": {
                "storageCleanup": true,
                "storageCleanupRun": cleanup_run,
                "databaseStorage": database,
            }}
        })
    }

    fn advanced_settings() -> Value {
        json!({"backgroundActivity": {
            "schemaVersion": 1,
            "profile": "custom",
            "baseProfile": "balanced",
            "overrides": {
                "automaticGitFetchInterval": 45000,
                "pauseWhenOnBattery": true,
            },
        }})
    }

    #[gpui::test]
    fn server_switches_toggle_and_reset_on_the_selected_environment(cx: &mut gpui::TestAppContext) {
        const LINKED: &str = "maintenance-server-switches-linked";
        let (sender, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(LINKED, Some(sender));
        let permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        let (panel, primary_calls, ref mut cx) = open_panel(
            cx,
            data(vec![
                environment("primary", permission.clone()),
                environment(LINKED, permission),
            ]),
            vec![("primary", json!({}))],
            ScopeSearch::default().select_environment(LINKED),
        );
        let (load, _) = super::super::test_support::expect_call(&linked_calls, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    load,
                    CallEvent::Done(json!({
                        "environment": {"capabilities": {"threadRestartContinuation": true}},
                        "settings": {},
                    })),
                    cx,
                );
            });
        });
        draw(cx);

        for (key, control, reset) in [
            (
                ServerKey::EnableProviderUpdateChecks,
                "settings-provider-update-checks",
                "settings-provider-update-checks-reset",
            ),
            (
                ServerKey::ContinueThreadsAfterServerUpdate,
                "settings-continue-threads-after-server-update",
                "settings-continue-threads-reset",
            ),
            (
                ServerKey::KeepAwakeWhileAgentsWork,
                "settings-keep-awake-while-agents-work",
                "settings-keep-awake-while-agents-work-reset",
            ),
        ] {
            assert!(cx.debug_bounds(reset).is_none());
            click(cx, control);
            let [(token, patch)] = updates(&linked_calls).try_into().unwrap();
            assert_eq!(patch, json!({"patch": {key.wire(): false}}));
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.on_call(token, CallEvent::Done(json!({key.wire(): false})), cx);
                });
            });
            draw(cx);

            click(cx, reset);
            let [(token, patch)] = updates(&linked_calls).try_into().unwrap();
            assert_eq!(patch, json!({"patch": {key.wire(): true}}));
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.on_call(
                        token,
                        CallEvent::Failed("Settings write rejected".into()),
                        cx,
                    );
                    assert!(!panel.displayed(key, LINKED, cx));
                    assert!(panel.displayed(key, "primary", cx));
                });
            });
            draw(cx);
            assert!(cx.debug_bounds(reset).is_some());

            click(cx, reset);
            let [(token, patch)] = updates(&linked_calls).try_into().unwrap();
            assert_eq!(patch, json!({"patch": {key.wire(): true}}));
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.on_call(token, CallEvent::Done(json!({key.wire(): true})), cx);
                });
            });
            draw(cx);
            assert!(cx.debug_bounds(reset).is_none());
        }
        assert!(primary_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(LINKED, None);
    }

    #[gpui::test]
    fn profile_select_writes_the_profile_and_reset_restores_the_default(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = data(vec![environment(
            "primary",
            PermissionState::granted(ScopeRequirement::SettingsWrite),
        )]);
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data,
            vec![("primary", json!({}))],
            ScopeSearch::default().select_environment("primary"),
        );

        click(cx, "settings-background-activity-profile");
        assert!(
            cx.debug_bounds("maintenance-background-profile-menu-1")
                .is_some()
        );
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        draw(cx);

        let writes = updates(&calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(
            writes[0].1,
            json!({"patch": {"backgroundActivity": {
                "schemaVersion": 1,
                "profile": "performance",
                "overrides": {},
            }}})
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    writes[0].0,
                    CallEvent::Done(json!({"backgroundActivity": {
                        "schemaVersion": 1,
                        "profile": "performance",
                        "overrides": {},
                    }})),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "settings-background-activity-reset");
        let resets = updates(&calls);
        assert_eq!(resets.len(), 1);
        assert_ne!(resets[0].0, writes[0].0);
        assert_eq!(
            resets[0].1,
            json!({"patch": {"backgroundActivity": {
                "schemaVersion": 1,
                "profile": "balanced",
                "overrides": {},
            }}})
        );
    }

    #[gpui::test]
    fn advanced_dialog_drives_policy_intervals_and_pause_switches(cx: &mut gpui::TestAppContext) {
        let data = data(vec![environment(
            "primary",
            PermissionState::granted(ScopeRequirement::SettingsWrite),
        )]);
        let (_panel, calls, ref mut cx) = open_panel(
            cx,
            data,
            vec![("primary", advanced_settings())],
            ScopeSearch::default().select_environment("primary"),
        );

        click(cx, "settings-background-activity-advanced");
        assert!(cx.debug_bounds("settings-background-done").is_some());

        click(cx, "settings-background-shared-policy");
        click(cx, "maintenance-background-policy-menu-1");
        let writes = updates(&calls);
        assert_eq!(
            writes.last().unwrap().1["patch"]["backgroundActivity"],
            json!({
                "schemaVersion": 1,
                "profile": "custom",
                "baseProfile": "performance",
                "overrides": {
                    "automaticGitFetchInterval": 45000,
                    "pauseWhenOnBattery": true,
                },
            })
        );

        click(cx, "settings-background-git-fetch-increment");
        let writes = updates(&calls);
        let activity = &writes.last().unwrap().1["patch"]["backgroundActivity"];
        assert_eq!(activity["baseProfile"], "performance");
        assert_eq!(activity["overrides"]["automaticGitFetchInterval"], 50000);

        click(cx, "settings-background-pause-on-battery");
        let writes = updates(&calls);
        let activity = &writes.last().unwrap().1["patch"]["backgroundActivity"];
        assert_eq!(activity["overrides"]["pauseWhenOnBattery"], false);

        click(cx, "settings-background-provider-health-increment");
        let writes = updates(&calls);
        assert_eq!(
            writes.last().unwrap().1["patch"]["backgroundActivity"]["overrides"]["providerHealthRefreshInterval"],
            90000
        );

        click(cx, "settings-background-host-active-decrement");
        let writes = updates(&calls);
        assert_eq!(
            writes.last().unwrap().1["patch"]["backgroundActivity"]["overrides"]["hostPowerMonitorActiveInterval"],
            25000
        );

        click(cx, "settings-background-host-idle-increment");
        let writes = updates(&calls);
        assert_eq!(
            writes.last().unwrap().1["patch"]["backgroundActivity"]["overrides"]["hostPowerMonitorIdleInterval"],
            150000
        );

        click(cx, "settings-background-reset-all");
        assert_eq!(
            updates(&calls).last().unwrap().1["patch"]["backgroundActivity"],
            json!({"schemaVersion": 1, "profile": "balanced", "overrides": {}})
        );

        click(cx, "settings-background-done");
        assert!(cx.debug_bounds("settings-background-done").is_none());
    }

    #[gpui::test]
    fn interval_input_commits_on_enter(cx: &mut gpui::TestAppContext) {
        let data = data(vec![environment(
            "primary",
            PermissionState::granted(ScopeRequirement::SettingsWrite),
        )]);
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data,
            vec![("primary", advanced_settings())],
            ScopeSearch::default().select_environment("primary"),
        );

        click(cx, "settings-background-activity-advanced");
        click(cx, "settings-background-git-fetch-input");
        let input = cx.update(|_, cx| panel.read(cx).intervals.inputs[0].clone());
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, "12", window, cx);
            });
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        draw(cx);

        let writes = updates(&calls);
        assert_eq!(
            writes.last().unwrap().1["patch"]["backgroundActivity"]["overrides"]["automaticGitFetchInterval"],
            12000
        );

        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, "1e100", window, cx);
            });
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        draw(cx);

        assert!(updates(&calls).is_empty());
        assert_eq!(cx.update(|_, cx| input.read(cx).value().to_string()), "12");
    }

    #[gpui::test]
    fn mixed_profiles_and_denied_permissions_are_honest(cx: &mut gpui::TestAppContext) {
        let permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        let mixed_data = data(vec![
            environment("primary", permission.clone()),
            environment("other", permission),
        ]);
        let (panel, _calls, ref mut cx) = open_panel(
            cx,
            mixed_data,
            vec![
                ("primary", json!({})),
                (
                    "other",
                    json!({"backgroundActivity": {
                        "schemaVersion": 1,
                        "profile": "battery-saver",
                        "overrides": {},
                    }}),
                ),
            ],
            ScopeSearch::default(),
        );
        let (mixed, label) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.background_mixed(cx),
                panel.background_trigger_label(cx),
            )
        });
        assert!(mixed);
        assert_eq!(label, "Mixed");
        {
            let _german = crate::localization::test_locale("de");
            assert_eq!(
                cx.update(|_, cx| panel.read(cx).background_trigger_label(cx)),
                "Gemischt"
            );
        }

        let denied = data(vec![environment("primary", PermissionState::denied())]);
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            denied,
            vec![("primary", advanced_settings())],
            ScopeSearch::default().select_environment("primary"),
        );
        let block = cx.update(|_, cx| panel.read(cx).background_block(cx));
        assert!(block.is_some_and(|message| message.contains("lacks permission")));
        click(cx, "settings-background-activity-profile");
        assert!(
            cx.debug_bounds("maintenance-background-profile-menu-0")
                .is_none()
        );
        click(cx, "settings-background-activity-advanced");
        assert!(cx.debug_bounds("settings-background-done").is_none());
        assert!(updates(&calls).is_empty());
    }

    fn feed_settings(
        cx: &mut gpui::VisualTestContext,
        panel: &Entity<MaintenancePanel>,
        token: u64,
        payload: &Value,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let environment = &panel.pending.get(&token).unwrap().environment;
                let mut storage = panel.configs.get(environment).unwrap().storage_cleanup();
                storage.extend(
                    payload["patch"]["storageCleanup"]
                        .as_object()
                        .unwrap()
                        .clone(),
                );
                let settings = json!({"storageCleanup": storage});
                panel.on_call(token, CallEvent::Done(settings), cx);
            });
        });
    }

    #[gpui::test]
    fn browser_and_log_retention_are_scoped_mixed_and_resettable(cx: &mut gpui::TestAppContext) {
        let permissions = permission(&["settings:write", "orchestration:read"]);
        let data = data(vec![
            environment("primary", permissions.clone()),
            environment("storage-linked", permissions),
        ]);
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("storage-linked", Some(linked_actions));
        let (panel, calls, ref mut cx) = open_panel_with_configs(
            cx,
            data,
            vec![
                (
                    "primary",
                    storage_config(
                        json!({"storageCleanup": {
                            "browserArtifactsAfterDays": 5,
                            "logsAfterDays": 7,
                            "worktreeOnDelete": true,
                        }}),
                        true,
                        false,
                    ),
                ),
                (
                    "storage-linked",
                    storage_config(
                        json!({"storageCleanup": {
                            "browserArtifactsAfterDays": 5,
                            "logsAfterDays": 9,
                        }}),
                        true,
                        false,
                    ),
                ),
            ],
            ScopeSearch::default(),
        );
        take_calls(&calls);
        take_calls(&linked_calls);

        let (browser_mixed, logs_mixed) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.retention_mixed(RetentionField::BrowserArtifacts, cx),
                panel.retention_mixed(RetentionField::Logs, cx),
            )
        });
        assert!(!browser_mixed);
        assert!(logs_mixed);

        click(cx, "settings-storage-browser-artifacts-switch");
        let primary_writes = updates(&calls);
        let linked_writes = updates(&linked_calls);
        assert_eq!(primary_writes.len(), 1);
        assert_eq!(linked_writes.len(), 1);
        for writes in [&primary_writes, &linked_writes] {
            assert_eq!(
                writes[0].1["patch"]["storageCleanup"],
                json!({"browserArtifactsAfterDays": null})
            );
        }
        feed_settings(cx, &panel, primary_writes[0].0, &primary_writes[0].1);
        feed_settings(cx, &panel, linked_writes[0].0, &linked_writes[0].1);
        assert!(cx.update(|_, cx| {
            panel.read(cx).configs["primary"].storage_cleanup()["worktreeOnDelete"] == true
        }));
        draw(cx);

        assert!(
            cx.debug_bounds("settings-storage-logs-reset").is_some(),
            "a mixed row offers reset"
        );
        click(cx, "settings-storage-logs-reset");
        let primary_resets = updates(&calls);
        let linked_resets = updates(&linked_calls);
        for writes in [&primary_resets, &linked_resets] {
            assert_eq!(
                writes[0].1["patch"]["storageCleanup"],
                json!({"logsAfterDays": null})
            );
        }
        feed_settings(cx, &panel, primary_resets[0].0, &primary_resets[0].1);
        feed_settings(cx, &panel, linked_resets[0].0, &linked_resets[0].1);
        draw(cx);

        click(cx, "settings-storage-browser-artifacts-switch");
        let input = cx.update(|_, cx| {
            panel.read(cx).retention_inputs.inputs[RetentionField::BrowserArtifacts.index()].clone()
        });
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, "12", window, cx);
            });
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        draw(cx);
        let primary_days = updates(&calls);
        let linked_days = updates(&linked_calls);
        assert_eq!(
            primary_days[0].1["patch"]["storageCleanup"]["browserArtifactsAfterDays"],
            12
        );
        assert_eq!(
            linked_days[0].1["patch"]["storageCleanup"]["browserArtifactsAfterDays"],
            12
        );
        let mut locked = storage_config(json!({}), true, false);
        locked["managedPolicy"] = json!({"lockedSettings": ["storageCleanup.logsAfterDays"]});
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_primary_config(Some(ServerConfig::from_config(&locked)), cx);
            });
        });
        draw(cx);
        click(cx, "settings-storage-logs-switch");
        assert!(updates(&calls).is_empty());
        assert!(updates(&linked_calls).is_empty());
        crate::environments::set_sender_for_test("storage-linked", None);
    }

    #[gpui::test]
    fn cleanup_reads_reports_and_runs_only_machines_that_may_write(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;

        let data = data(vec![
            environment(
                "primary",
                permission(&["settings:write", "orchestration:read"]),
            ),
            environment("cleanup-linked", permission(&["orchestration:read"])),
        ]);
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("cleanup-linked", Some(linked_actions));
        let (panel, calls, ref mut cx) = open_panel_with_configs(
            cx,
            data,
            vec![
                (
                    "primary",
                    storage_config(json!({"storageCleanup": {"logsAfterDays": 3}}), true, false),
                ),
                ("cleanup-linked", storage_config(json!({}), true, false)),
            ],
            ScopeSearch::default(),
        );
        let notices: Rc<RefCell<Vec<(String, Option<String>, bool)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let captured = notices.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, notice: &Notice, _| {
                captured.borrow_mut().push((
                    notice.title.clone(),
                    notice.description.clone(),
                    notice.error,
                ));
            })
        });
        let primary_reads = take_calls(&calls);
        let linked_reads = take_calls(&linked_calls);
        let primary_report = primary_reads
            .iter()
            .find(|(_, call, _)| *call == Call::GetStorageCleanupReport)
            .expect("primary report read")
            .0;
        assert!(
            linked_reads
                .iter()
                .any(|(_, call, _)| *call == Call::GetStorageCleanupReport)
        );
        let report = json!({
            "trigger": "manual",
            "startedAt": "2026-12-12T10:00:00.000Z",
            "finishedAt": "2026-12-12T10:00:02.000Z",
            "entries": [{
                "kind": "logs",
                "outcome": "failed",
                "reason": "File is in use.",
                "path": "logs/a.log",
                "projectPath": null,
                "threadId": null,
                "threadTitle": null,
                "bytes": 2048,
                "files": 2,
            }],
            "counts": {"removed": 1, "kept": 1, "failed": 1},
            "omittedCount": 0,
            "bytesFreed": 2048,
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(primary_report, CallEvent::Progress(report.clone()), cx);
            });
        });
        draw(cx);
        let (description, summary) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.cleanup_last_run_description("primary", cx),
                panel.cleanup_last_run_summary(cx),
            )
        });
        assert!(description.contains("2.00 KB recovered"));
        assert!(description.contains("1 item couldn't be removed."));
        assert_eq!(summary, "primary: 1 removed, 1 kept, 1 failed");

        click(cx, "settings-storage-delete-now");
        let primary_runs = take_calls(&calls);
        let linked_runs = take_calls(&linked_calls);
        assert_eq!(primary_runs.len(), 1);
        assert_eq!(primary_runs[0].1, Call::RunStorageCleanup);
        assert_eq!(primary_runs[0].2, json!({}));
        assert!(
            linked_runs.is_empty(),
            "read-only machines do not run cleanup"
        );

        let run_token = primary_runs[0].0;
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(run_token, CallEvent::Done(report), cx);
            });
        });
        draw(cx);
        assert!(notices.borrow().iter().any(|(title, description, error)| {
            title == "Cleanup failed on primary"
                && description.as_deref() == Some("File is in use.")
                && *error
        }));
        click(cx, "settings-storage-last-run");
        assert!(
            cx.debug_bounds("settings-cleanup-entry-primary-0")
                .is_some()
        );
        crate::environments::set_sender_for_test("cleanup-linked", None);
    }

    #[gpui::test]
    fn database_reclaim_requires_capability_permission_and_confirmation(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::RefCell;

        let data = data(vec![
            environment(
                "primary",
                permission(&["orchestration:read", "environment:maintain"]),
            ),
            environment("database-linked", permission(&["orchestration:read"])),
            environment("database-unsupported", permission(&["orchestration:read"])),
            environment("database-denied", PermissionState::denied()),
        ]);
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("database-linked", Some(linked_actions));
        let (denied_actions, denied_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("database-denied", Some(denied_actions));
        let (panel, calls, ref mut cx) = open_panel_with_configs(
            cx,
            data,
            vec![
                ("primary", storage_config(json!({}), false, true)),
                ("database-linked", storage_config(json!({}), false, true)),
                (
                    "database-unsupported",
                    storage_config(json!({}), false, false),
                ),
                ("database-denied", storage_config(json!({}), false, true)),
            ],
            ScopeSearch::default(),
        );
        let notices: Rc<RefCell<Vec<(String, Option<String>, bool)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let captured = notices.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, notice: &Notice, _| {
                captured.borrow_mut().push((
                    notice.title.clone(),
                    notice.description.clone(),
                    notice.error,
                ));
            })
        });
        let primary_reads = take_calls(&calls);
        let linked_reads = take_calls(&linked_calls);
        let denied_reads = take_calls(&denied_calls);
        let primary_status = primary_reads
            .iter()
            .find(|(_, call, _)| *call == Call::GetDatabaseStorage)
            .expect("primary database read")
            .0;
        let linked_status = linked_reads
            .iter()
            .find(|(_, call, _)| *call == Call::GetDatabaseStorage)
            .expect("linked database read")
            .0;
        assert!(
            !denied_reads
                .iter()
                .any(|(_, call, _)| *call == Call::GetDatabaseStorage),
            "a machine without read permission is not subscribed"
        );
        let status = |can_reclaim: bool| {
            json!({
                "databaseBytes": 4.0 * 1024.0 * 1024.0 * 1024.0,
                "reclaimableBytes": 2.0 * 1024.0 * 1024.0 * 1024.0,
                "incrementalVacuumEnabled": false,
                "compactCommand": "t3 doctor",
                "canReclaim": can_reclaim,
            })
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(primary_status, CallEvent::Progress(status(true)), cx);
                panel.on_call(linked_status, CallEvent::Progress(status(true)), cx);
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-database-reclaim-primary")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-database-reclaim-database-linked")
                .is_none()
        );
        assert!(
            cx.debug_bounds("settings-database-copy-database-linked")
                .is_some()
        );

        click(cx, "settings-database-reclaim-primary");
        assert!(cx.update(|_, cx| panel.read(cx).reclaim_confirm.is_some()));
        assert!(
            take_calls(&calls).is_empty(),
            "confirmation sends nothing yet"
        );
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).reclaim_confirm.is_none()));
        assert!(take_calls(&calls).is_empty());

        click(cx, "settings-database-reclaim-primary");
        click(cx, "settings-reclaim-confirm-confirm");
        let reclaims = take_calls(&calls);
        assert_eq!(reclaims.len(), 1);
        assert_eq!(reclaims[0].1, Call::ReclaimDatabaseSpace);
        assert_eq!(reclaims[0].2, json!({}));
        let reclaim_token = reclaims[0].0;
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    reclaim_token,
                    CallEvent::Failed("database is busy".to_owned()),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(!cx.update(|_, cx| panel.read(cx).reclaim_requested.contains("primary")));
        assert!(notices.borrow().iter().any(|(title, description, error)| {
            title == "Could not reclaim space on primary"
                && description.as_deref() == Some("database is busy")
                && *error
        }));

        let failed_status = json!({
            "databaseBytes": 4.0 * 1024.0 * 1024.0 * 1024.0,
            "reclaimableBytes": 2.0 * 1024.0 * 1024.0 * 1024.0,
            "incrementalVacuumEnabled": false,
            "compactCommand": "t3 doctor",
            "canReclaim": true,
            "reclaimFailure": "disk full",
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    primary_status,
                    CallEvent::Progress(failed_status.clone()),
                    cx,
                );
            });
        });
        draw(cx);
        let last_failure = cx.update(|_, cx| {
            panel
                .read(cx)
                .database_recommendations(cx)
                .into_iter()
                .find(|recommendation| recommendation.environment == "primary")
                .and_then(|recommendation| recommendation.status.reclaim_failure)
        });
        assert_eq!(last_failure.as_deref(), Some("disk full"));

        click(cx, "settings-database-reclaim-primary");
        click(cx, "settings-reclaim-confirm-confirm");
        let reclaims = take_calls(&calls);
        assert_eq!(reclaims.len(), 1);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(reclaims[0].0, CallEvent::Done(Value::Null), cx);
            });
        });
        draw(cx);
        assert!(notices.borrow().iter().any(|(title, description, error)| {
            title == "Reclaiming 2.0 GiB on primary"
                && description.as_deref()
                    == Some("T3 Code there restarts and is back in about 1 min.")
                && !*error
        }));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(primary_status, CallEvent::Progress(failed_status), cx);
            });
        });
        draw(cx);
        click(cx, "settings-database-reclaim-primary");
        click(cx, "settings-reclaim-confirm-confirm");
        let retry = take_calls(&calls);
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].1, Call::ReclaimDatabaseSpace);

        click(cx, "settings-database-copy-database-linked");
        assert_eq!(
            cx.update(|_, cx| cx
                .read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())),
            Some("t3 doctor".to_owned())
        );
        click(cx, "settings-database-dismiss-database-linked");
        assert!(
            cx.debug_bounds("settings-database-copy-database-linked")
                .is_none()
        );
        assert!(
            crate::environment_prefs::load()
                .dismissed_database_notices
                .contains("database-linked")
        );
        crate::environment_prefs::forget("database-linked");
        crate::environments::set_sender_for_test("database-linked", None);
        crate::environments::set_sender_for_test("database-denied", None);
    }

    #[gpui::test]
    fn storage_sections_stay_hidden_without_their_capabilities(cx: &mut gpui::TestAppContext) {
        let data = data(vec![environment(
            "primary",
            permission(&["settings:write", "orchestration:read"]),
        )]);
        let (_panel, calls, ref mut cx) = open_panel_with_configs(
            cx,
            data,
            vec![(
                "primary",
                json!({
                    "settings": {},
                    "environment": {"capabilities": {
                        "storageCleanup": false,
                        "storageCleanupRun": false,
                        "databaseStorage": false,
                    }}
                }),
            )],
            ScopeSearch::default(),
        );
        take_calls(&calls);
        assert!(
            cx.debug_bounds("settings-storage-browser-artifacts-switch")
                .is_none()
        );
        assert!(cx.debug_bounds("settings-storage-delete-now").is_none());
        assert!(
            cx.debug_bounds("settings-database-reclaim-primary")
                .is_none()
        );
    }
}
