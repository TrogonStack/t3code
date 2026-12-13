//! The Maintenance tab's server switches (`MaintenanceSettingsPanel.tsx` in
//! `SettingsPanels.tsx`): the keys, their contract defaults, the scope rules and the
//! `server.updateSettings` payloads. The panel only draws this.
//!
//! `enableProviderUpdateChecks` and `keepAwakeWhileAgentsWork` are environment-wide. The
//! contract puts `continueThreadsAfterServerUpdate` in
//! `PROJECT_SCOPED_SERVER_SETTING_KEYS`, so a project scope writes its override into
//! `projectSettingsOverrides[projectId]` while the other two stay server-wide.

use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings::{SearchItem, Section};
use crate::settings_labs::{Scope, ScopeData, ScopeSearch};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// `DATABASE_COMPACTION_RECOMMENDED_BYTES` (contracts settings.ts).
pub const DATABASE_COMPACTION_RECOMMENDED_BYTES: u64 = 1024 * 1024 * 1024;

/// The two retention rows of `StorageCleanupSections`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RetentionField {
    BrowserArtifacts,
    Logs,
}

impl RetentionField {
    pub const ALL: [Self; 2] = [Self::BrowserArtifacts, Self::Logs];

    pub fn index(self) -> usize {
        match self {
            Self::BrowserArtifacts => 0,
            Self::Logs => 1,
        }
    }

    pub fn wire(self) -> &'static str {
        match self {
            Self::BrowserArtifacts => "browserArtifactsAfterDays",
            Self::Logs => "logsAfterDays",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::BrowserArtifacts => "Delete old browser artifacts",
            Self::Logs => "Delete old rotated logs",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::BrowserArtifacts => {
                "Delete saved browser captures after this many days. Older capture links will no longer open."
            }
            Self::Logs => {
                "Delete inactive rotated log files after this many days. Current logs are kept."
            }
        }
    }

    pub fn switch_id(self) -> &'static str {
        match self {
            Self::BrowserArtifacts => "settings-storage-browser-artifacts-switch",
            Self::Logs => "settings-storage-logs-switch",
        }
    }

    pub fn input_id(self) -> &'static str {
        match self {
            Self::BrowserArtifacts => "settings-storage-browser-artifacts-input",
            Self::Logs => "settings-storage-logs-input",
        }
    }

    pub fn decrement_id(self) -> &'static str {
        match self {
            Self::BrowserArtifacts => "settings-storage-browser-artifacts-decrement",
            Self::Logs => "settings-storage-logs-decrement",
        }
    }

    pub fn increment_id(self) -> &'static str {
        match self {
            Self::BrowserArtifacts => "settings-storage-browser-artifacts-increment",
            Self::Logs => "settings-storage-logs-increment",
        }
    }

    pub fn reset_id(self) -> &'static str {
        match self {
            Self::BrowserArtifacts => "settings-storage-browser-artifacts-reset",
            Self::Logs => "settings-storage-logs-reset",
        }
    }
}

/// `StorageCleanupReportEntry` (contracts settings.ts).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StorageCleanupEntry {
    pub kind: String,
    pub outcome: String,
    pub reason: String,
    pub path: Option<String>,
    #[serde(rename = "projectPath", default)]
    pub project_path: Option<String>,
    #[serde(rename = "threadId", default)]
    pub thread_id: Option<String>,
    #[serde(rename = "threadTitle", default)]
    pub thread_title: Option<String>,
    #[serde(default)]
    pub bytes: Option<f64>,
    #[serde(default)]
    pub files: Option<u64>,
}

/// `StorageCleanupReport` (contracts settings.ts).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StorageCleanupReport {
    pub trigger: String,
    #[serde(rename = "startedAt")]
    pub started_at: String,
    #[serde(rename = "finishedAt")]
    pub finished_at: String,
    pub entries: Vec<StorageCleanupEntry>,
    pub counts: StorageCleanupCounts,
    #[serde(rename = "omittedCount")]
    pub omitted_count: u64,
    #[serde(rename = "bytesFreed", default)]
    pub bytes_freed: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct StorageCleanupCounts {
    pub removed: u64,
    pub kept: u64,
    pub failed: u64,
}

/// `DatabaseStorageStatus` (contracts settings.ts).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DatabaseStorageStatus {
    #[serde(rename = "databaseBytes")]
    pub database_bytes: f64,
    #[serde(rename = "reclaimableBytes")]
    pub reclaimable_bytes: f64,
    #[serde(rename = "incrementalVacuumEnabled")]
    pub incremental_vacuum_enabled: bool,
    #[serde(rename = "compactCommand")]
    pub compact_command: String,
    #[serde(rename = "canReclaim", default)]
    pub can_reclaim: bool,
    #[serde(rename = "reclaimFailure", default)]
    pub reclaim_failure: Option<String>,
}

impl DatabaseStorageStatus {
    /// `shouldRecommendDatabaseCompaction`.
    pub fn should_recommend(&self) -> bool {
        !self.incremental_vacuum_enabled
            && self.reclaimable_bytes >= DATABASE_COMPACTION_RECOMMENDED_BYTES as f64
    }

    /// `databaseReclaimMinutes`.
    pub fn reclaim_minutes(&self) -> u64 {
        let live_gib = (self.database_bytes - self.reclaimable_bytes) / (1024f64.powi(3));
        ((live_gib / 2.).ceil() as i64).max(1) as u64
    }
}

/// Call tokens of the Maintenance tab start here. The range ends below the branch picker's
/// (`1 << 40`), so a response can only reach this tab.
pub const TOKEN_BASE: u64 = 1 << 39;
pub const TOKEN_LIMIT: u64 = 1 << 40;

/// Whether a response token belongs to this tab.
pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

/// Unique across panel instances: a dialog reopened while a request is in flight must not reuse
/// the old token.
pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "maintenance token range exhausted");
    token
}

/// `DEFAULT_UNIFIED_SETTINGS.backgroundActivity`.
pub fn default_background_activity() -> Value {
    json!({"schemaVersion": 1, "profile": "balanced", "overrides": {}})
}

/// The web's decoded `BackgroundActivitySettings`, so a missing optional field compares as the
/// server's decoding default would.
pub fn normalize_background_activity(value: Option<&Value>) -> Value {
    let empty = json!({});
    let activity = value.unwrap_or(&empty);
    let mut normalized = Map::new();
    normalized.insert("schemaVersion".to_owned(), json!(1));
    let profile = match activity.get("profile").and_then(Value::as_str) {
        Some(profile @ ("balanced" | "performance" | "battery-saver" | "custom")) => profile,
        _ => "balanced",
    };
    normalized.insert("profile".to_owned(), json!(profile));
    if let Some(base @ ("balanced" | "performance" | "battery-saver")) =
        activity.get("baseProfile").and_then(Value::as_str)
    {
        normalized.insert("baseProfile".to_owned(), json!(base));
    }
    normalized.insert(
        "overrides".to_owned(),
        activity
            .get("overrides")
            .and_then(Value::as_object)
            .cloned()
            .map(Value::Object)
            .unwrap_or_else(|| json!({})),
    );
    Value::Object(normalized)
}

/// The eight resolved `backgroundActivity` fields, as
/// `resolveServerBackgroundActivitySettings` returns them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundActivity {
    pub profile: String,
    pub automatic_git_fetch_interval: i64,
    pub provider_health_refresh_interval: i64,
    pub host_power_monitor_active_interval: i64,
    pub host_power_monitor_idle_interval: i64,
    pub pause_when_host_locked: bool,
    pub pause_when_host_low_power: bool,
    pub pause_when_client_low_power: bool,
    pub pause_when_on_battery: bool,
}

impl BackgroundActivity {
    pub fn resolve(settings: &Value) -> Self {
        let (profile, resolved) = crate::settings_provider_extras::resolve_background(settings);
        let number = |key: &str| {
            resolved
                .get(key)
                .and_then(Value::as_i64)
                .unwrap_or_default()
        };
        let flag = |key: &str| {
            resolved
                .get(key)
                .and_then(Value::as_bool)
                .unwrap_or_default()
        };
        Self {
            profile: profile.to_owned(),
            automatic_git_fetch_interval: number("automaticGitFetchInterval"),
            provider_health_refresh_interval: number("providerHealthRefreshInterval"),
            host_power_monitor_active_interval: number("hostPowerMonitorActiveInterval"),
            host_power_monitor_idle_interval: number("hostPowerMonitorIdleInterval"),
            pause_when_host_locked: flag("pauseWhenHostLocked"),
            pause_when_host_low_power: flag("pauseWhenHostLowPower"),
            pause_when_client_low_power: flag("pauseWhenClientLowPower"),
            pause_when_on_battery: flag("pauseWhenOnBattery"),
        }
    }

    fn preset(profile: &str) -> Self {
        Self::resolve(&json!({"backgroundActivity": {
            "schemaVersion": 1,
            "profile": profile,
            "overrides": {},
        }}))
    }

    fn same_policy(&self, other: &Self) -> bool {
        self.automatic_git_fetch_interval == other.automatic_git_fetch_interval
            && self.provider_health_refresh_interval == other.provider_health_refresh_interval
            && self.host_power_monitor_active_interval == other.host_power_monitor_active_interval
            && self.host_power_monitor_idle_interval == other.host_power_monitor_idle_interval
            && self.pause_when_host_locked == other.pause_when_host_locked
            && self.pause_when_host_low_power == other.pause_when_host_low_power
            && self.pause_when_client_low_power == other.pause_when_client_low_power
            && self.pause_when_on_battery == other.pause_when_on_battery
    }

    /// `resolveBackgroundActivityProfileOption`: the preset the resolved fields equal, else
    /// "advanced".
    pub fn profile_option(settings: &Value) -> String {
        let resolved = Self::resolve(settings);
        for profile in [
            resolved.profile.as_str(),
            "balanced",
            "performance",
            "battery-saver",
        ] {
            if resolved.same_policy(&Self::preset(profile)) {
                return profile.to_owned();
            }
        }
        "advanced".to_owned()
    }

    /// `normalizeServerBackgroundActivitySettings`: the preset the resolved fields collapse to,
    /// or `custom` with only the overrides that differ from the base profile.
    fn normalized(settings: &Value) -> (String, Map<String, Value>) {
        let resolved = Self::resolve(settings);
        for profile in [
            resolved.profile.as_str(),
            "balanced",
            "performance",
            "battery-saver",
        ] {
            if resolved.same_policy(&Self::preset(profile)) {
                return (profile.to_owned(), Map::new());
            }
        }
        let base = Self::preset(&resolved.profile);
        let mut overrides = Map::new();
        let mut number = |key: &str, value: i64, base: i64| {
            if value != base {
                overrides.insert(key.to_owned(), json!(value));
            }
        };
        number(
            "automaticGitFetchInterval",
            resolved.automatic_git_fetch_interval,
            base.automatic_git_fetch_interval,
        );
        number(
            "providerHealthRefreshInterval",
            resolved.provider_health_refresh_interval,
            base.provider_health_refresh_interval,
        );
        number(
            "hostPowerMonitorActiveInterval",
            resolved.host_power_monitor_active_interval,
            base.host_power_monitor_active_interval,
        );
        number(
            "hostPowerMonitorIdleInterval",
            resolved.host_power_monitor_idle_interval,
            base.host_power_monitor_idle_interval,
        );
        let mut flag = |key: &str, value: bool, base: bool| {
            if value != base {
                overrides.insert(key.to_owned(), json!(value));
            }
        };
        flag(
            "pauseWhenHostLocked",
            resolved.pause_when_host_locked,
            base.pause_when_host_locked,
        );
        flag(
            "pauseWhenHostLowPower",
            resolved.pause_when_host_low_power,
            base.pause_when_host_low_power,
        );
        flag(
            "pauseWhenClientLowPower",
            resolved.pause_when_client_low_power,
            base.pause_when_client_low_power,
        );
        flag(
            "pauseWhenOnBattery",
            resolved.pause_when_on_battery,
            base.pause_when_on_battery,
        );
        ("custom".to_owned(), overrides)
    }

    pub fn profile_activity(profile: &str) -> Value {
        json!({"schemaVersion": 1, "profile": profile, "overrides": {}})
    }

    /// `backgroundActivitySharedPolicySettings`.
    pub fn shared_policy_activity(settings: &Value, profile: &str) -> Value {
        let (normalized, overrides) = Self::normalized(settings);
        json!({
            "schemaVersion": 1,
            "profile": "custom",
            "baseProfile": profile,
            "overrides": if normalized == "custom" {
                Value::Object(overrides)
            } else {
                json!({})
            },
        })
    }
}

/// One of the tab's `server.updateSettings` keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ServerKey {
    #[default]
    EnableProviderUpdateChecks,
    ContinueThreadsAfterServerUpdate,
    KeepAwakeWhileAgentsWork,
}

impl ServerKey {
    pub const ALL: [Self; 3] = [
        Self::EnableProviderUpdateChecks,
        Self::ContinueThreadsAfterServerUpdate,
        Self::KeepAwakeWhileAgentsWork,
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::EnableProviderUpdateChecks => "enableProviderUpdateChecks",
            Self::ContinueThreadsAfterServerUpdate => "continueThreadsAfterServerUpdate",
            Self::KeepAwakeWhileAgentsWork => "keepAwakeWhileAgentsWork",
        }
    }

    /// `PROJECT_SCOPED_SERVER_SETTING_KEYS` (contracts settings.ts).
    pub fn project_scoped(self) -> bool {
        matches!(self, Self::ContinueThreadsAfterServerUpdate)
    }

    /// The server's decoding default when the key is absent (contracts settings.ts).
    pub fn default_value(self) -> bool {
        true
    }

    /// The `server.updateSettings` payload for an environment-wide write.
    pub fn patch(self, enabled: bool) -> Value {
        json!({ "patch": { self.wire(): enabled } })
    }
}

/// The environment-wide values of one environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerFlags {
    pub enable_provider_update_checks: bool,
    pub continue_threads_after_server_update: bool,
    pub keep_awake_while_agents_work: bool,
}

impl Default for ServerFlags {
    fn default() -> Self {
        Self {
            enable_provider_update_checks: true,
            continue_threads_after_server_update: true,
            keep_awake_while_agents_work: true,
        }
    }
}

impl ServerFlags {
    fn from_settings(settings: &Value) -> Self {
        let flag = |key: ServerKey| {
            settings
                .get(key.wire())
                .and_then(Value::as_bool)
                .unwrap_or_else(|| key.default_value())
        };
        Self {
            enable_provider_update_checks: flag(ServerKey::EnableProviderUpdateChecks),
            continue_threads_after_server_update: flag(ServerKey::ContinueThreadsAfterServerUpdate),
            keep_awake_while_agents_work: flag(ServerKey::KeepAwakeWhileAgentsWork),
        }
    }

    pub fn get(self, key: ServerKey) -> bool {
        match key {
            ServerKey::EnableProviderUpdateChecks => self.enable_provider_update_checks,
            ServerKey::ContinueThreadsAfterServerUpdate => {
                self.continue_threads_after_server_update
            }
            ServerKey::KeepAwakeWhileAgentsWork => self.keep_awake_while_agents_work,
        }
    }

    #[allow(dead_code)]
    pub fn set(&mut self, key: ServerKey, enabled: bool) {
        match key {
            ServerKey::EnableProviderUpdateChecks => self.enable_provider_update_checks = enabled,
            ServerKey::ContinueThreadsAfterServerUpdate => {
                self.continue_threads_after_server_update = enabled
            }
            ServerKey::KeepAwakeWhileAgentsWork => self.keep_awake_while_agents_work = enabled,
        }
    }
}

/// One environment's slice of `server.getConfig`, with the policy and capability the rows read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerConfig {
    pub flags: ServerFlags,
    pub project_overrides: HashMap<String, Map<String, Value>>,
    /// `environment.capabilities.threadRestartContinuation`.
    pub thread_restart_continuation: bool,
    /// `environment.capabilities.storageCleanup`.
    pub storage_cleanup: bool,
    /// `environment.capabilities.storageCleanupRun`.
    pub storage_cleanup_run: bool,
    /// `environment.capabilities.databaseStorage`.
    pub database_storage: bool,
    /// The keys an administrator's policy locks.
    pub locked: HashSet<ServerKey>,
    /// Every `managedPolicy.lockedSettings` path, for dot-path locks such as
    /// `backgroundActivity.overrides`.
    locked_paths: Vec<String>,
    pub organization: String,
    /// The decoded settings the background activity policy reads.
    settings: Value,
}

impl ServerConfig {
    pub fn from_config(config: &Value) -> Self {
        let settings = config.get("settings").unwrap_or(&Value::Null);
        let capability = |key: &str| {
            config
                .pointer(&format!("/environment/capabilities/{key}"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        let mut decoded = Self {
            flags: ServerFlags::from_settings(settings),
            project_overrides: Self::overrides(settings),
            thread_restart_continuation: capability("threadRestartContinuation"),
            storage_cleanup: capability("storageCleanup"),
            storage_cleanup_run: capability("storageCleanupRun"),
            database_storage: capability("databaseStorage"),
            locked: HashSet::new(),
            locked_paths: Vec::new(),
            organization: String::new(),
            settings: settings.clone(),
        };
        if let Some(policy) = config.get("managedPolicy") {
            decoded.organization = policy
                .get("organization")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let locked = policy
                .get("lockedSettings")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default();
            decoded.locked = ServerKey::ALL
                .into_iter()
                .filter(|key| locked.iter().any(|path| path.as_str() == Some(key.wire())))
                .collect();
            decoded.locked_paths = locked
                .iter()
                .filter_map(|path| path.as_str().map(str::to_owned))
                .collect();
        }
        decoded
    }

    fn overrides(settings: &Value) -> HashMap<String, Map<String, Value>> {
        settings
            .get("projectSettingsOverrides")
            .and_then(Value::as_object)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|(id, entry)| {
                        entry.as_object().cloned().map(|entry| (id.clone(), entry))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Applies the settings a `server.updateSettings` reply carries.
    pub fn apply_settings(&mut self, settings: &Value) {
        self.flags = ServerFlags::from_settings(settings);
        self.project_overrides = Self::overrides(settings);
        self.settings = settings.clone();
    }

    pub fn is_locked(&self, key: ServerKey) -> bool {
        self.locked.contains(&key)
    }

    /// `isManagedSettingPath` for a dot path.
    pub fn is_locked_path(&self, path: &str) -> bool {
        self.locked_paths.iter().any(|locked| {
            locked == path
                || locked
                    .strip_prefix(path)
                    .is_some_and(|rest| rest.starts_with('.'))
                || path
                    .strip_prefix(locked.as_str())
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    }

    pub fn background_activity(&self) -> Value {
        normalize_background_activity(self.settings.get("backgroundActivity"))
    }

    pub fn background_activity_settings(&self) -> &Value {
        &self.settings
    }

    /// The environment's `storageCleanup` with the contract defaults filled in.
    pub fn storage_cleanup(&self) -> Map<String, Value> {
        let mut storage = crate::settings_worktrees::default_storage_cleanup()
            .as_object()
            .cloned()
            .unwrap_or_default();
        if let Some(configured) = self
            .settings
            .get("storageCleanup")
            .and_then(Value::as_object)
        {
            for (key, value) in configured {
                storage.insert(key.clone(), value.clone());
            }
        }
        storage
    }

    pub fn retention_days(&self, field: RetentionField) -> Option<u32> {
        self.storage_cleanup()
            .get(field.wire())
            .and_then(Value::as_u64)
            .and_then(|days| u32::try_from(days).ok())
    }

    /// `CleanupSection`'s `hasRules`: a machine rule, or a project's custom policy.
    pub fn has_cleanup_rules(&self) -> bool {
        let storage = self.storage_cleanup();
        let enabled = |rules: &Map<String, Value>| {
            rules
                .get("worktreeAfterDays")
                .is_some_and(|value| !value.is_null())
                || rules
                    .get("worktreeSettledAfterDays")
                    .is_some_and(|value| !value.is_null())
                || ["worktreeOnMerge", "worktreeOnDelete", "worktreeUnchanged"]
                    .into_iter()
                    .any(|key| rules.get(key).and_then(Value::as_bool).unwrap_or(false))
        };
        if storage
            .get("browserArtifactsAfterDays")
            .is_some_and(|value| !value.is_null())
            || storage
                .get("logsAfterDays")
                .is_some_and(|value| !value.is_null())
        {
            return true;
        }
        let machine =
            crate::settings_worktrees::resolve_rules(&Value::Object(storage), &Value::Null);
        if enabled(&machine) {
            return true;
        }
        self.project_overrides.values().any(|entry| {
            let Some(policy) = entry.get("worktreeCleanup") else {
                return false;
            };
            policy.get("mode").and_then(Value::as_str) == Some("custom")
                && policy
                    .get("rules")
                    .and_then(Value::as_object)
                    .is_some_and(enabled)
        })
    }

    pub fn background_activity_locked(&self) -> bool {
        self.is_locked_path("backgroundActivity")
    }

    pub fn managed_message(&self) -> String {
        if self.organization.is_empty() {
            "This setting is managed by your organization.".to_owned()
        } else {
            format!("Managed by {}.", self.organization)
        }
    }

    /// `resolveProjectSettings` for one key: the project override, else the environment value.
    /// Returns the effective value and whether a project override supplied it.
    pub fn effective(&self, key: ServerKey, project_ids: &[String]) -> (bool, bool) {
        if key.project_scoped() {
            for id in project_ids {
                if let Some(value) = self
                    .project_overrides
                    .get(id)
                    .and_then(|entry| entry.get(key.wire()))
                    .and_then(Value::as_bool)
                {
                    return (value, true);
                }
            }
        }
        (self.flags.get(key), false)
    }

    pub fn has_override(&self, key: ServerKey, project_ids: &[String]) -> bool {
        key.project_scoped()
            && project_ids.iter().any(|id| {
                self.project_overrides
                    .get(id)
                    .is_some_and(|entry| entry.contains_key(key.wire()))
            })
    }

    pub fn project_entries(&self, project_ids: &[String]) -> Vec<(String, Map<String, Value>)> {
        project_ids
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    self.project_overrides.get(id).cloned().unwrap_or_default(),
                )
            })
            .collect()
    }
}

const fn item(id: &'static str, title: &'static str, terms: &'static str) -> SearchItem {
    SearchItem {
        id,
        title,
        section: Section::Maintenance,
        terms,
        desktop_only: false,
    }
}

/// The Maintenance tab's `searchableSetting` entries (settingsSearch.ts:960-996).
pub const MAINTENANCE_ITEMS: &[SearchItem] = &[
    item(
        "provider-update-checks",
        "Provider update checks",
        "installed cli versions newer available codex claude cursor grok fx kiro opencode",
    ),
    item(
        "continue-threads-after-server-update",
        "Continue threads after restarts",
        "resume running active interrupted work restart reboot machine crash desktop update automatically",
    ),
    item(
        "keep-awake-while-agents-work",
        "Keep awake while agents work",
        "caffeinate sleep prevent stay awake power laptop lid inhibit",
    ),
    item(
        "storage-delete-now",
        "Delete now",
        "storage cleanup run now results report removed kept failed",
    ),
    item(
        "storage-artifacts",
        "Artifacts and logs",
        "disk storage delete old browser artifacts screenshots captures rotated logs cleanup retention",
    ),
    item(
        "diagnostics",
        "Diagnostics",
        "logs traces processes resource history failures spans cpu memory view diagnostics",
    ),
];

/// Why a row's control is inert, or the environments its write reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    Targets(Vec<String>),
    Inert(String),
}

/// Whether at least one connected, writable environment exists in the scope data.
pub fn has_server_targets(data: &ScopeData) -> bool {
    data.environments
        .iter()
        .any(|environment| environment.connected && environment.writable)
}

/// The write gate for every selected target. An unknown session keeps the
/// control in its checking state; a denial is shown only once all targets that
/// are going to write have answered.
pub fn permission_block(data: &ScopeData, ids: &[String]) -> Option<String> {
    let mut checking = false;
    let mut denied = Vec::new();
    for id in ids {
        let Some(environment) = data
            .environments
            .iter()
            .find(|environment| &environment.id == id)
        else {
            continue;
        };
        match &environment.permission {
            PermissionState::Unknown => checking = true,
            PermissionState::Known(grants) => {
                if !grants.grants(ScopeRequirement::SettingsWrite) {
                    denied.push(environment.label.clone());
                }
            }
        }
    }
    if checking {
        return Some("Checking permissions…".to_owned());
    }
    if denied.is_empty() {
        None
    } else {
        Some(format!(
            "This connection lacks permission to change settings on {}.",
            denied.join(", ")
        ))
    }
}

fn writable(data: &ScopeData, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| {
            data.environments.iter().any(|environment| {
                &environment.id == *id && environment.connected && environment.writable
            })
        })
        .cloned()
        .collect()
}

/// `planScopedSettingsPatch` for one Maintenance key: all and environment scopes write every
/// writable connected environment in scope; a project scope writes only keys the contract allows
/// as project overrides.
pub fn reach(key: ServerKey, search: &ScopeSearch, data: &ScopeData) -> Reach {
    reach_for(key.project_scoped(), search, data)
}

/// The background activity policy is environment-wide, so a project scope cannot write it.
pub fn background_reach(search: &ScopeSearch, data: &ScopeData) -> Reach {
    reach_for(false, search, data)
}

fn reach_for(project_scoped: bool, search: &ScopeSearch, data: &ScopeData) -> Reach {
    match crate::settings_labs::resolve(search, data) {
        Scope::Unavailable(message) => Reach::Inert(message.to_owned()),
        Scope::Project(_) if !project_scoped => Reach::Inert(
            "This setting is environment-wide and cannot be overridden by a project.".to_owned(),
        ),
        Scope::Project(ids) => {
            let targets = writable(data, &ids);
            if targets.is_empty() {
                Reach::Inert(
                    "Connect the selected checkouts, or update their environments, to save a project override."
                        .to_owned(),
                )
            } else {
                Reach::Targets(targets)
            }
        }
        Scope::Environment(id) => match data.environments.iter().find(|e| e.id == id) {
            Some(environment) if !environment.connected => Reach::Inert(format!(
                "Connect {} to save this setting.",
                environment.label
            )),
            Some(environment) if !environment.writable => Reach::Inert(format!(
                "This connection lacks permission to change settings on {}.",
                environment.label
            )),
            _ => Reach::Targets(vec![id]),
        },
        Scope::All => {
            let targets = writable(
                data,
                &data
                    .environments
                    .iter()
                    .map(|environment| environment.id.clone())
                    .collect::<Vec<_>>(),
            );
            if targets.is_empty() {
                Reach::Inert("Connect an environment to save this setting.".to_owned())
            } else {
                Reach::Targets(targets)
            }
        }
    }
}

/// The `projectSettingsOverrides` patch for one environment's project ids. `value: None` removes
/// the override (the web's reset-to-inherited); an emptied entry is cleared as `null`.
pub fn project_patch(
    entries: &[(String, Map<String, Value>)],
    key: ServerKey,
    value: Option<bool>,
) -> Value {
    let patches = entries
        .iter()
        .map(|(id, entry)| {
            let mut next = entry.clone();
            match value {
                Some(value) => {
                    next.insert(key.wire().to_owned(), json!(value));
                }
                None => {
                    next.remove(key.wire());
                }
            }
            let entry = if next.is_empty() {
                Value::Null
            } else {
                Value::Object(next)
            };
            json!({"patch": {"projectSettingsOverrides": {id: entry}}})
        })
        .collect();
    crate::settings_devices::merge_override_patches(patches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{MachineKind, ProjectIcon};
    use crate::settings_labs::{Environment, Project, ScopeSearch};

    #[test]
    fn the_token_range_is_closed_at_both_ends() {
        assert!(!owns(TOKEN_BASE - 1));
        assert!(owns(TOKEN_BASE));
        assert!(owns(TOKEN_LIMIT - 1));
        assert!(!owns(TOKEN_LIMIT));
        assert_eq!(TOKEN_LIMIT, crate::branch_picker::TOKEN_BASE);
    }

    #[test]
    fn keys_match_the_contract_defaults_and_project_scope() {
        assert!(ServerKey::ContinueThreadsAfterServerUpdate.project_scoped());
        assert!(!ServerKey::EnableProviderUpdateChecks.project_scoped());
        assert!(!ServerKey::KeepAwakeWhileAgentsWork.project_scoped());
        for key in ServerKey::ALL {
            assert!(key.default_value());
            assert!(!key.wire().is_empty());
        }
    }

    #[test]
    fn environment_patches_carry_the_key_and_value() {
        for key in ServerKey::ALL {
            assert_eq!(key.patch(true), json!({"patch": {key.wire(): true}}));
            assert_eq!(key.patch(false), json!({"patch": {key.wire(): false}}));
        }
    }

    #[test]
    fn server_config_reads_true_and_false_from_the_settings() {
        let config = ServerConfig::from_config(&json!({
            "settings": {
                "enableProviderUpdateChecks": false,
                "continueThreadsAfterServerUpdate": false,
                "keepAwakeWhileAgentsWork": true,
            }
        }));
        assert!(!config.flags.enable_provider_update_checks);
        assert!(!config.flags.continue_threads_after_server_update);
        assert!(config.flags.keep_awake_while_agents_work);

        let defaults = ServerConfig::from_config(&json!({"settings": {}}));
        assert!(defaults.flags.enable_provider_update_checks);
        assert!(defaults.flags.continue_threads_after_server_update);
        assert!(defaults.flags.keep_awake_while_agents_work);
    }

    #[test]
    fn server_config_reads_capability_and_managed_policy() {
        let config = ServerConfig::from_config(&json!({
            "settings": {},
            "environment": {"capabilities": {"threadRestartContinuation": true}},
            "managedPolicy": {
                "organization": "Example Org",
                "lockedSettings": ["keepAwakeWhileAgentsWork"]
            }
        }));
        assert!(config.thread_restart_continuation);
        assert!(config.is_locked(ServerKey::KeepAwakeWhileAgentsWork));
        assert!(!config.is_locked(ServerKey::EnableProviderUpdateChecks));
        assert_eq!(config.managed_message(), "Managed by Example Org.");
    }

    #[test]
    fn project_override_patch_preserves_other_keys_and_clears_empty_entries() {
        let mut entry = Map::new();
        entry.insert("enableAgentBrowserAccess".to_owned(), json!(false));
        let entries = vec![("p1".to_owned(), entry)];

        assert_eq!(
            project_patch(
                &entries,
                ServerKey::ContinueThreadsAfterServerUpdate,
                Some(false)
            ),
            json!({"patch": {"projectSettingsOverrides": {"p1": {
                "enableAgentBrowserAccess": false,
                "continueThreadsAfterServerUpdate": false
            }}}})
        );
        assert_eq!(
            project_patch(&entries, ServerKey::ContinueThreadsAfterServerUpdate, None),
            json!({"patch": {"projectSettingsOverrides": {"p1": {
                "enableAgentBrowserAccess": false
            }}}})
        );

        let only = vec![("p1".to_owned(), Map::new())];
        assert_eq!(
            project_patch(
                &only,
                ServerKey::ContinueThreadsAfterServerUpdate,
                Some(true)
            ),
            json!({"patch": {"projectSettingsOverrides": {"p1": {
                "continueThreadsAfterServerUpdate": true
            }}}})
        );
        let mut only_override = Map::new();
        only_override.insert("continueThreadsAfterServerUpdate".to_owned(), json!(true));
        assert_eq!(
            project_patch(
                &[("p1".to_owned(), only_override)],
                ServerKey::ContinueThreadsAfterServerUpdate,
                None
            ),
            json!({"patch": {"projectSettingsOverrides": {"p1": null}}})
        );
    }

    #[test]
    fn effective_values_prefer_the_project_override() {
        let config = ServerConfig::from_config(&json!({
            "settings": {
                "continueThreadsAfterServerUpdate": true,
                "projectSettingsOverrides": {
                    "p1": {"continueThreadsAfterServerUpdate": false}
                }
            }
        }));
        assert_eq!(
            config.effective(
                ServerKey::ContinueThreadsAfterServerUpdate,
                &["p1".to_owned()]
            ),
            (false, true)
        );
        assert_eq!(
            config.effective(
                ServerKey::ContinueThreadsAfterServerUpdate,
                &["other".to_owned()]
            ),
            (true, false)
        );
        assert!(config.has_override(
            ServerKey::ContinueThreadsAfterServerUpdate,
            &["p1".to_owned()]
        ));
        assert!(!config.has_override(
            ServerKey::ContinueThreadsAfterServerUpdate,
            &["other".to_owned()]
        ));
    }

    fn environment(id: &str, connected: bool, writable: bool) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: id.to_owned(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable,
            permission: PermissionState::Unknown,
        }
    }

    fn environment_with_permission(id: &str, permission: PermissionState) -> Environment {
        Environment {
            permission,
            ..environment(id, true, true)
        }
    }

    fn project(key: &str, environments: &[&str]) -> Project {
        Project {
            key: key.to_owned(),
            name: key.to_owned(),
            root: String::new(),
            icon: ProjectIcon::for_title(key),
            archived: false,
            environments: environments.iter().map(|id| (*id).to_owned()).collect(),
        }
    }

    fn data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: vec![project("project", &["primary"])],
        }
    }

    fn search(project: Option<&str>, machine: Option<&str>) -> ScopeSearch {
        ScopeSearch {
            project: project.map(str::to_owned),
            machine: machine.map(str::to_owned),
        }
    }

    #[test]
    fn all_scope_writes_every_writable_connected_environment() {
        let data = data(vec![
            environment("primary", true, true),
            environment("other", true, true),
            environment("read-only", true, false),
            environment("down", false, true),
        ]);
        for key in ServerKey::ALL {
            assert_eq!(
                reach(key, &ScopeSearch::default(), &data),
                Reach::Targets(vec!["primary".to_owned(), "other".to_owned()])
            );
        }
    }

    #[test]
    fn project_scope_allows_only_the_contract_override_key() {
        let data = data(vec![environment("primary", true, true)]);
        let search = search(Some("project"), None);
        assert_eq!(
            reach(ServerKey::ContinueThreadsAfterServerUpdate, &search, &data),
            Reach::Targets(vec!["primary".to_owned()])
        );
        for key in [
            ServerKey::EnableProviderUpdateChecks,
            ServerKey::KeepAwakeWhileAgentsWork,
        ] {
            assert!(matches!(
                reach(key, &search, &data),
                Reach::Inert(ref message) if message.contains("environment-wide")
            ));
        }
    }

    #[test]
    fn an_unavailable_environment_cannot_be_written() {
        let offline = data(vec![environment("other", false, true)]);
        let search = search(None, Some("other"));
        assert!(matches!(
            reach(ServerKey::KeepAwakeWhileAgentsWork, &search, &offline),
            Reach::Inert(ref message) if message.contains("Connect other")
        ));

        let read_only = data(vec![environment("other", true, false)]);
        assert!(matches!(
            reach(ServerKey::KeepAwakeWhileAgentsWork, &search, &read_only),
            Reach::Inert(ref message) if message.contains("lacks permission")
        ));
    }

    #[test]
    fn selected_writes_require_known_settings_write_on_every_target() {
        let allowed = data(vec![
            environment_with_permission(
                "primary",
                PermissionState::granted(ScopeRequirement::SettingsWrite),
            ),
            environment_with_permission(
                "other",
                PermissionState::granted(ScopeRequirement::SettingsWrite),
            ),
        ]);
        let ids = vec!["primary".to_owned(), "other".to_owned()];
        assert_eq!(permission_block(&allowed, &ids), None);

        let denied = data(vec![
            environment_with_permission(
                "primary",
                PermissionState::granted(ScopeRequirement::SettingsWrite),
            ),
            environment_with_permission("other", PermissionState::denied()),
        ]);
        assert!(
            permission_block(&denied, &ids)
                .is_some_and(|message| message.contains("lacks permission"))
        );

        let checking = data(vec![
            environment_with_permission("other", PermissionState::denied()),
            environment_with_permission("primary", PermissionState::Unknown),
        ]);
        assert_eq!(
            permission_block(&checking, &ids).as_deref(),
            Some("Checking permissions…")
        );
    }
    #[test]
    fn background_activity_resolves_presets_and_custom_fields() {
        assert_eq!(BackgroundActivity::profile_option(&json!({})), "balanced");
        let battery = json!({"backgroundActivity": {
            "schemaVersion": 1,
            "profile": "battery-saver",
            "overrides": {},
        }});
        assert_eq!(
            BackgroundActivity::profile_option(&battery),
            "battery-saver"
        );

        let custom = json!({"backgroundActivity": {
            "schemaVersion": 1,
            "profile": "custom",
            "baseProfile": "performance",
            "overrides": {"automaticGitFetchInterval": 45000},
        }});
        let resolved = BackgroundActivity::resolve(&custom);
        assert_eq!(resolved.profile, "performance");
        assert_eq!(resolved.automatic_git_fetch_interval, 45_000);
        assert_eq!(resolved.provider_health_refresh_interval, 60_000);
        assert_eq!(BackgroundActivity::profile_option(&custom), "advanced");
    }

    #[test]
    fn background_activity_profile_and_shared_policy_patches_match_the_web() {
        assert_eq!(
            BackgroundActivity::profile_activity("battery-saver"),
            json!({"schemaVersion": 1, "profile": "battery-saver", "overrides": {}})
        );
        let custom = json!({"backgroundActivity": {
            "schemaVersion": 1,
            "profile": "custom",
            "baseProfile": "balanced",
            "overrides": {
                "automaticGitFetchInterval": 45000,
                "pauseWhenOnBattery": true,
            },
        }});
        assert_eq!(
            BackgroundActivity::shared_policy_activity(&custom, "performance"),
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
        let balanced = json!({});
        assert_eq!(
            BackgroundActivity::shared_policy_activity(&balanced, "performance"),
            json!({
                "schemaVersion": 1,
                "profile": "custom",
                "baseProfile": "performance",
                "overrides": {},
            })
        );
    }

    #[test]
    fn background_activity_normalizes_defaults_and_dot_path_locks() {
        assert_eq!(
            normalize_background_activity(None),
            default_background_activity()
        );
        assert_eq!(
            normalize_background_activity(Some(&json!({"profile": "performance"}))),
            json!({"schemaVersion": 1, "profile": "performance", "overrides": {}})
        );
        let config = ServerConfig::from_config(&json!({
            "settings": {"backgroundActivity": {
                "schemaVersion": 1,
                "profile": "custom",
                "baseProfile": "balanced",
                "overrides": {"pauseWhenOnBattery": true},
            }},
            "managedPolicy": {
                "organization": "Example Org",
                "lockedSettings": ["backgroundActivity.overrides.pauseWhenOnBattery"],
            }
        }));
        assert!(config.background_activity_locked());
        assert_eq!(
            config.background_activity()["overrides"]["pauseWhenOnBattery"],
            true
        );
        assert_eq!(
            config.background_activity_settings()["backgroundActivity"]["profile"],
            "custom"
        );
    }

    #[test]
    fn storage_capabilities_and_retention_come_from_the_server_config() {
        let config = ServerConfig::from_config(&json!({
            "settings": {
                "storageCleanup": {
                    "browserArtifactsAfterDays": 5,
                    "logsAfterDays": null,
                    "worktreeOnDelete": true,
                }
            },
            "environment": {"capabilities": {
                "storageCleanup": true,
                "storageCleanupRun": true,
                "databaseStorage": true,
            }}
        }));
        assert!(config.storage_cleanup);
        assert!(config.storage_cleanup_run);
        assert!(config.database_storage);
        assert_eq!(
            config.retention_days(RetentionField::BrowserArtifacts),
            Some(5)
        );
        assert_eq!(config.retention_days(RetentionField::Logs), None);
        let storage = config.storage_cleanup();
        assert_eq!(storage["browserArtifactsAfterDays"], 5);
        assert_eq!(storage["logsAfterDays"], Value::Null);
        assert_eq!(storage["worktreeKeepWhen"], "uncommitted-changes");
        assert_eq!(storage["worktreeOnDelete"], true);
        assert!(config.has_cleanup_rules());
    }

    #[test]
    fn cleanup_rules_include_machine_and_custom_project_policies() {
        let empty = ServerConfig::from_config(&json!({"settings": {}}));
        assert!(!empty.has_cleanup_rules());

        let machine = ServerConfig::from_config(&json!({"settings": {
            "storageCleanup": {"logsAfterDays": 3}
        }}));
        assert!(machine.has_cleanup_rules());

        let project = ServerConfig::from_config(&json!({"settings": {
            "projectSettingsOverrides": {
                "p1": {"worktreeCleanup": {"mode": "custom", "rules": {
                    "worktreeKeepWhen": "uncommitted-changes",
                    "worktreeAfterDays": null,
                    "worktreeSettledAfterDays": null,
                    "worktreeOnMerge": true,
                    "worktreeOnDelete": false,
                    "worktreeUnchanged": false,
                }}}
            }
        }}));
        assert!(project.has_cleanup_rules());
    }

    #[test]
    fn cleanup_reports_and_database_status_decode_the_contract_shape() {
        let report: StorageCleanupReport = serde_json::from_value(json!({
            "trigger": "manual",
            "startedAt": "2026-12-12T10:00:00.000Z",
            "finishedAt": "2026-12-12T10:00:02.000Z",
            "entries": [{
                "kind": "browser-artifacts",
                "outcome": "removed",
                "reason": "Older than 5 days.",
                "path": null,
                "projectPath": null,
                "threadId": null,
                "threadTitle": null,
                "bytes": 4096,
                "files": 3,
            }],
            "counts": {"removed": 1, "kept": 0, "failed": 0},
            "omittedCount": 0,
            "bytesFreed": 4096,
        }))
        .expect("cleanup report");
        assert_eq!(report.entries[0].files, Some(3));
        assert_eq!(report.bytes_freed, 4096);

        let status: DatabaseStorageStatus = serde_json::from_value(json!({
            "databaseBytes": 4.0 * 1024.0 * 1024.0 * 1024.0,
            "reclaimableBytes": 2.0 * 1024.0 * 1024.0 * 1024.0,
            "incrementalVacuumEnabled": false,
            "compactCommand": "t3 doctor",
            "canReclaim": true,
            "reclaimFailure": "busy",
        }))
        .expect("database status");
        assert!(status.should_recommend());
        assert_eq!(status.reclaim_minutes(), 1);
        assert_eq!(status.reclaim_failure.as_deref(), Some("busy"));

        let incremental: DatabaseStorageStatus = serde_json::from_value(json!({
            "databaseBytes": 4.0 * 1024.0 * 1024.0 * 1024.0,
            "reclaimableBytes": 2.0 * 1024.0 * 1024.0 * 1024.0,
            "incrementalVacuumEnabled": true,
            "compactCommand": "t3 doctor",
        }))
        .expect("incremental database status");
        assert!(!incremental.should_recommend());
    }

    #[test]
    fn maintenance_search_includes_the_storage_rows() {
        assert!(
            MAINTENANCE_ITEMS
                .iter()
                .any(|item| item.id == "storage-artifacts")
        );
        assert!(
            MAINTENANCE_ITEMS
                .iter()
                .any(|item| item.id == "storage-delete-now")
        );
    }
}
