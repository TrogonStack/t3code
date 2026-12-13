//! The Maintenance tab: `MaintenanceSettingsPanel` under the scope sentence. The panel owns its
//! server reads, optimistic writes and resets; the dialog drives it.

use super::add_to_machine::Notice;
use super::components::{
    Toggle, group, info_tip, reset_button_labeled, row, row_with_status_reset, section,
    select_menu_with_disabled, switch, tab_stop,
};
use super::devices_panel::widgets::{Variant, button, dialog_of, icon_button};
use super::scope_pickers::ScopeBar;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::settings_labs::{Scope, ScopeData};
use crate::settings_maintenance::{
    self as maintenance, BackgroundActivity, Reach, ServerConfig, ServerKey,
};
use crate::settings_provider_extras as ext;
use crate::status::CallEvent;
use gpui::{ElementId, EventEmitter};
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
        {
            return;
        }
        self.configs.clear();
        self.pending.clear();
        self.config_requests.clear();
        self.loading.clear();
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
        let closed =
            self.background_menu.take().is_some() || std::mem::take(&mut self.background_dialog);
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
    }

    /// The outcome of a config read or a settings write.
    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if let Some(environment) = self.config_requests.remove(&token) {
            self.loading.remove(&environment);
            if let CallEvent::Done(config) = event {
                self.configs
                    .insert(environment, ServerConfig::from_config(&config));
            }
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
            CallEvent::Failed(message) => self.report(&pending.environment, message, cx),
            CallEvent::Progress(_) => {}
        }
        cx.notify();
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
            "An error occurred.".to_owned()
        } else {
            message
        };
        cx.emit(Notice {
            title: "Setting not saved".to_owned(),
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
                "Connect the selected checkouts, or update their environments, to save a project override."
                    .to_owned()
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

    /// The environments whose background activity the row reads. Unlike writes, a read target
    /// does not need a write channel, matching the web's connected scoped targets.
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
                "Connect the selected checkouts, or update their environments, to save a project override."
                    .to_owned()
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
            "Mixed".to_owned()
        } else {
            profile_option_label(&self.background_profile_option(cx)).to_owned()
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
            return format!(
                "Uses custom intervals. Shared policy: {}.",
                profile_label(&resolved.profile)
            );
        }
        match option {
            "performance" => {
                "Allows scoped background probes while any subscribed client remains connected."
                    .to_owned()
            }
            "battery-saver" => {
                "Also pauses background probes when the host or client is on battery.".to_owned()
            }
            _ => "Pauses probes for idle clients, locked hosts, or low power mode.".to_owned(),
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
            "Balanced".into(),
            "Performance".into(),
            "Battery saver".into(),
            advanced_label.into(),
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
        let label = profile_label(&resolved.profile);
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
                "Balanced".into(),
                "Performance".into(),
                "Battery saver".into(),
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
                    .child("seconds"),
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
                "Shared policy",
                "Controls whether background work may run after a subscribed interval fires.",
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
        .child("Reset all")
        .when(block.is_none(), |button| {
            button.on_click(move |_, _, cx| {
                reset_action.update(cx, |this, cx| this.reset_background_activity(cx))
            })
        });
        let done_action = done.clone();
        let done = button("settings-background-done", Variant::Primary, true, cx)
            .debug_selector(|| "settings-background-done".to_owned())
            .child("Done")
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
        if !self.background_dialog {
            return None;
        }
        if !self.is_environment_scope(cx) || self.background_target_ids(cx).is_err() {
            self.background_dialog = false;
            self.background_menu = None;
            return None;
        }
        Some(self.background_dialog_view(window, cx))
    }

    fn background_row(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let option = self.background_profile_option(cx);
        let mixed = self.background_mixed(cx);
        let description = self.background_description(&option, cx);
        let block = self.background_block(cx);
        let title = h_flex()
            .items_center()
            .gap(px(6.))
            .child("Background activity")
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
            .tooltip(tooltip("Configure background activity"))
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
        let rows = |items: Vec<gpui::Div>| -> Vec<AnyElement> {
            items
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };
        let updates = group(
            rows(vec![
                row(
                    "Check provider versions",
                    "Check installed provider CLIs for newer available versions and fetch model catalog updates. When off, new models may not appear.",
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
                    "Keep awake while agents work",
                    "Stop the computer from going to sleep while agents are working, and let it sleep once they finish. Closing a laptop lid still puts it to sleep.",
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
                "Diagnostics",
                if self.diagnostics_is_environment_scope(cx) {
                    "Inspect processes, resource use, and logs on this environment."
                } else {
                    "Inspect processes, resource use, and logs on one environment at a time."
                },
                None,
                button("settings-view-diagnostics", Variant::Outline, true, cx)
                    .debug_selector(|| "settings-view-diagnostics".to_owned())
                    .child("View diagnostics")
                    .on_click(cx.listener(|this, _, _, cx| this.show_diagnostics(cx)))
                    .into_any_element(),
                wide,
                cx,
            )
            .into_any_element()],
                cx,
            );
        v_flex()
            .w_full()
            .gap_8()
            .on_key_down(cx.listener(|this, event, _, cx| this.background_menu_key(event, cx)))
            .children(vec![
                section("Updates", updates),
                section("Background activity", background),
                section("Diagnostics", diagnostics),
            ])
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
            div().child(self.panel.clone()).children(overlay)
        }
    }

    fn open_panel<'a>(
        cx: &'a mut gpui::TestAppContext,
        data: ScopeData,
        configs: Vec<(&str, Value)>,
        search: ScopeSearch,
    ) -> (
        Entity<MaintenancePanel>,
        async_channel::Receiver<Action>,
        &'a mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, cx) = cx.add_window_view(|window, cx| {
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
                for (id, settings) in configs {
                    panel.configs.insert(
                        id.to_owned(),
                        ServerConfig::from_config(&json!({"settings": settings})),
                    );
                }
                panel.set_active(true, cx);
            });
        });
        draw(cx);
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
        let (panel, primary_calls, cx) = open_panel(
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
        let (panel, calls, cx) = open_panel(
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
        let (_panel, calls, cx) = open_panel(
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
        let (panel, calls, cx) = open_panel(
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
        let (panel, _calls, cx) = open_panel(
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

        let denied = data(vec![environment("primary", PermissionState::denied())]);
        let (panel, calls, cx) = open_panel(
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
}
