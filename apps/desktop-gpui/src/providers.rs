//! What the composer's model picker trigger shows: the provider instances and the default model
//! selection of a fresh draft, ported from the web (`providerInstances.ts`, `ChatView.tsx`,
//! `ChatView.logic.ts`, `ComposerModelEffort.tsx`). Decoded by hand from `server.getConfig`,
//! which the generated wire types do not cover.

use crate::projects::MachineKind;
use crate::settings_models::{self, CustomModel, ProviderModel, REASONING_DESCRIPTOR_IDS};
use crate::strip::Defaults;
use crate::usage::Limits;
use crate::usage_limits::Native;
use crate::usage_prices::{Price, Snapshot};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

const DEFAULT_ENABLED_OFF_DRIVERS: &[&str] = &[
    "cursor",
    "grok",
    "fx",
    "kiro",
    "muse",
    "pi",
    "opencode",
    "antigravity",
];

/// Variant words that name a tier of a family, not a model (`modelShortName.ts`).
const VARIANT_WORDS: &[&str] = &[
    "pro",
    "flash",
    "mini",
    "max",
    "lite",
    "nano",
    "ultra",
    "plus",
    "fast",
    "turbo",
    "preview",
    "latest",
    "thinking",
    "reasoning",
    "build",
    "code",
    "image",
    "vision",
    "audio",
    "live",
    "custom",
    "tools",
    "exp",
    "experimental",
    "chat",
    "tts",
    "stt",
    "non",
    "transcribe",
];

const FAMILY_PREFIXES: &[&str] = &["Claude ", "GPT-", "GPT ", "Gemini ", "Muse ", "Grok "];

fn lenient_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(Option::<Value>::deserialize(deserializer)?
        .and_then(|value| serde_json::from_value(value).ok()))
}

fn lenient<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let items = Vec::<Value>::deserialize(deserializer)?;
    Ok(items
        .into_iter()
        .filter_map(|item| serde_json::from_value(item).ok())
        .collect())
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Choice {
    id: String,
    label: String,
    #[serde(default)]
    is_default: bool,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
enum Descriptor {
    Select {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        options: Vec<Choice>,
        #[serde(default)]
        current_value: Option<String>,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        prompt_injected_values: Vec<String>,
    },
    Boolean {
        id: String,
        label: String,
        #[serde(default)]
        current_value: Option<bool>,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    #[serde(default, deserialize_with = "lenient")]
    option_descriptors: Vec<Descriptor>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Model {
    slug: String,
    name: String,
    #[serde(default)]
    short_name: Option<String>,
    #[serde(default)]
    sub_provider: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    is_custom: bool,
    #[serde(default)]
    is_default: bool,
    #[serde(default)]
    badge: Option<String>,
    #[serde(default)]
    is_legacy: bool,
    #[serde(default)]
    capabilities: Option<Capabilities>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Provider {
    instance_id: String,
    driver: String,
    /// Absent means it can write text.
    #[serde(default)]
    supports_text_generation: Option<bool>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    accent_color: Option<String>,
    status: String,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    installed: bool,
    #[serde(default)]
    auth: Auth,
    #[serde(default)]
    availability: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    models: Vec<Model>,
    #[serde(default, deserialize_with = "lenient")]
    sub_providers: Vec<SubProvider>,
    /// Kept raw: `usage::Limits` decodes it for the details card.
    #[serde(default)]
    usage_limits: Option<Value>,
    #[serde(default)]
    checked_at: Option<String>,
    #[serde(default)]
    version: Option<String>,
    /// `null` means unknown; absent means a legacy snapshot.
    #[serde(default)]
    installed_version: Option<Option<String>>,
    #[serde(default)]
    badge_label: Option<String>,
    #[serde(default)]
    setup: Option<Setup>,
    #[serde(default)]
    native_sessions: Option<NativeSessions>,
    #[serde(default)]
    configurable_providers: bool,
    #[serde(default)]
    update_state: Option<UpdateState>,
    #[serde(default)]
    unavailable_reason: Option<String>,
    #[serde(default)]
    version_advisory: Option<VersionAdvisory>,
    #[serde(default)]
    compatibility_advisory: Option<CompatibilityAdvisory>,
    #[serde(default)]
    runtime_paths: Option<RuntimePaths>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct SubProvider {
    name: String,
    unavailable_reason: Option<String>,
}

/// `ServerProviderSetup`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    #[serde(default)]
    pub can_authenticate: bool,
    #[serde(default)]
    pub can_install: bool,
    #[serde(default)]
    pub documentation_url: Option<String>,
}

/// `ServerProvider.nativeSessions`: the ACP session operations the agent advertises.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NativeSessions {
    #[serde(default)]
    pub can_list: bool,
    #[serde(default)]
    pub can_load: bool,
    #[serde(default)]
    pub can_resume: bool,
    #[serde(default)]
    pub can_delete: bool,
}

impl NativeSessions {
    pub fn can_import(&self) -> bool {
        self.can_load || self.can_resume
    }
}

/// `ServerProviderUpdateState`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub message: Option<String>,
}

/// `ServerProviderVersionAdvisory`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VersionAdvisory {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub current_version: Option<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub update_command: Option<String>,
    #[serde(default)]
    pub can_update: bool,
    #[serde(default)]
    pub can_install_version: Option<bool>,
    #[serde(default)]
    pub message: Option<String>,
}

/// `ServerProviderCompatibilityAdvisory`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityAdvisory {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub latest_version_status: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub recommended_version: Option<String>,
    #[serde(default)]
    pub recommended_range: Option<String>,
}

/// `ServerProviderRuntimePaths`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePaths {
    #[serde(default)]
    pub home_path: String,
    #[serde(default)]
    pub shadow_home_path: Option<String>,
}

/// The slice of `ServerProviderAuth` the provider list and limits read.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Auth {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub subscription_sharing: Option<bool>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub can_logout: Option<bool>,
    /// `AcpRegistryUrlAuthAction`: the browser step an ACP registry provider needs.
    #[serde(default)]
    pub action: Option<UrlAuthAction>,
}

/// `AcpRegistryUrlAuthAction`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UrlAuthAction {
    pub elicitation_id: String,
    pub url: String,
    pub message: String,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
struct InstanceConfig {
    #[serde(default)]
    driver: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    config: Value,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
struct InstanceOverride {
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ProjectOverride {
    #[serde(default)]
    provider_instances: HashMap<String, InstanceOverride>,
    #[serde(default)]
    default_model_selection: Option<Selection>,
    #[serde(default)]
    default_runtime_mode: Option<String>,
    #[serde(default)]
    default_thread_env_mode: Option<String>,
    #[serde(default)]
    new_worktrees_start_from_origin: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Selection {
    #[serde(default)]
    instance_id: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    model: String,
    #[serde(default)]
    options: Value,
}

impl Selection {
    fn instance(&self) -> Option<&str> {
        self.instance_id.as_deref().or(self.provider.as_deref())
    }

    /// The `{id, value}` selections, from the array form or the legacy object form.
    fn explicit(&self) -> Vec<Value> {
        match &self.options {
            Value::Array(items) => items.clone(),
            Value::Object(map) => map
                .iter()
                .map(|(id, value)| serde_json::json!({"id": id, "value": value}))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Option values by id, from the array form or the legacy object form.
    fn option(&self, id: &str) -> Option<String> {
        let text = |value: &Value| match value {
            Value::String(text) => Some(text.clone()),
            Value::Bool(flag) => Some(flag.to_string()),
            _ => None,
        };
        match &self.options {
            Value::Array(items) => items
                .iter()
                .find(|item| item["id"] == id)
                .and_then(|item| text(&item["value"])),
            Value::Object(map) => map.get(id).and_then(text),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct Favorite {
    provider: String,
    model: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(default)]
    enable_preview_tunnel: Option<bool>,
    /// `None` on servers that predate server-side favorites.
    #[serde(default)]
    favorites: Option<Vec<Favorite>>,
    #[serde(default)]
    provider_instances: HashMap<String, InstanceConfig>,
    #[serde(default)]
    provider_model_preferences: Option<HashMap<String, settings_models::ModelPreferences>>,
    #[serde(default)]
    project_settings_overrides: HashMap<String, ProjectOverride>,
    #[serde(default)]
    default_model_selection: Option<Selection>,
    #[serde(default)]
    default_runtime_mode: Option<String>,
    #[serde(default)]
    default_thread_env_mode: Option<String>,
    #[serde(default)]
    new_worktrees_start_from_origin: Option<bool>,
    /// `usagePriceOverrides`; `None` on servers that do not send it.
    #[serde(default, deserialize_with = "lenient_option")]
    usage_price_overrides: Option<BTreeMap<String, Price>>,
    #[serde(default, deserialize_with = "lenient_option")]
    usage_model_aliases: Option<BTreeMap<String, String>>,
    /// The Labs tab's environment-wide flags (contracts settings.ts).
    #[serde(default)]
    simlock_device_hosts_enabled: bool,
    #[serde(default)]
    guest_sharing_enabled: bool,
    #[serde(default)]
    linked_environments_enabled: bool,
    #[serde(default)]
    workflows_enabled: bool,
    #[serde(default = "default_workflow_skipped_runs_kept")]
    workflow_skipped_runs_kept: u32,
    #[serde(default)]
    prompt_suggestions_enabled: bool,
    #[serde(default)]
    thread_groups_enabled: bool,
    #[serde(default)]
    fast_worktree_checkout: bool,
    #[serde(default)]
    agent_feedback: AgentFeedbackSetting,
    #[serde(default, deserialize_with = "lenient")]
    hidden_thread_tags: Vec<String>,
    #[serde(default)]
    hide_tagged_threads: bool,
    /// The environment-wide icon (contracts settings.ts).
    #[serde(default)]
    environment_icon: Option<String>,
}

fn default_workflow_skipped_runs_kept() -> u32 {
    crate::settings_labs::DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT
}

#[derive(Deserialize)]
struct Config {
    #[serde(default, deserialize_with = "lenient")]
    providers: Vec<Provider>,
    #[serde(default)]
    settings: Settings,
    #[serde(default, rename = "availableEditors", deserialize_with = "lenient")]
    available_editors: Vec<String>,
    #[serde(default, deserialize_with = "lenient_option")]
    environment: Option<EnvironmentConfig>,
    #[serde(default, rename = "managedPolicy", deserialize_with = "lenient_option")]
    managed_policy: Option<ManagedPolicy>,
    #[serde(default, rename = "directEndpoints", deserialize_with = "lenient")]
    direct_endpoints: Vec<crate::settings_access::ServerDirectEndpoint>,
}

#[derive(Default, Deserialize)]
struct EnvironmentConfig {
    #[serde(default)]
    label: String,
    #[serde(default)]
    capabilities: EnvironmentCapabilities,
}

#[derive(Default, Deserialize)]
struct EnvironmentCapabilities {
    #[serde(
        default,
        rename = "fileAttachments",
        deserialize_with = "lenient_option"
    )]
    file_attachments: Option<FileAttachments>,
    #[serde(default, rename = "usageModelAliases")]
    usage_model_aliases: bool,
    #[serde(default, rename = "serverBrowser")]
    server_browser: bool,
    #[serde(default, rename = "localServerStop")]
    local_server_stop: bool,
    #[serde(default, rename = "fastWorktreeCheckout")]
    fast_worktree_checkout: bool,
    #[serde(default, rename = "agentFeedback")]
    agent_feedback: bool,
    #[serde(default, rename = "worktreesDirectory")]
    worktrees_directory: bool,
    #[serde(default, rename = "settledWorktreeCleanup")]
    settled_worktree_cleanup: bool,
    #[serde(default, rename = "storageCleanupRun")]
    storage_cleanup_run: bool,
    #[serde(default, rename = "storageCleanup")]
    storage_cleanup: bool,
    #[serde(default, rename = "projectWorktreeCleanup")]
    project_worktree_cleanup: bool,
    #[serde(default, rename = "threadAutoSettlementScope")]
    thread_auto_settlement_scope: bool,
    #[serde(default, rename = "threadGroups")]
    thread_groups: bool,
    #[serde(default, rename = "issueTrackerAccounts")]
    issue_tracker_accounts: bool,
    #[serde(default)]
    issues: bool,
    #[serde(default, rename = "environmentName")]
    environment_name: bool,
    #[serde(default, rename = "environmentIcon")]
    environment_icon: bool,
}

#[derive(Deserialize)]
struct FileAttachments {
    #[serde(rename = "maxUploadBytes")]
    max_upload_bytes: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct AgentFeedbackSetting {
    #[serde(default)]
    mode: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagedPolicy {
    pub organization: String,
    pub support_url: Option<String>,
    #[serde(default)]
    locked_settings: Vec<String>,
    #[serde(default)]
    limits: Option<ManagedPolicyLimits>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ManagedPolicyLimits {
    #[serde(default)]
    clients: Option<Vec<String>>,
    #[serde(default)]
    telemetry: Option<bool>,
    #[serde(default)]
    connect: Option<bool>,
    #[serde(default)]
    preview_tunnel: Option<bool>,
    #[serde(default)]
    updates: Option<ManagedUpdatesPolicy>,
    #[serde(default)]
    providers: Option<ManagedProviderLimits>,
    #[serde(default, rename = "browserCookieImport")]
    browser_cookie_import: Option<bool>,
    #[serde(default, rename = "maxRuntimeMode")]
    max_runtime_mode: Option<crate::strip::RuntimeMode>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagedUpdatesPolicy {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub allow_nightly: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagedProviderLimits {
    #[serde(default)]
    pub allowed_drivers: Option<Vec<String>>,
    #[serde(default)]
    pub locked_instance_fields: Option<HashMap<String, Vec<String>>>,
}

/// The instance fields an administrator pins, with the explanation the web shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedInstanceLocks {
    pub config_keys: HashSet<String>,
    pub environment_names: HashSet<String>,
    pub whole_environment: bool,
    pub reason: String,
}

impl ManagedPolicy {
    pub fn runtime_mode_ceiling(&self) -> Option<crate::strip::RuntimeMode> {
        self.limits
            .as_ref()
            .and_then(|limits| limits.max_runtime_mode)
    }

    pub fn locks_exactly(&self, path: &str) -> bool {
        self.locked_settings.iter().any(|locked| locked == path)
    }

    pub fn telemetry_disabled(&self) -> bool {
        self.limits.as_ref().and_then(|limits| limits.telemetry) == Some(false)
    }

    pub fn connect_disabled(&self) -> bool {
        self.limits.as_ref().and_then(|limits| limits.connect) == Some(false)
    }

    /// `managedCapabilityDenial(policy, "remoteClients")`: the server refuses every
    /// client outside this machine when its `clients` limit leaves `remote` out.
    pub fn remote_clients_denial(&self) -> Option<String> {
        let clients = self.limits.as_ref()?.clients.as_ref()?;
        (!clients.iter().any(|client| client == "remote")).then(|| {
            format!(
                "{}'s policy does not allow connecting from other devices.",
                self.organization
            )
        })
    }

    /// `managedCapabilityDenial(policy, "connect")`: the row-level reason T3 Connect is managed.
    pub fn connect_denial(&self) -> Option<String> {
        self.connect_disabled()
            .then(|| format!("{}'s policy does not allow T3 Connect.", self.organization))
    }

    pub fn preview_tunnel_disabled(&self) -> bool {
        self.limits
            .as_ref()
            .and_then(|limits| limits.preview_tunnel)
            == Some(false)
    }

    /// `managedCapabilityDenial(policy, "browserCookieImport")`.
    pub fn browser_cookie_import_denial(&self) -> Option<String> {
        (self
            .limits
            .as_ref()
            .and_then(|limits| limits.browser_cookie_import)
            == Some(false))
        .then(|| {
            format!(
                "{}'s policy does not allow importing browser cookies.",
                self.organization
            )
        })
    }

    /// `managedUpdatesDenial`: `updates.mode: "off"` turns off server updates.
    pub fn updates_off(&self) -> bool {
        self.limits
            .as_ref()
            .and_then(|limits| limits.updates.as_ref())
            .is_some_and(|updates| updates.mode == "off")
    }

    /// `managedNightlyDeniedMessage`: only Stable releases may be installed.
    pub fn nightly_updates_denied(&self) -> bool {
        self.limits
            .as_ref()
            .and_then(|limits| limits.updates.as_ref())
            .and_then(|updates| updates.allow_nightly)
            == Some(false)
    }

    /// `isManagedSettingPath`: the path itself, a parent, or a child is locked.
    pub fn locks(&self, path: &str) -> bool {
        self.locked_settings.iter().any(|locked| {
            locked == path
                || locked
                    .strip_prefix(path)
                    .is_some_and(|rest| rest.starts_with('.'))
                || path
                    .strip_prefix(locked)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    }

    pub fn managed_message(&self) -> String {
        format!("Managed by {}.", self.organization)
    }

    /// `isManagedDriverAllowed`: an absent allow-list allows every driver.
    pub fn driver_allowed(&self, driver: &str) -> bool {
        self.limits
            .as_ref()
            .and_then(|limits| limits.providers.as_ref())
            .and_then(|providers| providers.allowed_drivers.as_ref())
            .is_none_or(|allowed| allowed.iter().any(|allowed| allowed == driver))
    }

    /// `disallowedProviderMessage`.
    pub fn disallowed_reason(&self, driver: &str, label: &str) -> Option<String> {
        (!self.driver_allowed(driver)).then(|| {
            format!(
                "{}'s policy does not allow the {label} provider.",
                self.organization
            )
        })
    }

    /// `managedInstanceLocks`.
    pub fn instance_locks(&self, driver: &str) -> Option<ManagedInstanceLocks> {
        let paths = self
            .limits
            .as_ref()?
            .providers
            .as_ref()?
            .locked_instance_fields
            .as_ref()?
            .get(driver)?;
        if paths.is_empty() {
            return None;
        }
        let under = |prefix: &str| {
            paths
                .iter()
                .filter_map(|path| path.strip_prefix(prefix).map(str::to_owned))
                .collect()
        };
        Some(ManagedInstanceLocks {
            config_keys: under("config."),
            environment_names: under("environment."),
            whole_environment: paths.iter().any(|path| path == "environment"),
            reason: self.managed_message(),
        })
    }
}

/// The provider snapshots and settings of one environment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    providers: Vec<Provider>,
    settings: Settings,
    peer_links: bool,
    /// `settings.textGenerators`, in the server's order.
    text_generators: Vec<crate::settings_provider_extras::TextGenerator>,
    available_editors: Vec<String>,
    /// `observability.logsDirectoryPath`. Only the server that reported it can open it.
    logs_directory_path: Option<String>,
    /// `environment.capabilities.fileAttachments.maxUploadBytes`.
    max_file_upload_bytes: Option<u64>,
    /// `server.getConfig` `scratchWorkspaceRoot`, when this server publishes one.
    scratch_workspace_root: Option<String>,
    /// `environment.capabilities.usageModelAliases`.
    usage_model_aliases: bool,
    /// `environment.capabilities.serverBrowser`: the server runs browser tabs and owns profile data.
    server_browser: bool,
    local_server_stop: bool,
    /// `environment.capabilities.worktreesDirectory`.
    worktrees_directory: bool,
    /// `environment.capabilities.settledWorktreeCleanup`.
    settled_worktree_cleanup: bool,
    /// `environment.capabilities.storageCleanupRun`.
    storage_cleanup_run: bool,
    /// `environment.capabilities.storageCleanup`.
    storage_cleanup: bool,
    /// `environment.capabilities.projectWorktreeCleanup`.
    project_worktree_cleanup: bool,
    /// `environment.capabilities.threadAutoSettlementScope`.
    thread_auto_settlement_scope: bool,
    /// `environment.capabilities.threadGroups`.
    thread_groups: bool,
    /// `environment.capabilities.agentFeedback`.
    agent_feedback: bool,
    /// `environment.capabilities.issueTrackerAccounts`.
    issue_tracker_accounts: bool,
    /// `environment.capabilities.issues`: the environment can list issues.
    issues: bool,
    /// `managedPolicy.lockedSettings` names a tracker-account setting.
    managed_issue_trackers: bool,
    /// The server-reported environment name, when the config carries a descriptor.
    environment_label: Option<String>,
    /// `settings.environmentIcon`, resolved against the detected machine by the caller.
    environment_icon: Option<MachineKind>,
    environment_name_supported: bool,
    environment_icon_supported: bool,
    pub managed_policy: Option<ManagedPolicy>,
    fast_worktree_checkout_supported: bool,
    /// The Maintenance tab's environment-wide settings, project overrides and policy.
    maintenance: crate::settings_maintenance::ServerConfig,
    /// The Devices tab's keys.
    devices: crate::settings_devices::DeviceConfig,
    /// The Source control tab's keys.
    source_control: crate::settings_source_control::SourceControlConfig,
    /// The Secrets tab's settings.
    secrets: crate::settings_secrets::Config,
    /// The Tools tab's settings.
    tools: crate::settings_tools::ToolsConfig,
    /// `environment` and `managedPolicy` fields the server update controls read.
    server_maintenance: crate::server_maintenance::Descriptor,
    /// `server.getConfig.directEndpoints`, advertised for links from other machines.
    direct_endpoints: Vec<crate::settings_access::ServerDirectEndpoint>,
}

/// One row of the Providers tab's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceRow {
    pub id: String,
    pub driver: String,
    pub mark: Mark,
    pub enabled: bool,
    pub installed: bool,
    pub status: String,
    pub message: Option<String>,
    pub auth: Auth,
    pub checked_at: Option<String>,
    pub version: Option<String>,
    pub installed_version: Option<Option<String>>,
    pub badge_label: Option<String>,
    pub setup: Option<Setup>,
    pub native_sessions: Option<NativeSessions>,
    pub configurable_providers: bool,
    pub update_state: Option<UpdateState>,
    pub unavailable_reason: Option<String>,
    pub version_advisory: Option<VersionAdvisory>,
    pub compatibility_advisory: Option<CompatibilityAdvisory>,
    pub runtime_paths: Option<RuntimePaths>,
    /// The provider snapshot's models, for the Providers tab's Models section.
    pub models: Vec<ProviderModel>,
}

/// The version advisory as the web's `getProviderVersionAdvisoryPresentation` shapes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Advisory {
    pub title: String,
    pub detail: String,
    pub strong: bool,
    pub target_version: Option<String>,
    pub update_command: Option<String>,
}

/// The one-click action the web's `ProviderVersionUpdateAction` offers for a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateAction {
    Update,
    Reinstall,
    Install { version: String, label: String },
}

impl UpdateAction {
    pub fn label(&self) -> String {
        match self {
            Self::Update => "Update now".to_owned(),
            Self::Reinstall => "Reinstall".to_owned(),
            Self::Install { label, .. } => format!("Install {label}"),
        }
    }

    pub fn target_version(&self) -> Option<&str> {
        match self {
            Self::Install { version, .. } => Some(version),
            _ => None,
        }
    }
}

/// One provider the "Update all" header action updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateCandidate {
    pub instance_id: String,
    pub driver: String,
}

/// `collectProviderUpdateCandidates` followed by `canOneClickUpdateProviderCandidate`.
pub fn update_all_candidates(providers: &[InstanceRow]) -> Vec<UpdateCandidate> {
    let is_candidate = |provider: &InstanceRow| {
        provider.enabled
            && !provider.latest_incompatible()
            && provider.version_advisory.as_ref().is_some_and(|advisory| {
                advisory.status == "behind_latest" && advisory.latest_version.is_some()
            })
    };
    let mut representatives: Vec<&InstanceRow> = Vec::new();
    for candidate in providers.iter().filter(|provider| is_candidate(provider)) {
        match representatives
            .iter_mut()
            .find(|current| current.driver == candidate.driver)
        {
            None => representatives.push(candidate),
            Some(current) => {
                let current_is_default = current.id == current.driver;
                let candidate_is_default = candidate.id == candidate.driver;
                if !current_is_default
                    && (candidate_is_default
                        || candidate.checked_at.as_deref().unwrap_or("")
                            >= current.checked_at.as_deref().unwrap_or(""))
                {
                    *current = candidate;
                }
            }
        }
    }
    representatives
        .into_iter()
        .filter(|candidate| {
            if candidate.update_active()
                || !candidate
                    .version_advisory
                    .as_ref()
                    .is_some_and(|advisory| advisory.can_update)
            {
                return false;
            }
            let mut commands = std::collections::HashSet::new();
            for provider in providers
                .iter()
                .filter(|provider| provider.driver == candidate.driver)
            {
                if !is_candidate(provider) {
                    continue;
                }
                let Some(advisory) = provider.version_advisory.as_ref() else {
                    return false;
                };
                if !advisory.can_update {
                    return false;
                }
                commands.insert(advisory.update_command.clone());
            }
            commands.len() == 1
        })
        .map(|candidate| UpdateCandidate {
            instance_id: candidate.id.clone(),
            driver: candidate.driver.clone(),
        })
        .collect()
}

impl InstanceRow {
    fn antigravity_sign_in_unchecked(&self) -> bool {
        self.driver == "antigravity"
            && self.installed
            && self.status == "warning"
            && self.auth.status == "unknown"
            && self
                .auth
                .kind
                .as_deref()
                .is_none_or(|kind| kind == "oauth-personal" || kind == "oauth-business")
    }

    /// `getProviderStatusKey`.
    pub fn status_key(&self) -> &'static str {
        if !self.enabled {
            return "disabled";
        }
        if self.antigravity_sign_in_unchecked() {
            return "neutral";
        }
        match self.status.as_str() {
            "ready" => "ready",
            "warning" => "warning",
            "error" => "error",
            "disabled" => "disabled",
            _ => "warning",
        }
    }

    /// `providerAuthLabel`.
    pub(crate) fn auth_label(&self) -> Option<String> {
        if self.auth.kind.as_deref() == Some("customEndpoint") {
            return Some("Custom API endpoint".to_owned());
        }
        self.auth.label.clone().or_else(|| self.auth.kind.clone())
    }

    /// `getProviderSummary`.
    pub fn status_summary(&self) -> (String, Option<String>) {
        let message = self
            .message
            .as_deref()
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_owned);
        if !self.enabled || self.status == "disabled" {
            return (
                "Disabled".to_owned(),
                Some(message.unwrap_or_else(|| {
                    "This provider is installed but disabled for new sessions in T3 Code."
                        .to_owned()
                })),
            );
        }
        if !self.installed {
            return (
                "Not found".to_owned(),
                Some(message.unwrap_or_else(|| "CLI not detected on PATH.".to_owned())),
            );
        }
        if self.auth.status == "unauthenticated" {
            let headline = match self.auth_label() {
                Some(label) => format!("Not authenticated \u{b7} {label}"),
                None => "Not authenticated".to_owned(),
            };
            return (headline, message);
        }
        if self.antigravity_sign_in_unchecked() {
            return ("Installed \u{b7} Sign-in not checked".to_owned(), message);
        }
        if self.status == "warning" {
            return (
                "Needs attention".to_owned(),
                Some(message.unwrap_or_else(|| {
                    "The provider is installed, but the server could not fully verify it."
                        .to_owned()
                })),
            );
        }
        if self.status == "error" {
            return (
                "Unavailable".to_owned(),
                Some(
                    message.unwrap_or_else(|| "The provider failed its startup checks.".to_owned()),
                ),
            );
        }
        if self.auth.status == "authenticated" {
            let headline = match self.auth_label() {
                Some(label) => format!("Authenticated \u{b7} {label}"),
                None => "Authenticated".to_owned(),
            };
            return (headline, message);
        }
        ("Available".to_owned(), message)
    }

    /// `getProviderVersionLabel`.
    pub fn version_label(&self) -> Option<String> {
        let version = self.version.as_deref()?;
        if version.is_empty() {
            return None;
        }
        if let Ok(pattern) =
            regex::Regex::new(r"^agy_acp_server_(\d{4})(\d{2})(\d{2})_\d+(?:_(\w+))?$")
            && let Some(captures) = pattern.captures(version)
        {
            let date = format!("{}-{}-{}", &captures[1], &captures[2], &captures[3]);
            return Some(match captures.get(4) {
                Some(candidate) => format!("{date} {}", candidate.as_str()),
                None => date,
            });
        }
        Some(if version.starts_with(|c: char| c.is_ascii_digit()) {
            format!("v{version}")
        } else {
            version.to_owned()
        })
    }

    fn reinstall_needed(&self) -> bool {
        let latest_broken = self
            .compatibility_advisory
            .as_ref()
            .and_then(|advisory| advisory.latest_version_status.as_deref())
            .is_some_and(|status| status == "broken" || status == "unsupported");
        self.installed
            && self.status == "error"
            && self.version.as_deref().is_none_or(str::is_empty)
            && self
                .message
                .as_deref()
                .is_some_and(|message| message.contains("Missing optional dependency"))
            && !latest_broken
            && self
                .version_advisory
                .as_ref()
                .is_some_and(|advisory| advisory.can_update)
            && self
                .version_advisory
                .as_ref()
                .and_then(|advisory| advisory.update_command.as_ref())
                .is_some()
    }

    /// `isProviderUpdateActive`.
    pub fn update_active(&self) -> bool {
        self.update_state
            .as_ref()
            .is_some_and(|update| matches!(update.status.as_str(), "queued" | "running"))
    }

    fn latest_incompatible(&self) -> bool {
        self.compatibility_advisory
            .as_ref()
            .and_then(|advisory| advisory.latest_version_status.as_deref())
            .is_some_and(|status| status == "broken" || status == "unsupported")
    }

    /// `isProviderSettingsUpdateCandidate`.
    fn settings_update_candidate(&self) -> bool {
        self.enabled
            && !self.latest_incompatible()
            && self
                .version_advisory
                .as_ref()
                .is_some_and(|advisory| advisory.status == "behind_latest" && advisory.can_update)
    }

    /// The editor's update button, or `None` when the web would not offer one.
    pub fn update_action(&self) -> Option<UpdateAction> {
        if let Some(compatibility) = self.compatibility_advisory.as_ref()
            && matches!(
                compatibility.status.as_str(),
                "graceful" | "unsupported" | "broken"
            )
            && let Some(target) = compatibility
                .recommended_version
                .as_ref()
                .filter(|version| !version.is_empty())
        {
            let can_install = compatibility
                .message
                .as_deref()
                .is_some_and(|message| !message.is_empty())
                && self
                    .version_advisory
                    .as_ref()
                    .is_some_and(|advisory| advisory.can_install_version == Some(true));
            return can_install.then(|| UpdateAction::Install {
                label: self
                    .version_label_for(target)
                    .unwrap_or_else(|| target.clone()),
                version: target.clone(),
            });
        }
        if self.enabled && self.reinstall_needed() {
            return Some(UpdateAction::Reinstall);
        }
        self.settings_update_candidate()
            .then_some(UpdateAction::Update)
    }

    /// `updateProgress`/`updateProblem` under the editor's action.
    pub fn update_status_line(&self) -> Option<(String, bool)> {
        let update = self.update_state.as_ref()?;
        if self.update_active() {
            let message = update
                .message
                .as_deref()
                .filter(|message| !message.is_empty())
                .unwrap_or("Starting update");
            return Some((message.to_owned(), false));
        }
        matches!(update.status.as_str(), "failed" | "unchanged")
            .then(|| update.message.clone())
            .flatten()
            .map(|message| (message, true))
    }

    /// `getProviderVersionAdvisoryPresentation`, or the reinstall advisory.
    pub fn advisory(&self) -> Option<Advisory> {
        let compatibility = self.compatibility_advisory.as_ref();
        let version_advisory = self.version_advisory.as_ref();
        let latest_incompatible = compatibility
            .and_then(|advisory| advisory.latest_version_status.as_deref())
            .is_some_and(|status| status == "broken" || status == "unsupported");
        if self.enabled
            && let Some(compatibility) = compatibility
            && matches!(
                compatibility.status.as_str(),
                "graceful" | "unsupported" | "broken"
            )
        {
            let target = compatibility.recommended_version.clone();
            let recommendation = target
                .as_deref()
                .and_then(|version| self.version_label_for(version))
                .or_else(|| compatibility.recommended_range.clone());
            let title = match compatibility.status.as_str() {
                "graceful" => "Limited support",
                "unsupported" => "Unsupported version",
                _ => "Known broken version",
            };
            let detail = compatibility.message.clone().unwrap_or_else(|| {
                recommendation.map_or_else(
                    || "Update for full support.".to_owned(),
                    |recommendation| format!("Use {recommendation} for full support."),
                )
            });
            let update_command = if target.is_some()
                || latest_incompatible
                || version_advisory.is_some_and(|advisory| advisory.status == "current")
            {
                None
            } else {
                version_advisory.and_then(|advisory| advisory.update_command.clone())
            };
            return Some(Advisory {
                title: title.to_owned(),
                detail,
                strong: compatibility.status != "graceful",
                target_version: target,
                update_command,
            });
        }
        if let Some(advisory) = version_advisory
            && !matches!(advisory.status.as_str(), "current" | "unknown")
            && !latest_incompatible
        {
            let version = advisory
                .latest_version
                .as_deref()
                .and_then(|version| self.version_label_for(version));
            return Some(Advisory {
                title: "Update available".to_owned(),
                detail: advisory.message.clone().unwrap_or_else(|| {
                    version.map_or_else(
                        || "Update available: install the latest provider version.".to_owned(),
                        |version| format!("Update available: install {version}."),
                    )
                }),
                strong: false,
                target_version: None,
                update_command: advisory.update_command.clone(),
            });
        }
        (self.enabled && self.reinstall_needed()).then(|| Advisory {
            title: "Reinstall needed".to_owned(),
            detail: "This installation is missing files it needs to start. Reinstall it to fix it."
                .to_owned(),
            strong: true,
            target_version: None,
            update_command: version_advisory.and_then(|advisory| advisory.update_command.clone()),
        })
    }

    fn version_label_for(&self, version: &str) -> Option<String> {
        if version.is_empty() {
            return None;
        }
        if let Ok(pattern) =
            regex::Regex::new(r"^agy_acp_server_(\d{4})(\d{2})(\d{2})_\d+(?:_(\w+))?$")
            && let Some(captures) = pattern.captures(version)
        {
            let date = format!("{}-{}-{}", &captures[1], &captures[2], &captures[3]);
            return Some(match captures.get(4) {
                Some(candidate) => format!("{date} {}", candidate.as_str()),
                None => date,
            });
        }
        Some(if version.starts_with(|c: char| c.is_ascii_digit()) {
            format!("v{version}")
        } else {
            version.to_owned()
        })
    }

    /// `getProviderRestartNotice`.
    pub fn restart_notice(&self) -> Option<String> {
        let update = self.update_state.as_ref()?;
        let installed = self.installed_version.as_ref()?.as_ref()?;
        let running = self.version.as_ref()?;
        (update.status == "succeeded" && installed != running)
            .then(|| update.message.clone())
            .flatten()
    }

    /// The badge next to the name: the snapshot's label, else the driver's own.
    pub fn badge(&self) -> Option<String> {
        self.badge_label
            .clone()
            .or_else(|| crate::settings_providers::driver_badge(&self.driver).map(str::to_owned))
    }
}

/// The two-letter instance chip at the icon's bottom-right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    pub initials: String,
    /// Background and foreground as `0xRRGGBB`; `None` uses the card style.
    pub accent: Option<(u32, u32)>,
}

/// What a provider instance's icon shows: the driver's art or initials, plus the instance chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub driver: String,
    pub display_name: String,
    pub badge: Option<Badge>,
}

/// A model chosen in the picker for one composer: the instance it runs on and its slug.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub instance_id: String,
    pub model: String,
    /// The `{id, value}` option selections the user set, as `modelSelection.options` carries them.
    pub options: Vec<Value>,
}

impl Pick {
    pub fn from_setting(value: &Value) -> Option<Self> {
        let selection = Selection::deserialize(value).ok()?;
        Some(Self {
            instance_id: selection.instance()?.to_owned(),
            model: selection.model.clone(),
            options: selection.explicit(),
        })
    }
}

/// One model row of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerModel {
    pub slug: String,
    pub label: String,
    /// The model's full name, for the tooltip.
    pub title: String,
    /// The provider's raw name and short name, which search matches.
    pub name: String,
    pub short_name: Option<String>,
    pub sub_provider: Option<String>,
    pub disabled_reason: Option<String>,
    pub favorite: bool,
    /// Older models sit behind the list's "Show more" unless starred.
    pub legacy: bool,
    pub new: bool,
}

/// One provider instance of the picker's sidebar, with its models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerInstance {
    pub instance_id: String,
    pub mark: Mark,
    pub name: String,
    /// What the sidebar says when the instance cannot take a turn.
    pub unavailable: Option<String>,
    pub models: Vec<PickerModel>,
    pub driver: String,
    /// A configured text-only generator, not a provider instance.
    pub text_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
    pub instance_id: String,
    pub slug: String,
    pub mark: Mark,
    pub model: String,
    pub effort: Option<String>,
    /// Whether the speed control is on a fast tier, which the chip marks with a bolt.
    pub fast: bool,
    /// The effort column and speed control of the model.
    pub controls: Controls,
    /// The `modelSelection.options` a turn on this model sends.
    pub options: Vec<Value>,
    /// The model's full name, for the tooltip.
    pub title: String,
}

struct Entry<'a> {
    provider: &'a Provider,
    enabled: bool,
}

impl Entry<'_> {
    fn available(&self) -> bool {
        self.provider.availability.as_deref() != Some("unavailable")
    }
}

fn entries_of<'a>(
    providers: &'a [Provider],
    settings: &Settings,
    project: Option<&str>,
) -> Vec<Entry<'a>> {
    let mut drivers: Vec<&str> = Vec::new();
    for provider in providers {
        if !drivers.contains(&provider.driver.as_str()) {
            drivers.push(&provider.driver);
        }
    }
    drivers
        .into_iter()
        .flat_map(|driver| {
            let group = || providers.iter().filter(move |p| p.driver == driver);
            group()
                .filter(move |p| p.instance_id == driver)
                .chain(group().filter(move |p| p.instance_id != driver))
        })
        .map(|provider| Entry {
            provider,
            enabled: instance_enabled(settings, project, provider),
        })
        .collect()
}

fn instance_enabled(settings: &Settings, project: Option<&str>, provider: &Provider) -> bool {
    if provider.driver == "grok" {
        return false;
    }
    let id = &provider.instance_id;
    let overridden = project
        .and_then(|project| settings.project_settings_overrides.get(project))
        .and_then(|overrides| overrides.provider_instances.get(id))
        .and_then(|instance| instance.enabled);
    if let Some(enabled) = overridden {
        return enabled;
    }
    match settings.provider_instances.get(id) {
        Some(config) => {
            let driver = config.driver.as_deref().unwrap_or(&provider.driver);
            config_enabled(config, driver)
        }
        None => id == "codex" || id == "claudeAgent",
    }
}

fn instance_rows_of(providers: &[Provider], settings: &Settings) -> Vec<InstanceRow> {
    let entries = entries_of(providers, settings, None);
    entries
        .iter()
        .map(|entry| InstanceRow {
            id: entry.provider.instance_id.clone(),
            driver: entry.provider.driver.clone(),
            mark: mark(&entries, entry),
            enabled: entry.enabled,
            installed: entry.provider.installed,
            status: entry.provider.status.clone(),
            message: entry.provider.message.clone(),
            auth: entry.provider.auth.clone(),
            checked_at: entry.provider.checked_at.clone(),
            version: entry.provider.version.clone(),
            installed_version: entry.provider.installed_version.clone(),
            badge_label: entry.provider.badge_label.clone(),
            setup: entry.provider.setup.clone(),
            native_sessions: entry.provider.native_sessions.clone(),
            configurable_providers: entry.provider.configurable_providers,
            update_state: entry.provider.update_state.clone(),
            unavailable_reason: entry.provider.unavailable_reason.clone(),
            version_advisory: entry.provider.version_advisory.clone(),
            compatibility_advisory: entry.provider.compatibility_advisory.clone(),
            runtime_paths: entry.provider.runtime_paths.clone(),
            models: provider_models(entry.provider, true),
        })
        .collect()
}

/// The Providers tab's rows from an updated provider snapshot (`ServerProviderUpdatedPayload`).
pub fn instance_rows_from_snapshot(
    providers: &Value,
    settings: &Value,
) -> Result<Vec<InstanceRow>, String> {
    let providers: Vec<Provider> =
        serde_json::from_value(providers.clone()).map_err(|error| error.to_string())?;
    let settings: Settings =
        serde_json::from_value(settings.clone()).map_err(|error| error.to_string())?;
    Ok(instance_rows_of(&providers, &settings))
}

impl Catalog {
    pub fn decode(value: Value) -> Result<Self, String> {
        let peer_links = value
            .pointer("/environment/capabilities/peerLinks")
            .and_then(Value::as_bool)
            == Some(true);
        let mut maintenance_descriptor =
            crate::server_maintenance::Descriptor::decode(&value, None);
        let scratch_workspace_root = value
            .get("scratchWorkspaceRoot")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|root| !root.is_empty())
            .map(str::to_owned);
        let logs_directory_path = value
            .pointer("/observability/logsDirectoryPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_owned);
        let devices = crate::settings_devices::DeviceConfig::from_settings(&value["settings"]);
        let source_control =
            crate::settings_source_control::SourceControlConfig::from_config(&value);
        let text_generators = crate::settings_provider_extras::text_generators(&value["settings"]);
        let mut secrets = crate::settings_secrets::Config {
            settings: value["settings"].clone(),
            manageable: value["secretProviderSettings"].as_bool() == Some(true),
            check_supported: value
                .pointer("/environment/capabilities/secretSourceCheck")
                .and_then(Value::as_bool)
                == Some(true),
            providers_restricted: !value["managedPolicy"]["limits"]["providers"]["allowedDrivers"]
                .is_null(),
            managed_policy: None,
            project_provider_overrides: value
                .pointer("/environment/capabilities/projectProviderInstanceOverrides")
                .and_then(Value::as_bool)
                == Some(true),
        };
        let maintenance = crate::settings_maintenance::ServerConfig::from_config(&value);
        let tools = crate::settings_tools::ToolsConfig::from_settings(&value["settings"]);
        let Config {
            providers,
            settings,
            available_editors,
            environment,
            managed_policy,
            direct_endpoints,
        } = serde_json::from_value(value).map_err(|error| error.to_string())?;
        maintenance_descriptor.managed =
            crate::server_maintenance::ManagedUpdates::from_policy(managed_policy.as_ref());
        let managed_issue_trackers = managed_policy.as_ref().is_some_and(|policy| {
            policy.locks("issueTrackers") || policy.locks("issueTrackerAccounts")
        });
        secrets.managed_policy = managed_policy.clone();
        let environment_label = environment
            .as_ref()
            .map(|environment| environment.label.clone())
            .filter(|label| !label.is_empty());
        let environment_icon = settings
            .environment_icon
            .as_deref()
            .map(crate::projects::MachineKind::parse);
        let environment_name_supported = environment
            .as_ref()
            .is_some_and(|environment| environment.capabilities.environment_name);
        let environment_icon_supported = environment
            .as_ref()
            .is_some_and(|environment| environment.capabilities.environment_icon);
        Ok(Self {
            peer_links,
            providers,
            settings,
            text_generators,
            available_editors,
            logs_directory_path,
            devices,
            source_control,
            secrets,
            tools,
            managed_policy,
            maintenance,
            server_maintenance: maintenance_descriptor,
            usage_model_aliases: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.usage_model_aliases),
            server_browser: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.server_browser),
            local_server_stop: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.local_server_stop),
            fast_worktree_checkout_supported: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.fast_worktree_checkout),
            worktrees_directory: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.worktrees_directory),
            settled_worktree_cleanup: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.settled_worktree_cleanup),
            storage_cleanup_run: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.storage_cleanup_run),
            storage_cleanup: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.storage_cleanup),
            project_worktree_cleanup: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.project_worktree_cleanup),
            thread_auto_settlement_scope: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.thread_auto_settlement_scope),
            thread_groups: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.thread_groups),
            agent_feedback: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.agent_feedback),
            issue_tracker_accounts: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.issue_tracker_accounts),
            issues: environment
                .as_ref()
                .is_some_and(|environment| environment.capabilities.issues),
            managed_issue_trackers,
            environment_label,
            environment_icon,
            environment_name_supported,
            environment_icon_supported,
            max_file_upload_bytes: environment
                .and_then(|environment| environment.capabilities.file_attachments)
                .map(|files| files.max_upload_bytes),
            scratch_workspace_root,
            direct_endpoints,
        })
    }

    /// The addresses this environment advertises for links from other machines.
    pub fn direct_endpoints(&self) -> &[crate::settings_access::ServerDirectEndpoint] {
        &self.direct_endpoints
    }

    /// The server's version, update capabilities and policy for update controls.
    pub fn server_maintenance(&self) -> &crate::server_maintenance::Descriptor {
        &self.server_maintenance
    }

    /// The managed scratch workspace (`scratchWorkspaceRoot`), when this server publishes one.
    pub fn scratch_workspace_root(&self) -> Option<&str> {
        self.scratch_workspace_root.as_deref()
    }

    /// The server-reported environment name (`environment.label`).
    pub fn environment_label(&self) -> Option<&str> {
        self.environment_label.as_deref()
    }

    /// The chosen icon (`settings.environmentIcon`), or `None` to follow the detected machine.
    pub fn environment_icon(&self) -> Option<MachineKind> {
        self.environment_icon
    }

    pub fn environment_name_supported(&self) -> bool {
        self.environment_name_supported
    }

    pub fn environment_icon_supported(&self) -> bool {
        self.environment_icon_supported
    }

    /// The environment's prices and mappings as the prices dialog reads them
    /// (`priceTargetsAtom`): mappings only count when the server advertises them.
    pub fn usage_prices(&self) -> Snapshot {
        (
            self.settings.usage_price_overrides.clone(),
            if self.usage_model_aliases {
                self.settings.usage_model_aliases.clone()
            } else {
                None
            },
        )
    }

    /// What the server advertises for file attachments, as `attachments::staging_limit` takes it.
    pub fn file_upload_limit(&self) -> Option<u64> {
        self.max_file_upload_bytes
    }

    /// Whether `model` on `instance_id` is starred.
    pub fn is_favorite(&self, instance_id: &str, model: &str) -> bool {
        self.settings.favorites.as_ref().is_some_and(|favorites| {
            favorites
                .iter()
                .any(|fav| fav.provider == instance_id && fav.model == model)
        })
    }

    pub fn has_favorites(&self) -> bool {
        self.settings
            .favorites
            .as_ref()
            .is_some_and(|favorites| !favorites.is_empty())
    }

    /// Stars or unstars a model in the local copy, like the server's `setModelFavorites` reducer.
    pub fn set_favorite(&mut self, instance_id: &str, model: &str, favorite: bool) {
        let favorites = self.settings.favorites.get_or_insert_with(Vec::new);
        favorites.retain(|fav| !(fav.provider == instance_id && fav.model == model));
        if favorite {
            favorites.push(Favorite {
                provider: instance_id.to_owned(),
                model: model.to_owned(),
            });
        }
    }

    /// The editor ids the server found on its machine (`server.getConfig` `availableEditors`).
    pub fn available_editors(&self) -> &[String] {
        &self.available_editors
    }

    /// The logs directory this server reported. Absent when it published none.
    pub fn logs_directory_path(&self) -> Option<&str> {
        self.logs_directory_path.as_deref()
    }

    /// The attached environment's device settings.
    pub fn devices(&self) -> &crate::settings_devices::DeviceConfig {
        &self.devices
    }

    /// The attached environment's Source control settings.
    pub fn source_control(&self) -> &crate::settings_source_control::SourceControlConfig {
        &self.source_control
    }

    /// The attached environment's configured text-only generators.
    pub fn text_generators(&self) -> &[crate::settings_provider_extras::TextGenerator] {
        &self.text_generators
    }

    /// Whether managed policy allows text generators. An agent-driver allow-list turns them off.
    pub fn allows_text_generators(&self) -> bool {
        !self.secrets.providers_restricted
    }

    /// Whether the attached environment runs server browsers (`capabilities.serverBrowser`).
    pub fn server_browser(&self) -> bool {
        self.server_browser
    }

    #[cfg(unix)]
    pub fn preview_tunnel(&self) -> bool {
        self.settings.enable_preview_tunnel.unwrap_or(true)
            && !self
                .managed_policy
                .as_ref()
                .is_some_and(ManagedPolicy::preview_tunnel_disabled)
    }

    pub fn local_server_stop(&self) -> bool {
        self.local_server_stop
    }

    /// Whether the attached environment supports custom worktree directory (`capabilities.worktreesDirectory`).
    pub fn worktrees_directory(&self) -> bool {
        self.worktrees_directory
    }

    /// Whether the attached environment supports settled worktree cleanup (`capabilities.settledWorktreeCleanup`).
    pub fn settled_worktree_cleanup(&self) -> bool {
        self.settled_worktree_cleanup
    }

    /// Whether the attached environment supports storage cleanup run (`capabilities.storageCleanupRun`).
    pub fn storage_cleanup_run(&self) -> bool {
        self.storage_cleanup_run
    }

    /// Whether the attached environment supports storage cleanup (`capabilities.storageCleanup`).
    pub fn storage_cleanup(&self) -> bool {
        self.storage_cleanup
    }

    /// Whether the attached environment supports project worktree cleanup (`capabilities.projectWorktreeCleanup`).
    pub fn project_worktree_cleanup(&self) -> bool {
        self.project_worktree_cleanup
    }

    /// Whether the Auto-settle Keep threads with a PR control can use its scope setting.
    pub fn thread_auto_settlement_scope(&self) -> bool {
        self.thread_auto_settlement_scope
    }

    /// Whether this machine's Labs -> Thread groups setting is on.
    pub fn thread_groups_enabled(&self) -> bool {
        self.settings.thread_groups_enabled
    }

    /// Whether the attached environment keeps more than one account per tracker.
    pub fn issue_tracker_accounts(&self) -> bool {
        self.issue_tracker_accounts
    }

    /// Whether the attached environment can list issues (`capabilities.issues`).
    pub fn issues_supported(&self) -> bool {
        self.issues
    }

    /// Whether managed policy names an issue-tracker setting.
    pub fn managed_issue_trackers(&self) -> bool {
        self.managed_issue_trackers
    }

    /// The explanation for issue-tracker controls locked by managed policy.
    pub fn managed_issue_trackers_message(&self) -> Option<String> {
        if !self.managed_issue_trackers() {
            return None;
        }
        Some(
            self.managed_policy
                .as_ref()
                .map(|policy| policy.managed_message())
                .unwrap_or_else(|| "This setting is managed by your organization.".to_owned()),
        )
    }

    /// The attached environment's secret providers.
    pub fn secrets(&self) -> &crate::settings_secrets::Config {
        &self.secrets
    }

    /// The attached environment's Labs flags.
    pub fn labs_flags(&self) -> crate::settings_labs::ServerFlags {
        crate::settings_labs::ServerFlags {
            guest_sharing: self.settings.guest_sharing_enabled,
            linked_environments: self.settings.linked_environments_enabled,
            simlock_hosts: self.settings.simlock_device_hosts_enabled,
            mcp_gateway: self.tools.mcp_gateway_enabled,
            workflows: self.settings.workflows_enabled,
            fast_worktree_checkout: self.settings.fast_worktree_checkout,
            fast_worktree_checkout_supported: self.fast_worktree_checkout_supported,
            workflow_skipped_runs_kept: self.settings.workflow_skipped_runs_kept,
            prompt_suggestions: self.settings.prompt_suggestions_enabled,
            thread_groups: self.settings.thread_groups_enabled,
            agent_feedback_mode: crate::settings_labs::AgentFeedbackMode::parse(
                &self.settings.agent_feedback.mode,
            )
            .unwrap_or_default(),
            agent_feedback_supported: self.agent_feedback,
            thread_groups_supported: self.thread_groups,
            managed_organization: self
                .managed_policy
                .as_ref()
                .map(|policy| policy.organization.clone()),
            locked: crate::settings_labs::ServerKey::ALL
                .into_iter()
                .filter(|key| {
                    self.managed_policy
                        .as_ref()
                        .is_some_and(|policy| policy.locks(key.wire()))
                })
                .collect(),
        }
    }

    pub fn offers_peer_links(&self) -> bool {
        self.peer_links && self.settings.linked_environments_enabled
    }

    /// The attached environment's Tools settings.
    pub fn tools(&self) -> &crate::settings_tools::ToolsConfig {
        &self.tools
    }

    /// The Maintenance tab's settings, project overrides, capability and managed policy.
    pub fn maintenance(&self) -> &crate::settings_maintenance::ServerConfig {
        &self.maintenance
    }

    /// The Maintenance tab's flags.
    #[allow(dead_code)]
    pub fn maintenance_flags(&self) -> crate::settings_maintenance::ServerFlags {
        self.maintenance.flags
    }

    /// `hiddenThreadTagsAtom`: `None` while the tag filter is off or has no usable tags.
    pub fn hidden_thread_tags(&self) -> Option<Vec<String>> {
        if !self.settings.hide_tagged_threads {
            return None;
        }
        let tags: Vec<String> = self
            .settings
            .hidden_thread_tags
            .iter()
            .map(|tag| tag.trim().to_owned())
            .filter(|tag| !tag.is_empty())
            .collect();
        (!tags.is_empty()).then_some(tags)
    }

    /// The workspace and permission defaults of a fresh draft in `project`: its override, then the server settings.
    pub fn defaults(&self, project: Option<&str>) -> Defaults {
        let overrides = project.and_then(|id| self.settings.project_settings_overrides.get(id));
        let settings = &self.settings;
        Defaults::resolve(
            overrides
                .and_then(|o| o.default_thread_env_mode.as_deref())
                .or(settings.default_thread_env_mode.as_deref()),
            overrides
                .and_then(|o| o.default_runtime_mode.as_deref())
                .or(settings.default_runtime_mode.as_deref()),
            overrides
                .and_then(|o| o.new_worktrees_start_from_origin)
                .or(settings.new_worktrees_start_from_origin),
        )
    }

    /// The usage limits an instance reports, for the details card's limits row.
    pub fn usage_limits(&self, instance_id: &str) -> Option<Limits> {
        self.providers
            .iter()
            .find(|provider| provider.instance_id == instance_id)
            .and_then(|provider| Limits::decode(provider.usage_limits.as_ref()?))
    }

    /// Each provider as the limits tab reads it.
    pub fn natives(&self) -> Vec<Native> {
        self.providers.iter().map(native).collect()
    }

    /// The Cursor enable prompt needs a ready Cursor instance to show beside.
    pub fn cursor_ready(&self) -> bool {
        self.providers
            .iter()
            .any(|provider| provider.driver == "cursor" && provider.status == "ready")
    }

    /// A provider instance's icon, for the sidebar's thread cards.
    pub fn instance(&self, instance_id: &str) -> Option<Mark> {
        let entries = self.entries(None);
        let entry = entries
            .iter()
            .find(|entry| entry.provider.instance_id == instance_id)?;
        Some(mark(&entries, entry))
    }

    /// The provider instances the Providers tab lists, in the server's order.
    pub fn instance_rows(&self) -> Vec<InstanceRow> {
        instance_rows_of(&self.providers, &self.settings)
    }

    /// The saved custom models of one instance.
    pub fn custom_models(&self, instance_id: &str, driver: &str) -> Vec<CustomModel> {
        let config = self
            .settings
            .provider_instances
            .get(instance_id)
            .map(|instance| instance.config.clone())
            .unwrap_or_else(|| serde_json::json!({}));
        settings_models::custom_models_for(&config, driver)
    }

    /// The model as the sidebar card names it: the instance's short name for the slug, else the slug.
    pub fn model_label(&self, instance_id: &str, slug: &str) -> String {
        self.providers
            .iter()
            .find(|provider| provider.instance_id == instance_id)
            .and_then(|provider| {
                let model = provider.models.iter().find(|model| model.slug == slug)?;
                Some(trigger_model_name(model, &provider.driver))
            })
            .unwrap_or_else(|| slug.to_owned())
    }

    /// The instances the picker lists, in the web's order: the ones enabled for `project`.
    pub fn picker(&self, project: Option<&str>) -> Vec<PickerInstance> {
        let entries = self.entries(project);
        entries
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| {
                let provider = entry.provider;
                let mark = mark(&entries, entry);
                PickerInstance {
                    instance_id: provider.instance_id.clone(),
                    name: mark.display_name.clone(),
                    unavailable: (!entry.available() || provider.status != "ready")
                        .then(|| unavailable_note(&mark.display_name, provider)),
                    models: self.picker_models(provider),
                    driver: provider.driver.clone(),
                    text_only: false,
                    mark,
                }
            })
            .collect()
    }

    pub fn project_model_picker(&self, project: &str) -> Vec<PickerInstance> {
        let mut instances = self.picker(Some(project));
        for instance in &mut instances {
            let Some(provider) = self
                .providers
                .iter()
                .find(|provider| provider.instance_id == instance.instance_id)
            else {
                continue;
            };
            for model in &mut instance.models {
                model.disabled_reason = provider
                    .sub_providers
                    .iter()
                    .find(|backend| Some(backend.name.as_str()) == model.sub_provider.as_deref())
                    .and_then(|backend| backend.unavailable_reason.clone());
            }
            if provider.status == "warning"
                && provider.availability.as_deref() != Some("unavailable")
                && instance.models.iter().any(|model| {
                    provider.sub_providers.iter().any(|backend| {
                        Some(backend.name.as_str()) == model.sub_provider.as_deref()
                            && backend.unavailable_reason.is_none()
                    })
                })
            {
                instance.unavailable = None;
            }
        }
        instances
    }

    /// The models the picker lists for one instance: the web's `getAppModelOptionsForInstance`
    /// (saved custom models, hidden models removed) in the saved order.
    fn picker_models(&self, provider: &Provider) -> Vec<PickerModel> {
        let custom = self.custom_models(&provider.instance_id, &provider.driver);
        let merged = settings_models::merged_models(&provider_models(provider, false), &custom);
        let preferences = self
            .settings
            .provider_model_preferences
            .as_ref()
            .and_then(|preferences| preferences.get(&provider.instance_id))
            .cloned()
            .unwrap_or_default();
        let hidden: HashSet<&str> = preferences
            .hidden_models
            .iter()
            .map(String::as_str)
            .collect();
        let order: HashMap<&str, usize> = preferences
            .model_order
            .iter()
            .enumerate()
            .map(|(index, slug)| (slug.as_str(), index))
            .collect();
        let mut models: Vec<(usize, ProviderModel)> = merged
            .into_iter()
            .enumerate()
            .filter(|(_, model)| model.is_custom || !hidden.contains(model.slug.as_str()))
            .collect();
        models.sort_by_key(|(index, model)| {
            (
                order
                    .get(model.slug.as_str())
                    .copied()
                    .unwrap_or(usize::MAX),
                *index,
            )
        });
        models
            .into_iter()
            .map(|(_, model)| {
                let short = model
                    .short_name
                    .clone()
                    .or_else(|| model_short_name(&model.name, native_families(&provider.driver)));
                let label = match short {
                    Some(short) => display_model_name(&short, model.sub_provider.as_deref()),
                    None => display_model_name(&model.name, model.sub_provider.as_deref()),
                };
                PickerModel {
                    slug: model.slug.clone(),
                    label,
                    title: display_model_name(&model.name, model.sub_provider.as_deref()),
                    name: model.name,
                    short_name: model.short_name,
                    sub_provider: model.sub_provider,
                    disabled_reason: None,
                    favorite: self.is_favorite(&provider.instance_id, &model.slug),
                    legacy: model.legacy,
                    new: model.new,
                }
            })
            .collect()
    }

    /// The starred models as `(instance, model)`.
    pub fn favorites(&self) -> Vec<(String, String)> {
        self.settings
            .favorites
            .iter()
            .flatten()
            .map(|fav| (fav.provider.clone(), fav.model.clone()))
            .collect()
    }

    /// The picker's instances that can write text, for the settings' task pickers.
    pub fn text_picker(&self) -> Vec<PickerInstance> {
        self.text_picker_for(None)
    }

    /// The text-writing instances enabled for `project`; the source control writer model also
    /// applies the project's provider overrides.
    pub fn text_picker_for(&self, project: Option<&str>) -> Vec<PickerInstance> {
        let mute = |id: &str| {
            self.providers.iter().any(|provider| {
                provider.instance_id == id && provider.supports_text_generation == Some(false)
            })
        };
        let mut instances = self.picker(project);
        instances.retain(|instance| !mute(&instance.instance_id));
        instances
    }

    /// The coding agents a review guide may use: text-generation providers, never a text-only
    /// generator. The web filters the same `supportsTextGeneration` flag before its project
    /// enablement pass.
    pub fn agent_picker(&self, project: Option<&str>) -> Vec<PickerInstance> {
        self.text_picker_for(project)
    }

    /// Whether `instance_id` is one of the server's provider instances, as opposed to a
    /// configured text generator that only exists in settings.
    pub fn has_provider(&self, instance_id: &str) -> bool {
        self.providers
            .iter()
            .any(|provider| provider.instance_id == instance_id)
    }

    pub fn setup_target<'a>(
        &'a self,
        project: Option<&str>,
        pick: Option<&'a Pick>,
    ) -> Option<&'a str> {
        pick.map(|pick| pick.instance_id.as_str())
            .or_else(|| {
                project
                    .and_then(|id| self.settings.project_settings_overrides.get(id))
                    .and_then(|overrides| overrides.default_model_selection.as_ref())
                    .and_then(Selection::instance)
            })
            .or_else(|| {
                self.settings
                    .default_model_selection
                    .as_ref()
                    .and_then(Selection::instance)
            })
            .or_else(|| {
                self.providers
                    .iter()
                    .find(|provider| {
                        provider
                            .setup
                            .as_ref()
                            .is_some_and(|setup| setup.can_install || setup.can_authenticate)
                    })
                    .map(|provider| provider.instance_id.as_str())
            })
    }

    /// The choice of `slug` on `instance_id`, when that instance can take a turn and has the model.
    pub fn pick(&self, project: Option<&str>, instance_id: &str, slug: &str) -> Option<Pick> {
        let entries = self.entries(project);
        let entry = entries.iter().find(|entry| {
            entry.provider.instance_id == instance_id
                && entry.enabled
                && entry.available()
                && entry.provider.status != "error"
        })?;
        entry
            .provider
            .models
            .iter()
            .any(|model| model.slug == slug)
            .then(|| Pick {
                instance_id: instance_id.to_owned(),
                model: slug.to_owned(),
                options: Vec::new(),
            })
    }

    /// The trigger a fresh draft in `project` shows; `None` when no provider is selectable.
    #[cfg(test)]
    pub fn trigger(&self, project: Option<&str>) -> Option<Trigger> {
        self.trigger_for(project, None)
    }

    /// The trigger of a draft whose user may have picked a model; a pick that no longer resolves
    /// (the instance was disabled, or went away) falls back to the draft's default.
    pub fn trigger_for(&self, project: Option<&str>, pick: Option<&Pick>) -> Option<Trigger> {
        let entries = self.entries(project);
        let picked = pick.and_then(|pick| {
            let entry = entries.iter().find(|entry| {
                entry.provider.instance_id == pick.instance_id && entry.enabled && entry.available()
            })?;
            let selection = Selection {
                instance_id: Some(pick.instance_id.clone()),
                provider: None,
                model: pick.model.clone(),
                options: Value::Array(pick.options.clone()),
            };
            Some((entry, selection))
        });
        let (entry, requested) = match &picked {
            Some((entry, selection)) => (*entry, Some(selection)),
            None => self.default_entry(&entries, project)?,
        };
        let provider = entry.provider;
        let requested = requested
            .filter(|selection| selection.instance() == Some(provider.instance_id.as_str()));
        let slug = match requested {
            Some(selection) => resolve_model(&provider.models, &selection.model)
                .map(|model| model.slug.clone())
                .unwrap_or_else(|| default_model(provider)),
            None => default_model(provider),
        };
        let shown = provider
            .models
            .iter()
            .find(|model| model.slug == slug)
            .or_else(|| match provider.driver.as_str() {
                "opencode" | "antigravity" => None,
                _ => provider.models.first(),
            });
        let requested = requested.filter(|selection| {
            resolve_model(&provider.models, &selection.model).map(|model| &model.slug)
                == Some(&slug)
        });
        let (model, title, effort, controls) = match shown {
            Some(model) => (
                trigger_model_name(model, &provider.driver),
                display_model_name(&model.name, model.sub_provider.as_deref()),
                effort_word(model, &provider.driver, requested),
                Controls::of(model, &provider.driver, requested),
            ),
            None => {
                let label = if slug.is_empty() {
                    "Choose model".to_owned()
                } else {
                    slug.clone()
                };
                (label.clone(), label, None, Controls::default())
            }
        };
        let options = shown
            .map(|model| sent_options(model, requested))
            .unwrap_or_default();
        Some(Trigger {
            instance_id: provider.instance_id.clone(),
            slug,
            mark: mark(&entries, entry),
            model,
            effort,
            fast: controls.fast(),
            controls,
            options,
            title,
        })
    }

    /// Settings keep a saved unavailable choice visible, and use only explicitly saved options.
    pub fn project_model(&self, project: &str, saved: Option<&Pick>) -> Option<Trigger> {
        let entries = self.entries(Some(project));
        let entry = match saved {
            Some(saved) => entries
                .iter()
                .find(|entry| entry.provider.instance_id == saved.instance_id),
            None => self.automatic_entry(&entries),
        };
        let Some(entry) = entry else {
            let saved = saved?;
            return Some(Trigger {
                instance_id: saved.instance_id.clone(),
                slug: saved.model.clone(),
                mark: Mark {
                    driver: String::new(),
                    display_name: saved.instance_id.clone(),
                    badge: None,
                },
                model: saved.model.clone(),
                effort: None,
                fast: false,
                controls: Controls::default(),
                options: saved.options.clone(),
                title: saved.model.clone(),
            });
        };
        let provider = entry.provider;
        let models = self.picker_models(provider);
        let requested = saved
            .map(|pick| pick.model.clone())
            .unwrap_or_else(|| default_model(provider));
        let available = entry.enabled && entry.available();
        let named = named_model(&provider.models, &requested);
        let preserve_missing = saved.is_some()
            && named.is_none()
            && matches!(
                provider.driver.as_str(),
                "codex" | "opencode" | "antigravity" | "cursor" | "pi" | "acpRegistry"
            )
            && !(matches!(provider.driver.as_str(), "antigravity" | "acpRegistry")
                && requested == default_model(provider))
            && !self
                .settings
                .provider_model_preferences
                .as_ref()
                .and_then(|preferences| preferences.get(&provider.instance_id))
                .is_some_and(|preferences| preferences.hidden_models.contains(&requested));
        let picked = models
            .iter()
            .find(|model| model.slug == requested)
            .or_else(|| {
                let resolved = named.filter(|_| available)?;
                models.iter().find(|model| model.slug == resolved.slug)
            })
            .or_else(|| {
                if !available || preserve_missing {
                    return None;
                }
                let default = default_model(provider);
                models
                    .iter()
                    .find(|model| model.slug == default)
                    .or_else(|| models.first())
            });
        let slug = picked.map_or(requested.as_str(), |model| model.slug.as_str());
        let option_selection = saved.map(|pick| Selection {
            instance_id: Some(pick.instance_id.clone()),
            provider: None,
            model: slug.to_owned(),
            options: Value::Array(pick.options.clone()),
        });
        let shown = provider.models.iter().find(|model| model.slug == slug);
        let controls = shown
            .filter(|_| available)
            .map(|model| Controls::of(model, &provider.driver, option_selection.as_ref()))
            .unwrap_or_default();
        let label = picked.map_or_else(|| slug.to_owned(), |model| model.label.clone());
        Some(Trigger {
            instance_id: provider.instance_id.clone(),
            slug: slug.to_owned(),
            mark: mark(&entries, entry),
            model: label.clone(),
            effort: None,
            fast: false,
            controls,
            options: saved.map_or_else(Vec::new, |pick| pick.options.clone()),
            title: label,
        })
    }

    pub fn project_model_provider_note(&self, project: &str, instance: &str) -> Option<String> {
        let entries = self.entries(Some(project));
        let Some(entry) = entries
            .iter()
            .find(|entry| entry.provider.instance_id == instance)
        else {
            return Some("This provider is not available on this environment.".to_owned());
        };
        let name = mark(&entries, entry).display_name;
        if !entry.enabled {
            Some(format!("{name} is turned off."))
        } else if !entry.available() {
            Some(format!("{name} is unavailable."))
        } else {
            None
        }
    }

    /// Provider instances in the order the web lists them: grouped by driver in first-seen
    /// order, each group's default instance first.
    fn entries(&self, project: Option<&str>) -> Vec<Entry<'_>> {
        entries_of(&self.providers, &self.settings, project)
    }

    /// The entry a fresh draft starts on, with the stored selection that chose it.
    fn default_entry<'a>(
        &'a self,
        entries: &'a [Entry<'a>],
        project: Option<&str>,
    ) -> Option<(&'a Entry<'a>, Option<&'a Selection>)> {
        let project_selection = project
            .and_then(|project| self.settings.project_settings_overrides.get(project))
            .and_then(|overrides| overrides.default_model_selection.as_ref())
            .filter(|selection| {
                entries.iter().any(|entry| {
                    Some(entry.provider.instance_id.as_str()) == selection.instance()
                        && entry.enabled
                })
            });
        let stored = project_selection.or(self.settings.default_model_selection.as_ref());
        if let Some(selection) = stored {
            return selectable(entries, selection.instance()).map(|entry| (entry, Some(selection)));
        }
        self.automatic_entry(entries).map(|entry| (entry, None))
    }

    fn automatic_entry<'a>(&self, entries: &'a [Entry<'a>]) -> Option<&'a Entry<'a>> {
        let first_driver = entries.first().map(|entry| entry.provider.driver.as_str());
        let group: Vec<&Entry> = entries
            .iter()
            .filter(|entry| Some(entry.provider.driver.as_str()) == first_driver)
            .collect();
        first_selectable(group.iter().copied()).or_else(|| first_selectable(entries.iter()))
    }
}

/// `describeUnavailableInstance` for an instance the picker cannot select.
fn unavailable_note(name: &str, provider: &Provider) -> String {
    if provider.status == "disabled" {
        return format!("{name}: Disabled in settings.");
    }
    let kind = match provider.status.as_str() {
        "error" => "Unavailable",
        "warning" => "Limited",
        _ => "Not ready",
    };
    match provider.message.as_deref().map(str::trim) {
        Some(message) if !message.is_empty() => format!("{name}: {kind}. {message}"),
        _ => format!("{name}: {kind}."),
    }
}

fn config_enabled(config: &InstanceConfig, driver: &str) -> bool {
    let flag = config.config["enabled"].as_bool();
    if config.enabled == Some(false) || flag == Some(false) {
        return false;
    }
    config
        .enabled
        .or(flag)
        .unwrap_or(!DEFAULT_ENABLED_OFF_DRIVERS.contains(&driver))
}

fn first_selectable<'a>(
    entries: impl Iterator<Item = &'a Entry<'a>> + Clone,
) -> Option<&'a Entry<'a>> {
    let usable = |entry: &&Entry| entry.enabled && entry.available();
    entries
        .clone()
        .find(|entry| usable(entry) && entry.provider.status == "ready")
        .or_else(|| {
            entries
                .clone()
                .find(|entry| usable(entry) && entry.provider.status != "error")
        })
}

/// The requested instance when it can take a turn, else the first one that can.
fn selectable<'a>(entries: &'a [Entry<'a>], requested: Option<&str>) -> Option<&'a Entry<'a>> {
    entries
        .iter()
        .find(|entry| {
            Some(entry.provider.instance_id.as_str()) == requested
                && entry.enabled
                && entry.available()
        })
        .or_else(|| first_selectable(entries.iter()))
}

/// Slug, then name, then alias, each ignoring case; else the default model, else the first.
fn resolve_model<'a>(models: &'a [Model], requested: &str) -> Option<&'a Model> {
    named_model(models, requested)
        .or_else(|| models.iter().find(|model| model.is_default))
        .or_else(|| models.first())
}

fn named_model<'a>(models: &'a [Model], requested: &str) -> Option<&'a Model> {
    let requested = requested.trim();
    models
        .iter()
        .find(|model| model.slug == requested)
        .or_else(|| {
            models
                .iter()
                .find(|model| model.name.eq_ignore_ascii_case(requested))
        })
        .or_else(|| {
            models.iter().find(|model| {
                model
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(requested))
            })
        })
}

fn default_model(provider: &Provider) -> String {
    let models = &provider.models;
    models
        .iter()
        .find(|model| model.is_default && !model.is_custom)
        .or_else(|| models.iter().find(|model| !model.is_custom))
        .or_else(|| models.first())
        .map(|model| model.slug.clone())
        .unwrap_or_else(|| {
            match provider.driver.as_str() {
                "claudeAgent" => "claude-opus-5-5",
                "cursor" => "auto",
                "grok" => "grok-build",
                "fx" | "kiro" | "acpRegistry" | "pi" => "default",
                "opencode" => "openai/gpt-5",
                _ => "",
            }
            .to_owned()
        })
}

/// The providers of a `server.refreshProviders` reply, `{providers}`.
pub fn natives_from_reply(value: Value) -> Option<Vec<Native>> {
    #[derive(Deserialize)]
    struct Reply {
        #[serde(default, deserialize_with = "lenient")]
        providers: Vec<Provider>,
    }
    let reply: Reply = serde_json::from_value(value).ok()?;
    Some(reply.providers.iter().map(native).collect())
}

fn native(provider: &Provider) -> Native {
    Native {
        instance_id: provider.instance_id.clone(),
        driver: provider.driver.clone(),
        display_name: provider.display_name.clone(),
        accent_color: provider.accent_color.clone(),
        status: provider.status.clone(),
        enabled: provider.enabled,
        installed: provider.installed,
        available: provider.availability.as_deref() != Some("unavailable"),
        authenticated: provider.auth.status == "authenticated",
        email: provider.auth.email.clone(),
        plan: provider.auth.label.clone(),
        workspace_id: provider.auth.workspace_id.clone(),
        sharing: provider.auth.subscription_sharing == Some(true),
        limits: provider.usage_limits.as_ref().and_then(Limits::decode),
    }
}

/// The label of a driver this client knows, else the driver as reported.
pub fn driver_label(driver: &str) -> String {
    match driver {
        "antigravity" | "codex" | "claudeAgent" | "cursor" | "grok" | "fx" | "kiro" | "muse"
        | "acpRegistry" | "pi" | "opencode" => kind_label(driver),
        other => other.to_owned(),
    }
}

fn kind_label(driver: &str) -> String {
    match driver {
        "antigravity" => "Antigravity",
        "codex" => "Codex",
        "claudeAgent" => "Claude",
        "cursor" => "Cursor",
        "grok" => "Grok",
        "fx" => "fx",
        "kiro" => "Kiro",
        "muse" => "Muse Code",
        "acpRegistry" => "ACP Registry",
        "pi" => "Pi",
        "opencode" => "OpenCode",
        other => return humanize(other),
    }
    .to_owned()
}

fn humanize(slug: &str) -> String {
    let mut spaced = String::new();
    let mut previous = ' ';
    for ch in slug.chars() {
        if previous.is_ascii_lowercase() && ch.is_ascii_uppercase() {
            spaced.push(' ');
        }
        spaced.push(if matches!(ch, '_' | '-') { ' ' } else { ch });
        previous = ch;
    }
    let mut out = String::new();
    let mut word_start = true;
    for ch in spaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
    {
        out.extend(if word_start {
            ch.to_uppercase().collect::<Vec<_>>()
        } else {
            vec![ch]
        });
        word_start = !ch.is_alphanumeric();
    }
    out
}

fn display_name(provider: &Provider) -> String {
    let named = provider.display_name.as_deref().map(str::trim);
    let kind = kind_label(&provider.driver);
    if let Some(name) = named.filter(|name| !name.is_empty() && *name != kind) {
        return name.to_owned();
    }
    if provider.instance_id != provider.driver {
        let humanized = humanize(&provider.instance_id);
        if !humanized.is_empty() {
            return humanized;
        }
    }
    named
        .filter(|name| !name.is_empty())
        .map_or(kind, str::to_owned)
}

fn accent(provider: &Provider) -> Option<u32> {
    normalize_accent(provider.accent_color.as_deref()?)
}

/// `normalizeProviderAccentColor`: a trimmed `#RRGGBB`.
pub fn normalize_accent(color: &str) -> Option<u32> {
    let color = color.trim();
    let hex = color.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// Black or white, whichever contrasts more with `color` (WCAG relative luminance).
fn accent_foreground(color: u32) -> u32 {
    let channel = |shift: u32| {
        let value = f64::from((color >> shift) & 0xff) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
    if (luminance + 0.05) / 0.05 >= 1.05 / (luminance + 0.05) {
        0x000000
    } else {
        0xffffff
    }
}

fn show_badge(entries: &[Entry], entry: &Entry) -> bool {
    if accent(entry.provider).is_some() {
        return true;
    }
    entries
        .iter()
        .filter(|candidate| candidate.provider.driver == entry.provider.driver)
        .filter(|candidate| !entry.enabled || candidate.enabled)
        .count()
        > 1
}

fn mark(entries: &[Entry], entry: &Entry) -> Mark {
    let display_name = display_name(entry.provider);
    Mark {
        driver: entry.provider.driver.clone(),
        badge: show_badge(entries, entry).then(|| badge(entry.provider, &display_name)),
        display_name,
    }
}

fn badge(provider: &Provider, display_name: &str) -> Badge {
    accent_badge(display_name, accent(provider))
}

pub fn accent_badge(display_name: &str, accent: Option<u32>) -> Badge {
    Badge {
        initials: initials(display_name),
        accent: accent.map(|color| (color, accent_foreground(color))),
    }
}

fn is_separator(ch: char) -> bool {
    let ascii_punctuation = ch.is_ascii_punctuation() && !"$+<=>^`|~".contains(ch);
    let general_punctuation = matches!(ch, '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}');
    (ascii_punctuation || general_punctuation) && ch != '\'' && ch != '\u{2019}'
}

/// First two letters of a one-word name, else the first letter of the first two words.
pub fn initials(label: &str) -> String {
    let spaced: String = label
        .chars()
        .map(|ch| if is_separator(ch) { ' ' } else { ch })
        .collect();
    let words: Vec<&str> = spaced
        .split_whitespace()
        .map(|word| word.trim_matches(|ch| ch == '\'' || ch == '\u{2019}'))
        .filter(|word| !word.is_empty())
        .collect();
    match words.as_slice() {
        [] => String::new(),
        [word] => word.chars().take(2).collect::<String>().to_uppercase(),
        [first, second, ..] => [first, second]
            .iter()
            .filter_map(|word| word.chars().next())
            .collect::<String>()
            .to_uppercase(),
    }
}

fn non_version_words(text: &str) -> Vec<String> {
    let mut stripped = String::new();
    let mut depth = 0;
    for ch in text.chars() {
        match ch {
            '(' => depth += 1,
            ')' if depth > 0 => {
                depth -= 1;
                stripped.push(' ');
            }
            _ if depth == 0 => stripped.push(ch),
            _ => {}
        }
    }
    stripped
        .split(|ch: char| ch.is_whitespace() || ch == '-')
        .filter(|word| !word.is_empty() && !is_version(word))
        .map(str::to_owned)
        .collect()
}

fn is_version(word: &str) -> bool {
    let word = word.strip_prefix(['v', 'V']).unwrap_or(word);
    let word = match word.strip_suffix(|ch: char| ch.is_ascii_alphabetic()) {
        Some(rest) if rest.ends_with(|ch: char| ch.is_ascii_digit()) => rest,
        _ => word,
    };
    !word.is_empty()
        && word
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn names_model(text: &str) -> bool {
    non_version_words(text)
        .iter()
        .any(|word| !VARIANT_WORDS.contains(&word.to_lowercase().as_str()))
}

fn native_families(driver: &str) -> &'static [&'static str] {
    match driver {
        "codex" => &["GPT-", "GPT "],
        "claudeAgent" => &["Claude "],
        "cursor" | "grok" => &["Grok "],
        "antigravity" => &["Gemini "],
        "muse" => &["Muse "],
        _ => &[],
    }
}

/// `^[A-Z][\w.&\- ]{0,24}: (?=\S)`
fn strip_vendor_prefix(name: &str) -> &str {
    let Some(colon) = name.find(": ") else {
        return name;
    };
    let head = &name[..colon];
    let valid = head.chars().count() <= 25
        && head.starts_with(|ch: char| ch.is_ascii_uppercase())
        && head
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '.' | '&' | '-' | ' '));
    let rest = &name[colon + 2..];
    if valid && rest.starts_with(|ch: char| !ch.is_whitespace()) {
        rest
    } else {
        name
    }
}

fn model_short_name(name: &str, native: &[&str]) -> Option<String> {
    let unprefixed = strip_vendor_prefix(name);
    let without_family = FAMILY_PREFIXES
        .iter()
        .find(|prefix| unprefixed.starts_with(**prefix))
        .and_then(|prefix| {
            let rest = unprefixed[prefix.len()..].trim();
            let keep = if native.contains(prefix) {
                !non_version_words(rest).is_empty()
            } else {
                names_model(rest)
            };
            keep.then(|| {
                if rest.contains(char::is_whitespace) {
                    rest.to_owned()
                } else {
                    rest.replace('-', " ")
                }
            })
        });
    let short = without_family.unwrap_or_else(|| {
        if names_model(unprefixed) {
            unprefixed.to_owned()
        } else {
            name.to_owned()
        }
    });
    (short != name).then_some(short)
}

/// Drops a leading `qualifier` and its separator (`stripLeadingQualifier`).
fn display_model_name(name: &str, qualifier: Option<&str>) -> String {
    let Some(qualifier) = qualifier
        .map(str::trim)
        .filter(|qualifier| !qualifier.is_empty())
    else {
        return name.to_owned();
    };
    let lower_name = name.to_lowercase();
    let lower_qualifier = qualifier.to_lowercase();
    let Some(rest) = lower_name
        .strip_prefix(&lower_qualifier)
        .filter(|_| name.is_char_boundary(lower_qualifier.len()))
        .map(|_| &name[lower_qualifier.len()..])
    else {
        return name.to_owned();
    };
    let after = rest.trim_start();
    let separated = after.len() < rest.len() || after.starts_with(['.', ':', '/', '-']);
    if !separated {
        return name.to_owned();
    }
    let stripped = after
        .strip_prefix(['.', ':', '/', '-'])
        .unwrap_or(after)
        .trim();
    if stripped.is_empty() {
        name.to_owned()
    } else {
        stripped.to_owned()
    }
}

fn trigger_model_name(model: &Model, driver: &str) -> String {
    let short = model
        .short_name
        .clone()
        .or_else(|| model_short_name(&model.name, native_families(driver)));
    match short {
        Some(short) => display_model_name(&short, model.sub_provider.as_deref()),
        None => display_model_name(&model.name, model.sub_provider.as_deref()),
    }
}

fn provider_models(provider: &Provider, with_capabilities: bool) -> Vec<ProviderModel> {
    provider
        .models
        .iter()
        .map(|model| ProviderModel {
            slug: model.slug.clone(),
            name: model.name.clone(),
            is_custom: model.is_custom,
            capabilities: with_capabilities
                .then(|| {
                    model
                        .capabilities
                        .as_ref()
                        .and_then(|capabilities| serde_json::to_value(capabilities).ok())
                })
                .flatten(),
            short_name: model.short_name.clone(),
            sub_provider: model.sub_provider.clone(),
            legacy: model.is_legacy,
            new: model.badge.as_deref() == Some("new"),
        })
        .collect()
}

fn is_reasoning(descriptor: &Descriptor) -> bool {
    match descriptor {
        Descriptor::Select { id, role, .. } => {
            role.as_deref() == Some("reasoning") || REASONING_DESCRIPTOR_IDS.contains(&id.as_str())
        }
        Descriptor::Boolean { id, .. } => REASONING_DESCRIPTOR_IDS.contains(&id.as_str()),
    }
}

fn is_speed_control(descriptor: &Descriptor, driver: &str) -> bool {
    match descriptor {
        Descriptor::Select { id, .. } => driver == "codex" && id == "serviceTier",
        Descriptor::Boolean { id, .. } => id == "fastMode",
    }
}

/// The reasoning control's current setting, such as `High`.
fn effort_word(model: &Model, driver: &str, selection: Option<&Selection>) -> Option<String> {
    let descriptors = &model.capabilities.as_ref()?.option_descriptors;
    let candidates = || {
        descriptors
            .iter()
            .filter(|descriptor| !is_speed_control(descriptor, driver))
    };
    let reasoning = candidates()
        .filter(|descriptor| matches!(descriptor, Descriptor::Select { .. }))
        .chain(candidates().filter(|descriptor| matches!(descriptor, Descriptor::Boolean { .. })))
        .find(|descriptor| is_reasoning(descriptor))?;
    match reasoning {
        Descriptor::Select {
            id,
            options,
            current_value,
            ..
        } => {
            let current = selection
                .and_then(|selection| selection.option(id))
                .or_else(|| current_value.clone())
                .or_else(|| {
                    options
                        .iter()
                        .find(|option| option.is_default)
                        .map(|option| option.id.clone())
                })?;
            options
                .iter()
                .find(|option| option.id == current)
                .map(|option| option.label.clone())
        }
        Descriptor::Boolean {
            id,
            label,
            current_value,
        } => {
            let on = selection
                .and_then(|selection| selection.option(id))
                .map(|value| value == "true")
                .or(*current_value)
                == Some(true);
            Some(format!("{label} {}", if on { "On" } else { "Off" }))
        }
    }
}

/// One row of the effort column, or one segment of the speed control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    /// What `modelSelection.options` carries for this level: a choice id or a flag.
    pub value: Value,
    pub label: String,
    pub is_default: bool,
    pub selected: bool,
    pub description: Option<String>,
}

/// A model option the picker edits: a select's choices, or a flag as Off and On.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub id: String,
    pub label: String,
    pub flag: bool,
    pub levels: Vec<Level>,
}

impl Control {
    pub fn current(&self) -> Option<&Level> {
        self.levels.iter().find(|level| level.selected)
    }

    /// The level after the selected one, wrapping: what clicking a menu-less option row picks.
    pub fn next(&self) -> Option<&Level> {
        let at = self.levels.iter().position(|level| level.selected);
        self.levels
            .get(at.map_or(0, |index| (index + 1) % self.levels.len()))
    }
}

/// What the picker's effort column and footer offer for the selected model
/// (`ComposerModelEffort.tsx`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    /// The reasoning control, listed under the column header.
    pub effort: Option<Control>,
    /// The remaining options, one row each below the levels.
    pub others: Vec<Control>,
    /// The footer's speed segments: a service tier, or Standard and Fast.
    pub speed: Option<Control>,
    /// What the settings' `TraitsPicker` pill shows and lists.
    pub traits: Traits,
}

/// `TraitsPicker`: the pill's label and its menu groups, selects first, then flags as On and Off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Traits {
    pub label: String,
    pub groups: Vec<Control>,
}

impl Controls {
    fn of(model: &Model, driver: &str, selection: Option<&Selection>) -> Self {
        let Some(capabilities) = &model.capabilities else {
            return Self::default();
        };
        let descriptors = &capabilities.option_descriptors;
        let selects = descriptors
            .iter()
            .filter(|descriptor| matches!(descriptor, Descriptor::Select { .. }));
        let flags = descriptors
            .iter()
            .filter(|descriptor| matches!(descriptor, Descriptor::Boolean { .. }));
        let (speeds, column): (Vec<&Descriptor>, Vec<&Descriptor>) = selects
            .chain(flags)
            .partition(|descriptor| is_speed_control(descriptor, driver));
        let effort_at = column
            .iter()
            .position(|descriptor| is_reasoning(descriptor));
        let mut controls: Vec<Option<Control>> = column
            .iter()
            .map(|descriptor| control(descriptor, selection, false))
            .collect();
        let effort = effort_at.and_then(|index| controls[index].take());
        Self {
            effort,
            others: controls.into_iter().flatten().collect(),
            speed: speeds
                .first()
                .and_then(|descriptor| control(descriptor, selection, true)),
            traits: Traits::of(descriptors, selection),
        }
    }

    /// Whether the speed control sits on a fast tier.
    fn fast(&self) -> bool {
        self.speed
            .as_ref()
            .and_then(Control::current)
            .is_some_and(|level| is_fast_label(&level.label))
    }

    /// What each row of the effort column sets, in order: an option id and its value.
    pub fn actions(&self) -> Vec<(String, Value)> {
        let effort = self.effort.iter().flat_map(|control| {
            control
                .levels
                .iter()
                .map(|level| (control.id.clone(), level.value.clone()))
        });
        let others = self.others.iter().filter_map(|control| {
            control
                .next()
                .map(|level| (control.id.clone(), level.value.clone()))
        });
        effort.chain(others).collect()
    }

    /// The column header: the effort control's name, else "Options", else "Effort".
    pub fn title(&self) -> String {
        match &self.effort {
            Some(effort) if !effort.label.is_empty() => effort.label.clone(),
            None if !self.others.is_empty() => "Options".to_owned(),
            _ => "Effort".to_owned(),
        }
    }
}

pub fn is_fast_label(label: &str) -> bool {
    label == "Fast" || label == "Ultrafast"
}

impl Traits {
    fn of(descriptors: &[Descriptor], selection: Option<&Selection>) -> Self {
        let selects = descriptors
            .iter()
            .filter(|descriptor| matches!(descriptor, Descriptor::Select { .. }));
        let flags = descriptors
            .iter()
            .filter(|descriptor| matches!(descriptor, Descriptor::Boolean { .. }));
        Self {
            label: traits_label(descriptors, selection),
            groups: selects
                .chain(flags)
                .filter_map(|descriptor| control(descriptor, selection, false))
                .collect(),
        }
    }
}

/// The select's chosen option id: the selection, else the descriptor's value, else its default.
fn chosen_option(
    id: &str,
    options: &[Choice],
    current_value: &Option<String>,
    selection: Option<&Selection>,
) -> Option<String> {
    selection
        .and_then(|selection| selection.option(id))
        .or_else(|| current_value.clone())
        .or_else(|| {
            options
                .iter()
                .find(|option| option.is_default)
                .map(|option| option.id.clone())
        })
}

fn flag_on(id: &str, current_value: Option<bool>, selection: Option<&Selection>) -> bool {
    selection
        .and_then(|selection| selection.option(id))
        .map(|value| value == "true")
        .or(current_value)
        == Some(true)
}

/// `buildTraitsTriggerDisplay` (modelTraits.ts): each option's current label joined with " · ",
/// the Fast and Ultrafast tiers folded into the reasoning label.
fn traits_label(descriptors: &[Descriptor], selection: Option<&Selection>) -> String {
    let mut fallback: Option<String> = None;
    let mut speed: Option<&str> = None;
    let mut reasoning_at: Option<usize> = None;
    let mut labels: Vec<String> = Vec::new();
    for descriptor in descriptors {
        match descriptor {
            Descriptor::Boolean {
                id, current_value, ..
            } if id == "fastMode" => {
                speed = flag_on(id, *current_value, selection).then_some("Fast");
                fallback = Some(speed.unwrap_or("Normal").to_owned());
                continue;
            }
            Descriptor::Boolean {
                id,
                label,
                current_value,
            } if id == "ultracode" => {
                if flag_on(id, *current_value, selection) {
                    labels.push(label.clone());
                }
                continue;
            }
            Descriptor::Select {
                id,
                options,
                current_value,
                ..
            } if id == "serviceTier" => {
                let current = chosen_option(id, options, current_value, selection);
                let fast = options.iter().find(|option| option.label == "Fast");
                let ultrafast = options.iter().find(|option| option.label == "Ultrafast");
                let current = current.as_deref();
                if ((fast.is_some() || ultrafast.is_some()) && current == Some("default"))
                    || fast.is_some_and(|tier| current == Some(tier.id.as_str()))
                    || ultrafast.is_some_and(|tier| current == Some(tier.id.as_str()))
                {
                    speed = if ultrafast.is_some_and(|tier| current == Some(tier.id.as_str())) {
                        Some("Ultrafast")
                    } else if fast.is_some_and(|tier| current == Some(tier.id.as_str())) {
                        Some("Fast")
                    } else {
                        None
                    };
                    fallback = Some(
                        options
                            .iter()
                            .find(|option| Some(option.id.as_str()) == current)
                            .map_or("Normal", |option| option.label.as_str())
                            .to_owned(),
                    );
                    continue;
                }
            }
            _ => {}
        }
        let label = match descriptor {
            Descriptor::Boolean {
                id,
                label,
                current_value,
            } => Some(format!(
                "{label} {}",
                if flag_on(id, *current_value, selection) {
                    "On"
                } else {
                    "Off"
                }
            )),
            Descriptor::Select {
                id,
                label,
                options,
                current_value,
                ..
            } => chosen_option(id, options, current_value, selection)
                .and_then(|current| {
                    options
                        .iter()
                        .find(|option| option.id == current)
                        .map(|option| option.label.clone())
                })
                .or_else(|| (id == "thinking").then(|| label.clone())),
        };
        if let Some(label) = label.filter(|label| !label.is_empty()) {
            if reasoning_at.is_none()
                && matches!(descriptor, Descriptor::Select { .. })
                && is_reasoning(descriptor)
            {
                reasoning_at = Some(labels.len());
            }
            labels.push(label);
        }
    }
    if labels.is_empty()
        && let Some(fallback) = fallback
    {
        return fallback;
    }
    if let Some(speed) = speed {
        match reasoning_at {
            Some(at) => labels[at] = format!("{} {speed}", labels[at]),
            None => labels.push(speed.to_owned()),
        }
    }
    labels.join(" \u{b7} ")
}

/// A select's choices (minus the ones a prompt prefix selects) or a flag, with the current one marked.
fn control(descriptor: &Descriptor, selection: Option<&Selection>, speed: bool) -> Option<Control> {
    match descriptor {
        Descriptor::Select {
            id,
            label,
            options,
            current_value,
            prompt_injected_values,
            ..
        } => {
            let current = selection
                .and_then(|selection| selection.option(id))
                .or_else(|| current_value.clone())
                .or_else(|| {
                    options
                        .iter()
                        .find(|option| option.is_default)
                        .map(|option| option.id.clone())
                });
            let levels: Vec<Level> = options
                .iter()
                .filter(|option| !prompt_injected_values.contains(&option.id))
                .map(|option| Level {
                    value: Value::String(option.id.clone()),
                    label: option.label.clone(),
                    is_default: option.is_default,
                    selected: current.as_deref() == Some(option.id.as_str()),
                    description: option.description.clone().filter(|text| !text.is_empty()),
                })
                .collect();
            (!levels.is_empty()).then(|| Control {
                id: id.clone(),
                label: label.clone(),
                flag: false,
                levels,
            })
        }
        Descriptor::Boolean {
            id,
            label,
            current_value,
        } => {
            let on = selection
                .and_then(|selection| selection.option(id))
                .map(|value| value == "true")
                .or(*current_value)
                == Some(true);
            let names = if speed {
                [(false, "Standard"), (true, "Fast")]
            } else {
                [(true, "On"), (false, "Off")]
            };
            Some(Control {
                id: id.clone(),
                label: label.clone(),
                flag: true,
                levels: names
                    .into_iter()
                    .map(|(value, name)| Level {
                        value: Value::Bool(value),
                        label: name.to_owned(),
                        is_default: false,
                        selected: on == value,
                        description: None,
                    })
                    .collect(),
            })
        }
    }
}

/// `options` with `id` set to `value`: the option selections after the user picks a level.
pub fn with_option(options: &[Value], id: &str, value: Value) -> Vec<Value> {
    let entry = serde_json::json!({"id": id, "value": value});
    let mut next: Vec<Value> = options
        .iter()
        .filter(|option| option["id"] != id)
        .cloned()
        .collect();
    next.push(entry);
    next
}

/// The options a turn sends: the user's selections for this model's options, plus Fast mode off
/// when the model has that flag and nothing set it (`withImplicitFastModeDefault`).
fn sent_options(model: &Model, selection: Option<&Selection>) -> Vec<Value> {
    let descriptors = model
        .capabilities
        .as_ref()
        .map(|capabilities| capabilities.option_descriptors.as_slice())
        .unwrap_or_default();
    let known = |id: &str| {
        descriptors.iter().any(|descriptor| match descriptor {
            Descriptor::Select { id: known, .. } | Descriptor::Boolean { id: known, .. } => {
                known == id
            }
        })
    };
    let mut options: Vec<Value> = selection
        .map(Selection::explicit)
        .unwrap_or_default()
        .into_iter()
        .filter(|option| option["id"].as_str().is_some_and(known))
        .collect();
    let has_fast_flag = descriptors
        .iter()
        .any(|descriptor| matches!(descriptor, Descriptor::Boolean { id, .. } if id == "fastMode"));
    if has_fast_flag && !options.iter().any(|option| option["id"] == "fastMode") {
        options.push(serde_json::json!({"id": "fastMode", "value": false}));
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strip::{EnvMode, RuntimeMode};
    use serde_json::json;

    fn model(slug: &str, name: &str, is_default: bool) -> Value {
        json!({"slug": slug, "name": name, "isCustom": false, "isDefault": is_default, "capabilities": null})
    }

    fn provider(instance: &str, driver: &str, status: &str, models: Vec<Value>) -> Value {
        json!({"instanceId": instance, "driver": driver, "status": status, "models": models})
    }

    fn catalog(providers: Vec<Value>, settings: Value) -> Catalog {
        Catalog::decode(json!({"providers": providers, "settings": settings})).unwrap()
    }

    #[test]
    fn hidden_thread_tags_follow_the_server_filter_setting() {
        let filtered = catalog(
            Vec::new(),
            json!({
                "hideTaggedThreads": true,
                "hiddenThreadTags": [" private ", "", 7, "client"]
            }),
        );
        assert_eq!(
            filtered.hidden_thread_tags(),
            Some(vec!["private".to_owned(), "client".to_owned()])
        );
        assert_eq!(
            catalog(Vec::new(), json!({"hideTaggedThreads": false})).hidden_thread_tags(),
            None
        );
        assert_eq!(
            catalog(
                Vec::new(),
                json!({"hideTaggedThreads": true, "hiddenThreadTags": []})
            )
            .hidden_thread_tags(),
            None
        );
    }

    fn descriptors(value: Value) -> Vec<Descriptor> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn the_traits_pill_joins_each_options_label() {
        let found = descriptors(json!([
            {"type": "select", "id": "reasoningEffort", "label": "Reasoning",
             "options": [
                {"id": "low", "label": "Low"},
                {"id": "medium", "label": "Medium", "isDefault": true}
             ]},
            {"type": "boolean", "id": "fastMode", "label": "Fast Mode", "currentValue": false},
        ]));
        assert_eq!(traits_label(&found, None), "Medium");
        let picked = Selection {
            instance_id: Some("codex".into()),
            provider: None,
            model: "gpt".into(),
            options: json!([{"id": "reasoningEffort", "value": "low"}]),
        };
        assert_eq!(traits_label(&found, Some(&picked)), "Low");
        let fast = Selection {
            options: json!([{"id": "fastMode", "value": "true"}]),
            ..picked
        };
        assert_eq!(traits_label(&found, Some(&fast)), "Medium Fast");
    }

    #[test]
    fn the_traits_menu_lists_selects_before_flags() {
        let found = descriptors(json!([
            {"type": "boolean", "id": "thinking", "label": "Thinking", "currentValue": true},
            {"type": "select", "id": "effort", "label": "Effort",
             "options": [{"id": "a", "label": "A", "isDefault": true}]},
        ]));
        let ids: Vec<_> = Traits::of(&found, None)
            .groups
            .into_iter()
            .map(|group| group.id)
            .collect();
        assert_eq!(ids, ["effort", "thinking"]);
    }

    #[test]
    fn text_picker_skips_instances_that_cannot_write_text() {
        let mut quiet = provider("quiet", "cursor", "ready", vec![]);
        quiet["supportsTextGeneration"] = json!(false);
        let catalog = catalog(
            vec![provider("codex", "codex", "ready", vec![]), quiet],
            json!({}),
        );
        let ids: Vec<_> = catalog
            .text_picker()
            .into_iter()
            .map(|instance| instance.instance_id)
            .collect();
        assert_eq!(ids, ["codex"]);
    }

    #[test]
    fn the_installed_editors_ride_along_and_default_to_none() {
        let with = Catalog::decode(json!({
            "providers": [], "settings": {}, "availableEditors": ["zed", "file-manager"],
        }))
        .unwrap();
        assert_eq!(with.available_editors(), ["zed", "file-manager"]);
        assert!(catalog(vec![], json!({})).available_editors().is_empty());
    }

    #[test]
    fn direct_endpoints_are_read_from_the_server_config() {
        let value = json!({
            "providers": [],
            "settings": {},
            "directEndpoints": [
                {"kind": "lan", "httpBaseUrl": "http://192.168.1.42:3773/"},
                {"kind": "tailnet", "httpBaseUrl": "http://100.84.12.7:3773/"}
            ]
        });
        let config: Config = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(config.direct_endpoints.len(), 2);
        let decoded = Catalog::decode(value).unwrap();
        assert_eq!(
            decoded
                .direct_endpoints()
                .iter()
                .map(|endpoint| endpoint.http_base_url.as_str())
                .collect::<Vec<_>>(),
            ["http://192.168.1.42:3773/", "http://100.84.12.7:3773/"]
        );
        assert!(catalog(vec![], json!({})).direct_endpoints().is_empty());
    }

    #[test]
    fn logs_directory_path_is_the_servers_and_blank_means_absent() {
        let with = Catalog::decode(json!({
            "providers": [],
            "settings": {},
            "observability": {"logsDirectoryPath": " /var/t3/userdata/logs "},
        }))
        .unwrap();
        assert_eq!(with.logs_directory_path(), Some("/var/t3/userdata/logs"));
        assert_eq!(catalog(vec![], json!({})).logs_directory_path(), None);
        let blank = Catalog::decode(json!({
            "providers": [],
            "settings": {},
            "observability": {"logsDirectoryPath": "  "},
        }))
        .unwrap();
        assert_eq!(blank.logs_directory_path(), None);
    }

    #[test]
    fn issue_browsing_follows_the_environment_capability() {
        let supported = Catalog::decode(json!({
            "providers": [], "settings": {},
            "environment": {"capabilities": {"issues": true}},
        }))
        .unwrap();
        assert!(supported.issues_supported());
        assert!(!catalog(vec![], json!({})).issues_supported());
    }

    #[test]
    fn labs_reads_capability_and_policy_independently_of_switch_values() {
        use crate::settings_labs::ServerKey;

        let config = Catalog::decode(json!({
            "settings": {
                "workflowsEnabled": true,
                "fastWorktreeCheckout": false,
                "threadGroupsEnabled": true
            },
            "environment": {"capabilities": {"fastWorktreeCheckout": true, "threadGroups": true}},
            "managedPolicy": {"organization": "Example", "lockedSettings": ["workflowsEnabled"]}
        }))
        .unwrap();
        let flags = config.labs_flags();
        assert!(flags.fast_worktree_checkout_supported);
        assert!(!flags.get(ServerKey::FastWorktreeCheckout));
        assert!(flags.get(ServerKey::Workflows));
        assert!(flags.get(ServerKey::ThreadGroups));
        assert!(flags.thread_groups_supported);
        assert!(flags.locked.contains(&ServerKey::Workflows));
        assert!(!flags.locked.contains(&ServerKey::FastWorktreeCheckout));

        let legacy = catalog(vec![], json!({})).labs_flags();
        assert!(!legacy.fast_worktree_checkout_supported);
        assert!(!legacy.get(ServerKey::Workflows));
        assert!(!legacy.get(ServerKey::ThreadGroups));
        assert!(!legacy.thread_groups_supported);
    }

    #[test]
    fn labs_reads_the_mcp_gateway_switch_and_its_managed_lock() {
        use crate::settings_labs::ServerKey;

        let config = Catalog::decode(json!({
            "settings": {"mcpGatewayEnabled": true},
            "managedPolicy": {
                "organization": "Example",
                "lockedSettings": ["mcpGatewayEnabled"]
            }
        }))
        .unwrap();
        let flags = config.labs_flags();
        assert!(flags.get(ServerKey::McpGateway));
        assert!(flags.locked.contains(&ServerKey::McpGateway));
        assert_eq!(flags.managed_organization.as_deref(), Some("Example"));

        let legacy = catalog(vec![], json!({})).labs_flags();
        assert!(!legacy.get(ServerKey::McpGateway));
        assert!(!legacy.locked.contains(&ServerKey::McpGateway));
    }

    #[test]
    fn labs_reads_skipped_runs_prompt_suggestions_and_agent_feedback() {
        use crate::settings_labs::{AgentFeedbackMode, ServerKey};

        let config = Catalog::decode(json!({
            "settings": {
                "workflowsEnabled": true,
                "workflowSkippedRunsKept": 42,
                "promptSuggestionsEnabled": true,
                "agentFeedback": {"mode": "auto"}
            },
            "environment": {"capabilities": {"agentFeedback": true}},
            "managedPolicy": {
                "organization": "Example",
                "lockedSettings": [
                    "workflowSkippedRunsKept",
                    "promptSuggestionsEnabled",
                    "agentFeedback.mode"
                ]
            }
        }))
        .unwrap();
        let flags = config.labs_flags();
        assert_eq!(flags.workflow_skipped_runs_kept, 42);
        assert!(flags.prompt_suggestions);
        assert_eq!(flags.agent_feedback_mode, AgentFeedbackMode::Auto);
        assert!(flags.agent_feedback_supported);
        assert!(flags.locked.contains(&ServerKey::WorkflowSkippedRuns));
        assert!(flags.locked.contains(&ServerKey::PromptSuggestions));
        assert!(flags.locked.contains(&ServerKey::AgentFeedback));

        let legacy = catalog(vec![], json!({})).labs_flags();
        assert_eq!(legacy.workflow_skipped_runs_kept, 500);
        assert!(!legacy.prompt_suggestions);
        assert_eq!(legacy.agent_feedback_mode, AgentFeedbackMode::Off);
        assert!(!legacy.agent_feedback_supported);
        assert!(!legacy.locked.contains(&ServerKey::WorkflowSkippedRuns));
        assert!(!legacy.locked.contains(&ServerKey::PromptSuggestions));
        assert!(!legacy.locked.contains(&ServerKey::AgentFeedback));
    }

    #[test]
    fn maintenance_reads_the_server_flags_and_project_overrides() {
        let config = Catalog::decode(json!({
            "settings": {
                "enableProviderUpdateChecks": false,
                "continueThreadsAfterServerUpdate": false,
                "keepAwakeWhileAgentsWork": true,
                "projectSettingsOverrides": {
                    "p": {"continueThreadsAfterServerUpdate": true}
                }
            },
            "environment": {"capabilities": {"threadRestartContinuation": true}}
        }))
        .unwrap();
        let maintenance = config.maintenance();
        let flags = config.maintenance_flags();
        assert!(!flags.enable_provider_update_checks);
        assert!(!flags.continue_threads_after_server_update);
        assert!(flags.keep_awake_while_agents_work);
        assert!(maintenance.thread_restart_continuation);
        assert_eq!(
            maintenance.effective(
                crate::settings_maintenance::ServerKey::ContinueThreadsAfterServerUpdate,
                &["p".to_owned()]
            ),
            (true, true)
        );
    }

    #[test]
    fn the_managed_policy_is_read_from_the_top_level_of_the_server_config() {
        let catalog = Catalog::decode(json!({
            "settings": {},
            "managedPolicy": {
                "organization": "Example Organization",
                "supportUrl": "https://example.com/help"
            }
        }))
        .unwrap();
        let policy = catalog.managed_policy.unwrap();
        assert_eq!(policy.organization, "Example Organization");
        assert_eq!(
            policy.support_url.as_deref(),
            Some("https://example.com/help")
        );
    }

    #[test]
    fn the_secret_flags_are_read_from_the_top_level_of_the_server_config() {
        let with = Catalog::decode(json!({
            "providers": [], "settings": {"secretProviders": {"vault": {"kind": "openbao", "label": "Vault"}}},
            "secretProviderSettings": true, "secretReferences": true,
        }))
        .unwrap();
        assert!(with.secrets().manageable);
        assert!(!with.source_control().secret_sources().is_empty());
        assert!(!catalog(vec![], json!({})).secrets().manageable);
    }

    #[test]
    fn the_advertised_file_upload_limit_is_read_when_present() {
        let with = Catalog::decode(json!({
            "providers": [], "settings": {},
            "environment": {"capabilities": {"fileAttachments": {"maxUploadBytes": 1024}}},
        }))
        .unwrap();
        assert_eq!(with.file_upload_limit(), Some(1024));
        assert_eq!(catalog(vec![], json!({})).file_upload_limit(), None);
    }

    #[test]
    fn defaults_prefer_the_project_override() {
        let catalog = catalog(
            vec![],
            json!({
                "defaultRuntimeMode": "auto",
                "defaultThreadEnvMode": "worktree",
                "projectSettingsOverrides": {"p": {"defaultThreadEnvMode": "local"}},
            }),
        );
        let overridden = catalog.defaults(Some("p"));
        assert_eq!(overridden.env_mode, EnvMode::Local);
        assert_eq!(overridden.runtime_mode, RuntimeMode::Auto);
        assert_eq!(catalog.defaults(Some("q")).env_mode, EnvMode::Worktree);
        assert_eq!(catalog.defaults(None).env_mode, EnvMode::Worktree);
    }

    #[test]
    fn initials_follow_the_web() {
        assert_eq!(initials("Codex"), "CO");
        assert_eq!(initials("Codex (hub)"), "CH");
        assert_eq!(initials("Theo's Codex"), "TC");
        assert_eq!(initials("Codex 'hub'"), "CH");
        assert_eq!(initials("work-claude personal"), "WC");
        assert_eq!(initials("  "), "");
    }

    #[test]
    fn accent_foreground_contrasts() {
        assert_eq!(accent_foreground(0xffffff), 0x000000);
        assert_eq!(accent_foreground(0x000000), 0xffffff);
        assert_eq!(accent_foreground(0x1d4ed8), 0xffffff);
        assert_eq!(accent_foreground(0xfacc15), 0x000000);
    }

    #[test]
    fn short_names_drop_the_native_family() {
        let claude = native_families("claudeAgent");
        assert_eq!(
            model_short_name("Claude Sonnet 4.5", claude).as_deref(),
            Some("Sonnet 4.5")
        );
        assert_eq!(model_short_name("Claude 4.5", claude), None);
        assert_eq!(model_short_name("GPT-5.5", native_families("codex")), None);
        assert_eq!(
            model_short_name("GPT-5.5-Codex", native_families("codex")).as_deref(),
            Some("5.5 Codex")
        );
        assert_eq!(model_short_name("GPT-5 Pro", &[]), None);
        assert_eq!(
            model_short_name("Anthropic: Claude Opus 5", &[]).as_deref(),
            Some("Opus 5")
        );
    }

    #[test]
    fn qualifiers_are_stripped_from_names() {
        assert_eq!(
            display_model_name("OpenAI / GPT-5", Some("OpenAI")),
            "GPT-5"
        );
        assert_eq!(display_model_name("OpenAI GPT-5", Some("openai")), "GPT-5");
        assert_eq!(display_model_name("OpenAIs", Some("OpenAI")), "OpenAIs");
        assert_eq!(display_model_name("OpenAI", Some("OpenAI")), "OpenAI");
    }

    #[test]
    fn display_names_prefer_the_snapshot_then_the_instance() {
        let named = |instance: &str, display: Option<&str>| Provider {
            instance_id: instance.into(),
            driver: "codex".into(),
            supports_text_generation: None,
            display_name: display.map(str::to_owned),
            accent_color: None,
            status: "ready".into(),
            enabled: true,
            installed: true,
            auth: Auth::default(),
            availability: None,
            message: None,
            models: Vec::new(),
            usage_limits: None,
            ..Default::default()
        };
        assert_eq!(display_name(&named("codex", Some("Codex"))), "Codex");
        assert_eq!(
            display_name(&named("codex_work", Some("Codex"))),
            "Codex Work"
        );
        assert_eq!(display_name(&named("codex_work", Some("Hub"))), "Hub");
        assert_eq!(humanize("claudeAgent"), "Claude Agent");
    }

    #[test]
    fn unavailable_notes_follow_describe_unavailable_instance() {
        let note = |status: &str, message: Option<&str>| {
            let provider = Provider {
                instance_id: "claudeAgent".into(),
                driver: "claudeAgent".into(),
                supports_text_generation: None,
                display_name: None,
                accent_color: None,
                status: status.into(),
                enabled: true,
                installed: true,
                auth: Auth::default(),
                availability: None,
                message: message.map(str::to_owned),
                models: Vec::new(),
                usage_limits: None,
                ..Default::default()
            };
            unavailable_note("Claude", &provider)
        };
        assert_eq!(
            note("disabled", Some("ignored")),
            "Claude: Disabled in settings."
        );
        assert_eq!(note("error", None), "Claude: Unavailable.");
        assert_eq!(
            note("warning", Some(" Rate limited ")),
            "Claude: Limited. Rate limited"
        );
        assert_eq!(note("pending", Some("  ")), "Claude: Not ready.");
    }

    #[test]
    fn unconfigured_instances_enable_only_codex_and_claude() {
        let catalog = catalog(
            vec![
                provider("codex", "codex", "ready", vec![]),
                provider("cursor", "cursor", "ready", vec![]),
            ],
            json!({}),
        );
        let enabled: Vec<bool> = catalog
            .entries(None)
            .iter()
            .map(|entry| entry.enabled)
            .collect();
        assert_eq!(enabled, [true, false]);
    }

    #[test]
    fn configured_instances_follow_driver_defaults_and_flags() {
        let config = |value: Value| serde_json::from_value::<InstanceConfig>(value).unwrap();
        assert!(config_enabled(&config(json!({"driver": "codex"})), "codex"));
        assert!(!config_enabled(
            &config(json!({"driver": "cursor"})),
            "cursor"
        ));
        assert!(config_enabled(&config(json!({"enabled": true})), "cursor"));
        assert!(!config_enabled(
            &config(json!({"enabled": true, "config": {"enabled": false}})),
            "codex"
        ));
        assert!(config_enabled(
            &config(json!({"config": {"enabled": true}})),
            "cursor"
        ));
    }

    #[test]
    fn project_override_beats_instance_config() {
        let catalog = catalog(
            vec![provider("codex", "codex", "ready", vec![])],
            json!({"projectSettingsOverrides": {"p1": {"providerInstances": {"codex": {"enabled": false}}}}}),
        );
        assert!(catalog.entries(Some("p2"))[0].enabled);
        assert!(!catalog.entries(Some("p1"))[0].enabled);
    }

    #[test]
    fn entries_group_by_driver_with_defaults_first() {
        let catalog = catalog(
            vec![
                provider("codex_b", "codex", "ready", vec![]),
                provider("claudeAgent", "claudeAgent", "ready", vec![]),
                provider("codex", "codex", "ready", vec![]),
            ],
            json!({}),
        );
        let ids: Vec<String> = catalog
            .entries(None)
            .iter()
            .map(|entry| entry.provider.instance_id.clone())
            .collect();
        assert_eq!(ids, ["codex", "codex_b", "claudeAgent"]);
    }

    #[test]
    fn selection_falls_back_to_a_ready_instance() {
        let catalog = catalog(
            vec![
                provider("codex", "codex", "error", vec![model("a", "A", true)]),
                provider(
                    "claudeAgent",
                    "claudeAgent",
                    "ready",
                    vec![model("b", "B", true)],
                ),
            ],
            json!({}),
        );
        assert_eq!(catalog.trigger(None).unwrap().mark.driver, "claudeAgent");
    }

    #[test]
    fn unavailable_instances_are_skipped() {
        let mut unavailable = provider("codex", "codex", "ready", vec![model("a", "A", true)]);
        unavailable["availability"] = json!("unavailable");
        let catalog = catalog(
            vec![
                unavailable,
                provider(
                    "claudeAgent",
                    "claudeAgent",
                    "warning",
                    vec![model("b", "B", true)],
                ),
            ],
            json!({}),
        );
        assert_eq!(catalog.trigger(None).unwrap().mark.driver, "claudeAgent");
    }

    #[test]
    fn stored_default_selection_wins_and_resolves_the_model() {
        let models = vec![
            model("gpt-a", "GPT A", true),
            model("gpt-b", "GPT B", false),
        ];
        let catalog = catalog(
            vec![
                provider(
                    "claudeAgent",
                    "claudeAgent",
                    "ready",
                    vec![model("c", "C", true)],
                ),
                provider("codex", "codex", "ready", models),
            ],
            json!({"defaultModelSelection": {"instanceId": "codex", "model": "gpt b"}}),
        );
        let trigger = catalog.trigger(None).unwrap();
        assert_eq!(trigger.mark.driver, "codex");
        assert_eq!(trigger.title, "GPT B");
    }

    #[test]
    fn project_default_applies_only_when_its_instance_is_enabled() {
        let providers = vec![
            provider("codex", "codex", "ready", vec![model("a", "A", true)]),
            provider(
                "claudeAgent",
                "claudeAgent",
                "ready",
                vec![model("b", "B", true)],
            ),
        ];
        let enabled = catalog(
            providers.clone(),
            json!({"projectSettingsOverrides": {"p": {"defaultModelSelection": {"instanceId": "claudeAgent", "model": "b"}}}}),
        );
        assert_eq!(
            enabled.trigger(Some("p")).unwrap().mark.driver,
            "claudeAgent"
        );
        assert_eq!(enabled.trigger(None).unwrap().mark.driver, "codex");
        let disabled = catalog(
            providers,
            json!({"projectSettingsOverrides": {"p": {
                "defaultModelSelection": {"instanceId": "claudeAgent", "model": "b"},
                "providerInstances": {"claudeAgent": {"enabled": false}}
            }}}),
        );
        assert_eq!(disabled.trigger(Some("p")).unwrap().mark.driver, "codex");
    }

    #[test]
    fn default_model_prefers_flagged_then_first_non_custom() {
        let mut custom = model("custom", "Custom", true);
        custom["isCustom"] = json!(true);
        let provider_of = |models: Vec<Value>| {
            catalog(vec![provider("codex", "codex", "ready", models)], json!({}))
                .providers
                .remove(0)
        };
        assert_eq!(
            default_model(&provider_of(vec![
                custom.clone(),
                model("a", "A", false),
                model("b", "B", true)
            ])),
            "b"
        );
        assert_eq!(
            default_model(&provider_of(vec![custom, model("a", "A", false)])),
            "a"
        );
        let cursor = catalog(
            vec![provider("cursor", "cursor", "ready", vec![])],
            json!({}),
        )
        .providers
        .remove(0);
        assert_eq!(default_model(&cursor), "auto");
    }

    #[test]
    fn badge_shows_for_accents_and_sibling_instances() {
        let mut accented = provider("codex", "codex", "ready", vec![]);
        accented["accentColor"] = json!("#1d4ed8");
        let alone = catalog(vec![accented], json!({}));
        let entries = alone.entries(None);
        assert!(show_badge(&entries, &entries[0]));
        let plain = catalog(vec![provider("codex", "codex", "ready", vec![])], json!({}));
        let entries = plain.entries(None);
        assert!(!show_badge(&entries, &entries[0]));
        let siblings = catalog(
            vec![
                provider("codex", "codex", "ready", vec![]),
                provider("codex_work", "codex", "ready", vec![]),
            ],
            json!({"providerInstances": {"codex_work": {"driver": "codex", "enabled": true}}}),
        );
        let entries = siblings.entries(None);
        assert!(show_badge(&entries, &entries[0]));
        assert_eq!(badge(entries[1].provider, "Codex Work").initials, "CW");
    }

    #[test]
    fn effort_reads_the_reasoning_select() {
        let mut with_effort = model("m", "M", true);
        with_effort["capabilities"] = json!({"optionDescriptors": [
            {"id": "serviceTier", "label": "Speed", "type": "select", "options": [{"id": "fast", "label": "Fast"}], "currentValue": "fast"},
            {"id": "reasoningEffort", "label": "Reasoning", "type": "select",
             "options": [{"id": "low", "label": "Low"}, {"id": "high", "label": "High", "isDefault": true}]},
            {"id": "fastMode", "label": "Fast", "type": "boolean", "currentValue": true}
        ]});
        let catalog = catalog(
            vec![provider("codex", "codex", "ready", vec![with_effort])],
            json!({}),
        );
        assert_eq!(
            catalog.trigger(None).unwrap().effort.as_deref(),
            Some("High")
        );
        let chosen =
            catalog_with_selection(&catalog, json!([{"id": "reasoningEffort", "value": "low"}]));
        assert_eq!(chosen.as_deref(), Some("Low"));
    }

    fn catalog_with_selection(catalog: &Catalog, options: Value) -> Option<String> {
        let selection: Selection = serde_json::from_value(
            json!({"instanceId": "codex", "model": "m", "options": options}),
        )
        .unwrap();
        effort_word(&catalog.providers[0].models[0], "codex", Some(&selection))
    }

    #[test]
    fn boolean_reasoning_reads_on_or_off() {
        let mut thinking = model("m", "M", true);
        thinking["capabilities"] = json!({"optionDescriptors": [
            {"id": "thinking", "label": "Thinking", "type": "boolean", "currentValue": true}
        ]});
        let catalog = catalog(
            vec![provider(
                "claudeAgent",
                "claudeAgent",
                "ready",
                vec![thinking],
            )],
            json!({}),
        );
        assert_eq!(
            catalog.trigger(None).unwrap().effort.as_deref(),
            Some("Thinking On")
        );
    }

    #[test]
    fn malformed_entries_are_dropped_not_fatal() {
        let catalog = catalog(
            vec![
                json!({"instanceId": 3}),
                provider(
                    "codex",
                    "codex",
                    "ready",
                    vec![json!("junk"), model("a", "A", true)],
                ),
            ],
            json!({}),
        );
        assert_eq!(catalog.providers.len(), 1);
        assert_eq!(catalog.providers[0].models.len(), 1);
    }

    #[test]
    fn no_selectable_provider_means_no_trigger() {
        assert_eq!(
            catalog(
                vec![provider("cursor", "cursor", "ready", vec![])],
                json!({})
            )
            .trigger(None),
            None
        );
    }

    fn two_instances() -> Catalog {
        catalog(
            vec![
                provider(
                    "codex",
                    "codex",
                    "ready",
                    vec![
                        model("gpt-5", "GPT-5", true),
                        model("gpt-5-mini", "GPT-5 Mini", false),
                    ],
                ),
                provider(
                    "claudeAgent",
                    "claudeAgent",
                    "ready",
                    vec![model("opus", "Claude Opus", true)],
                ),
            ],
            json!({"providerInstances": {"codex": {"enabled": true}, "claudeAgent": {"enabled": true}}}),
        )
    }

    #[test]
    fn a_pick_replaces_the_default_trigger() {
        let catalog = two_instances();
        let default = catalog.trigger(None).unwrap();
        assert_eq!(default.instance_id, "codex");
        assert_eq!(default.slug, "gpt-5");
        let pick = catalog.pick(None, "claudeAgent", "opus").unwrap();
        let picked = catalog.trigger_for(None, Some(&pick)).unwrap();
        assert_eq!(
            (picked.instance_id.as_str(), picked.slug.as_str()),
            ("claudeAgent", "opus")
        );
    }

    #[test]
    fn a_pick_that_no_longer_resolves_is_rejected_or_ignored() {
        let catalog = two_instances();
        assert_eq!(catalog.pick(None, "claudeAgent", "nope"), None);
        assert_eq!(catalog.pick(None, "ghost", "opus"), None);
        let stale = Pick {
            instance_id: "ghost".to_owned(),
            model: "x".to_owned(),
            options: Vec::new(),
        };
        assert_eq!(
            catalog.trigger_for(None, Some(&stale)),
            catalog.trigger(None)
        );
    }

    fn reasoning_model() -> Value {
        json!({
            "slug": "gpt-6", "name": "GPT-6", "isCustom": false, "isDefault": true,
            "capabilities": {"optionDescriptors": [
                {"id": "reasoningEffort", "label": "Reasoning", "type": "select", "options": [
                    {"id": "low", "label": "Low"},
                    {"id": "medium", "label": "Medium", "isDefault": true},
                    {"id": "high", "label": "High"},
                    {"id": "ultrathink", "label": "Ultrathink"},
                ], "promptInjectedValues": ["ultrathink"]},
                {"id": "fastMode", "label": "Fast Mode", "type": "boolean"},
                {"id": "contextWindow", "label": "Context", "type": "select", "options": [
                    {"id": "200k", "label": "200k", "isDefault": true},
                    {"id": "1m", "label": "1M"},
                ]},
            ]},
        })
    }

    fn reasoning_catalog(favorites: Value) -> Catalog {
        catalog(
            vec![provider("codex", "codex", "ready", vec![reasoning_model()])],
            json!({"favorites": favorites}),
        )
    }

    #[test]
    fn the_effort_column_lists_levels_and_marks_the_default_and_selection() {
        let trigger = reasoning_catalog(json!([])).trigger(None).unwrap();
        let effort = trigger.controls.effort.as_ref().unwrap();
        assert_eq!(trigger.controls.title(), "Reasoning");
        let levels: Vec<_> = effort
            .levels
            .iter()
            .map(|level| (level.label.as_str(), level.is_default, level.selected))
            .collect();
        assert_eq!(
            levels,
            [
                ("Low", false, false),
                ("Medium", true, true),
                ("High", false, false)
            ]
        );
        assert_eq!(trigger.effort.as_deref(), Some("Medium"));
        assert_eq!(trigger.controls.others.len(), 1);
        assert_eq!(trigger.controls.others[0].id, "contextWindow");
        let actions = trigger.controls.actions();
        assert_eq!(actions.len(), 3 + trigger.controls.others.len());
        assert_eq!(actions[0].1, effort.levels[0].value);
        let other = &trigger.controls.others[0];
        assert_eq!(
            actions[3],
            (other.id.clone(), other.next().unwrap().value.clone())
        );
    }

    #[test]
    fn fast_mode_is_a_footer_toggle_and_defaults_off_on_the_wire() {
        let catalog = reasoning_catalog(json!([]));
        let trigger = catalog.trigger(None).unwrap();
        let speed = trigger.controls.speed.as_ref().unwrap();
        let labels: Vec<_> = speed
            .levels
            .iter()
            .map(|level| level.label.as_str())
            .collect();
        assert_eq!(labels, ["Standard", "Fast"]);
        assert!(!trigger.fast);
        assert_eq!(trigger.options, [json!({"id": "fastMode", "value": false})]);

        let options = with_option(&trigger.options, "fastMode", json!(true));
        let pick = Pick {
            options: with_option(&options, "reasoningEffort", json!("high")),
            ..catalog.pick(None, "codex", "gpt-6").unwrap()
        };
        let picked = catalog.trigger_for(None, Some(&pick)).unwrap();
        assert!(picked.fast);
        assert_eq!(picked.effort.as_deref(), Some("High"));
        assert_eq!(
            picked.options,
            [
                json!({"id": "fastMode", "value": true}),
                json!({"id": "reasoningEffort", "value": "high"}),
            ]
        );
    }

    #[test]
    fn a_codex_service_tier_is_the_speed_control_and_a_bolt_marks_fast() {
        let tiers = json!({
            "slug": "gpt-6", "name": "GPT-6", "isCustom": false, "isDefault": true,
            "capabilities": {"optionDescriptors": [
                {"id": "serviceTier", "label": "Speed", "type": "select", "options": [
                    {"id": "default", "label": "Standard", "isDefault": true},
                    {"id": "fast", "label": "Fast", "description": "2x speed, increased usage"},
                ]},
            ]},
        });
        let catalog = catalog(
            vec![provider("codex", "codex", "ready", vec![tiers])],
            json!({}),
        );
        let trigger = catalog.trigger(None).unwrap();
        let speed = trigger.controls.speed.as_ref().unwrap();
        assert_eq!(
            speed.levels[1].description.as_deref(),
            Some("2x speed, increased usage")
        );
        assert!(trigger.controls.effort.is_none());
        assert_eq!(trigger.controls.title(), "Effort");
        let pick = Pick {
            options: with_option(&[], "serviceTier", json!("fast")),
            ..catalog.pick(None, "codex", "gpt-6").unwrap()
        };
        assert!(catalog.trigger_for(None, Some(&pick)).unwrap().fast);
    }

    #[test]
    fn options_a_model_does_not_have_are_not_sent() {
        let catalog = reasoning_catalog(json!([]));
        let pick = Pick {
            options: with_option(&[], "other", json!("x")),
            ..catalog.pick(None, "codex", "gpt-6").unwrap()
        };
        let sent = catalog.trigger_for(None, Some(&pick)).unwrap().options;
        assert!(sent.iter().all(|option| option["id"] != "other"));
    }

    #[test]
    fn a_model_without_options_has_empty_controls() {
        let trigger = two_instances().trigger(None).unwrap();
        assert_eq!(trigger.controls, Controls::default());
        assert!(trigger.options.is_empty());
        assert_eq!(trigger.controls.title(), "Effort");
    }

    #[test]
    fn favorites_come_from_the_server_settings_and_toggle_locally() {
        let mut starred = reasoning_catalog(json!([{"provider": "codex", "model": "gpt-6"}]));
        assert!(starred.has_favorites());
        assert!(starred.picker(None)[0].models[0].favorite);
        starred.set_favorite("codex", "gpt-6", false);
        assert!(!starred.is_favorite("codex", "gpt-6"));
        assert!(!starred.has_favorites());
        starred.set_favorite("codex", "gpt-6", true);
        starred.set_favorite("codex", "gpt-6", true);
        assert_eq!(starred.settings.favorites.as_ref().unwrap().len(), 1);
        assert!(!catalog(vec![], json!({})).has_favorites());
    }

    #[test]
    fn the_picker_uses_saved_custom_models_hidden_models_and_order() {
        let mut stale_custom = model("mine", "Stale", false);
        stale_custom["isCustom"] = json!(true);
        let catalog = catalog(
            vec![provider(
                "codex",
                "codex",
                "ready",
                vec![
                    model("a", "A", false),
                    model("b", "B", false),
                    model("c", "C", false),
                    stale_custom,
                ],
            )],
            json!({
                "providerInstances": {"codex": {"driver": "codex", "config": {
                    "customModels": [{"slug": "mine", "name": "Mine"}]
                }}},
                "providerModelPreferences": {"codex": {
                    "hiddenModels": ["b"],
                    "modelOrder": ["c", "a", "mine"]
                }}
            }),
        );
        let models = catalog.picker(None).remove(0).models;
        let slugs: Vec<&str> = models.iter().map(|model| model.slug.as_str()).collect();
        assert_eq!(slugs, ["c", "a", "mine"]);
        assert_eq!(models[2].label, "Mine");
        assert_eq!(models[2].name, "Mine");
    }

    #[test]
    fn the_picker_loads_when_model_preferences_have_never_been_saved() {
        let catalog = catalog(
            vec![provider(
                "codex",
                "codex",
                "ready",
                vec![model("a", "A", false)],
            )],
            json!({"providerModelPreferences": null}),
        );
        assert_eq!(catalog.picker(None)[0].models[0].slug, "a");
    }

    #[test]
    fn provider_rows_decode_support_and_version_state() {
        let catalog = catalog(
            vec![json!({
                "instanceId": "kiro",
                "driver": "kiro",
                "status": "ready",
                "enabled": true,
                "installed": true,
                "version": "1.2.3",
                "installedVersion": "1.2.2",
                "badgeLabel": "Early Access",
                "auth": {"status": "authenticated", "type": "apiKey", "label": "API key"},
                "checkedAt": "2026-01-01T00:00:00Z",
                "updateState": {"status": "succeeded", "message": "Restart to use it."},
                "versionAdvisory": {
                    "status": "behind_latest",
                    "latestVersion": "1.3.0",
                    "updateCommand": "npm install -g kiro",
                    "canUpdate": true
                },
                "compatibilityAdvisory": {
                    "status": "graceful",
                    "message": null,
                    "recommendedVersion": "1.2.0",
                    "recommendedRange": null
                },
                "models": []
            })],
            json!({"providerInstances": {"kiro": {"driver": "kiro", "enabled": true}}}),
        );
        let row = catalog.instance_rows().remove(0);
        assert_eq!(row.status_summary().0, "Authenticated \u{b7} API key");
        assert_eq!(row.version_label().as_deref(), Some("v1.2.3"));
        assert_eq!(row.badge().as_deref(), Some("Early Access"));
        let advisory = row.advisory().expect("advisory");
        assert_eq!(advisory.title, "Limited support");
        assert_eq!(advisory.detail, "Use v1.2.0 for full support.");
        assert!(!advisory.strong);
        assert_eq!(row.restart_notice().as_deref(), Some("Restart to use it."));
    }

    #[test]
    fn provider_advisories_cover_updates_and_reinstalls() {
        let update = catalog(
            vec![json!({
                "instanceId": "codex",
                "driver": "codex",
                "status": "ready",
                "enabled": true,
                "installed": true,
                "version": "1.0.0",
                "versionAdvisory": {
                    "status": "behind_latest",
                    "latestVersion": "2.0.0",
                    "updateCommand": "npm install -g codex",
                    "canUpdate": true
                },
                "models": []
            })],
            json!({}),
        )
        .instance_rows()
        .remove(0);
        let advisory = update.advisory().expect("update advisory");
        assert_eq!(advisory.title, "Update available");
        assert_eq!(advisory.detail, "Update available: install v2.0.0.");
        assert_eq!(
            advisory.update_command.as_deref(),
            Some("npm install -g codex")
        );

        let reinstall = catalog(
            vec![json!({
                "instanceId": "codex",
                "driver": "codex",
                "status": "error",
                "enabled": true,
                "installed": true,
                "message": "Missing optional dependency",
                "versionAdvisory": {
                    "status": "unknown",
                    "updateCommand": "npm install -g codex",
                    "canUpdate": true
                },
                "models": []
            })],
            json!({}),
        )
        .instance_rows()
        .remove(0);
        let advisory = reinstall.advisory().expect("reinstall advisory");
        assert_eq!(advisory.title, "Reinstall needed");
        assert!(advisory.strong);
    }

    fn update_row(instance: &str, driver: &str, advisory: Value) -> Value {
        json!({
            "instanceId": instance,
            "driver": driver,
            "status": "ready",
            "enabled": true,
            "installed": true,
            "version": "1.0.0",
            "versionAdvisory": advisory,
            "models": []
        })
    }

    #[test]
    fn update_actions_follow_the_web_gating() {
        let update = catalog(
            vec![update_row(
                "codex",
                "codex",
                json!({
                    "status": "behind_latest",
                    "latestVersion": "2.0.0",
                    "updateCommand": "npm install -g codex",
                    "canUpdate": true
                }),
            )],
            json!({}),
        )
        .instance_rows()
        .remove(0);
        assert_eq!(update.update_action(), Some(UpdateAction::Update));

        let mut reinstall = update_row(
            "codex",
            "codex",
            json!({"status": "unknown", "updateCommand": "npm i -g codex", "canUpdate": true}),
        );
        reinstall["status"] = json!("error");
        reinstall["version"] = Value::Null;
        reinstall["message"] = json!("Missing optional dependency");
        let reinstall = catalog(vec![reinstall], json!({}))
            .instance_rows()
            .remove(0);
        assert_eq!(reinstall.update_action(), Some(UpdateAction::Reinstall));

        let mut install = update_row(
            "codex",
            "codex",
            json!({
                "status": "behind_latest",
                "latestVersion": "2.0.0",
                "canUpdate": true,
                "canInstallVersion": true
            }),
        );
        install["compatibilityAdvisory"] = json!({
            "status": "broken",
            "message": "Use v1.5.0 for full support.",
            "recommendedVersion": "1.5.0"
        });
        let install = catalog(vec![install], json!({})).instance_rows().remove(0);
        assert_eq!(
            install.update_action(),
            Some(UpdateAction::Install {
                version: "1.5.0".to_owned(),
                label: "v1.5.0".to_owned()
            })
        );
        assert_eq!(install.update_action().unwrap().label(), "Install v1.5.0");

        let mut cannot_install = install.clone();
        cannot_install
            .version_advisory
            .as_mut()
            .unwrap()
            .can_install_version = Some(false);
        assert_eq!(cannot_install.update_action(), None);

        let mut cannot_update = update.clone();
        cannot_update.version_advisory.as_mut().unwrap().can_update = false;
        assert_eq!(cannot_update.update_action(), None);
    }

    #[test]
    fn update_all_candidates_dedupe_drivers_and_require_one_click() {
        let candidate = |instance: &str, driver: &str, command: &str| {
            update_row(
                instance,
                driver,
                json!({
                    "status": "behind_latest",
                    "latestVersion": "2.0.0",
                    "updateCommand": command,
                    "canUpdate": true
                }),
            )
        };
        let settings = json!({"providerInstances": {
            "codex": {"driver": "codex"},
            "codex_work": {"driver": "codex"},
            "claudeAgent": {"driver": "claudeAgent"}
        }});
        let rows = catalog(
            vec![
                candidate("codex", "codex", "npm i -g codex"),
                candidate("codex_work", "codex", "npm i -g codex"),
                candidate("claudeAgent", "claudeAgent", "npm i -g claude"),
            ],
            settings.clone(),
        )
        .instance_rows();
        let ids: Vec<_> = update_all_candidates(&rows)
            .into_iter()
            .map(|candidate| candidate.instance_id)
            .collect();
        assert_eq!(ids, ["codex", "claudeAgent"]);

        let mut different = candidate("codex_work", "codex", "npm i -g other");
        different["checkedAt"] = json!("2026-12-12T00:00:00Z");
        let rows = catalog(
            vec![candidate("codex", "codex", "npm i -g codex"), different],
            settings,
        )
        .instance_rows();
        assert!(update_all_candidates(&rows).is_empty());

        let mut active = candidate("codex", "codex", "npm i -g codex");
        active["updateState"] = json!({"status": "running", "message": "Updating"});
        let rows = catalog(vec![active], json!({})).instance_rows();
        assert!(update_all_candidates(&rows).is_empty());
    }

    #[test]
    fn auth_actions_decode_from_the_snapshot() {
        let mut row = provider("acpRegistry_antigravity", "acpRegistry", "warning", vec![]);
        row["auth"] = json!({
            "status": "unauthenticated",
            "action": {
                "elicitationId": "google-login-1",
                "url": "https://accounts.google.com/login",
                "message": "Continue with Google",
                "expiresAt": "2026-12-12T00:05:00Z"
            }
        });
        let row = catalog(vec![row], json!({})).instance_rows().remove(0);
        assert_eq!(
            row.auth.action,
            Some(UrlAuthAction {
                elicitation_id: "google-login-1".to_owned(),
                url: "https://accounts.google.com/login".to_owned(),
                message: "Continue with Google".to_owned(),
                created_at: None,
                expires_at: Some("2026-12-12T00:05:00Z".to_owned()),
            })
        );
    }

    #[test]
    fn updated_snapshots_rebuild_rows_without_a_config_envelope() {
        let settings = json!({"providerInstances": {
            "codex_work": {"driver": "codex", "enabled": true}
        }});
        let mut row = update_row(
            "codex_work",
            "codex",
            json!({"status": "current", "latestVersion": "2.0.0", "canUpdate": true}),
        );
        row["updateState"] = json!({"status": "succeeded", "message": "Provider updated."});
        let rows = instance_rows_from_snapshot(&json!([row]), &settings).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].enabled);
        assert_eq!(rows[0].id, "codex_work");
        assert_eq!(rows[0].update_state.as_ref().unwrap().status, "succeeded");
    }

    #[test]
    fn managed_policy_locks_and_allows_provider_controls() {
        let catalog = Catalog::decode(json!({
            "providers": [],
            "settings": {},
            "managedPolicy": {
                "organization": "Example",
                "lockedSettings": [],
                "limits": {"providers": {
                    "allowedDrivers": ["codex"],
                    "lockedInstanceFields": {
                        "claudeAgent": ["config.binaryPath", "environment.API_KEY", "environment"]
                    }
                }}
            }
        }))
        .unwrap();
        let policy = catalog.managed_policy.as_ref().expect("policy");
        assert!(policy.driver_allowed("codex"));
        assert!(!policy.driver_allowed("claudeAgent"));
        assert_eq!(
            policy.disallowed_reason("claudeAgent", "Claude").as_deref(),
            Some("Example's policy does not allow the Claude provider.")
        );
        let locks = policy.instance_locks("claudeAgent").expect("locks");
        assert!(locks.config_keys.contains("binaryPath"));
        assert!(locks.environment_names.contains("API_KEY"));
        assert!(locks.whole_environment);
        assert_eq!(locks.reason, "Managed by Example.");
        assert!(policy.instance_locks("codex").is_none());
    }

    #[test]
    fn cookie_import_policy_denial_matches_the_web_capability_copy() {
        let policy: ManagedPolicy = serde_json::from_value(json!({
            "organization": "Example Org",
            "limits": {"browserCookieImport": false}
        }))
        .unwrap();
        assert_eq!(
            policy.browser_cookie_import_denial().as_deref(),
            Some("Example Org's policy does not allow importing browser cookies.")
        );
        let policy: ManagedPolicy = serde_json::from_value(json!({
            "organization": "Example Org",
            "limits": {"browserCookieImport": true}
        }))
        .unwrap();
        assert_eq!(policy.browser_cookie_import_denial(), None);
    }

    #[test]
    fn status_summaries_follow_the_web_precedence() {
        let row = |status: &str, installed: bool, auth: Value| {
            let mut provider = provider("codex", "codex", status, vec![]);
            provider["enabled"] = json!(true);
            provider["installed"] = json!(installed);
            provider["auth"] = auth;
            catalog(vec![provider], json!({})).instance_rows().remove(0)
        };
        assert_eq!(
            row("ready", false, json!({"status": "unknown"})).status_summary(),
            (
                "Not found".to_owned(),
                Some("CLI not detected on PATH.".to_owned())
            )
        );
        assert_eq!(
            row("warning", true, json!({"status": "unknown"}))
                .status_summary()
                .0,
            "Needs attention"
        );
        assert_eq!(
            row("error", true, json!({"status": "unknown"}))
                .status_summary()
                .0,
            "Unavailable"
        );
        assert_eq!(
            row(
                "ready",
                true,
                json!({"status": "unauthenticated", "label": "ChatGPT"})
            )
            .status_summary()
            .0,
            "Not authenticated \u{b7} ChatGPT"
        );
        assert_eq!(
            row(
                "ready",
                true,
                json!({"status": "authenticated", "type": "customEndpoint"})
            )
            .status_summary()
            .0,
            "Authenticated \u{b7} Custom API endpoint"
        );
    }
}
