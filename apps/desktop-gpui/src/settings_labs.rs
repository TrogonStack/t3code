//! The Labs tab (`LabsSettingsPanel.tsx`): its
//! device settings, the settings scope bar's model (`settingsScope.ts`, `settingsScopeAxis.ts`),
//! the copy links and the search entries. The panel and the pickers only draw this.
//!
//! Where each Labs key lives (packages/contracts/src/settings.ts):
//! - Device settings, `client-settings.json` (`ClientSettingsSchema`): `boringSidebarEnabled`,
//!   `boringSidebarMultilineRows`, `legacySidebarEnabled` (hidden, cleared
//!   by the boring sidebar switch). A device setting ignores the scope bar.
//! - Server settings, environment-wide: `guestSharingEnabled`, `linkedEnvironmentsEnabled`,
//!   `simlockDeviceHostsEnabled`, `mcpGatewayEnabled`, `workflowsEnabled`,
//!   `fastWorktreeCheckout`, `workflowSkippedRunsKept`, `promptSuggestionsEnabled`,
//!   `threadGroupsEnabled`, `agentFeedback`. None is in
//!   `PROJECT_SCOPED_SERVER_SETTING_KEYS`, so a project scope cannot write them.

use crate::permissions::PermissionState;
use crate::projects::{MachineKind, ProjectIcon};
use crate::settings::{SearchItem, Section};
pub use crate::settings_maintenance::permission_block as settings_write_block;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

/// Call tokens of the Labs tab's server writes start here.
pub const TOKEN_BASE: u64 = 1 << 44;

pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// `DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT` and `MAX_WORKFLOW_SKIPPED_RUNS_KEPT` from the contracts.
pub const DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT: u32 = 500;
pub const MAX_WORKFLOW_SKIPPED_RUNS_KEPT: u32 = 10_000;

/// `AgentFeedbackMode` from the contracts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AgentFeedbackMode {
    #[default]
    Off,
    OnRequest,
    Auto,
}

impl AgentFeedbackMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::OnRequest, Self::Auto];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::OnRequest => "on-request",
            Self::Auto => "auto",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::OnRequest => "When I ask",
            Self::Auto => "Automatic",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Off => "Agents send no feedback to the T3 team.",
            Self::OnRequest => {
                "When you ask, agents show you a short report about T3 Code and send it to the T3 team if you approve."
            }
            Self::Auto => {
                "Agents also report T3 Code problems they hit on their own, such as a T3 tool that failed."
            }
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.wire() == value)
    }
}

/// A Labs server value. Most rows are switches; skipped runs and agent feedback are not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerValue {
    Bool(bool),
    Count(u32),
    Feedback(AgentFeedbackMode),
}

impl ServerValue {
    pub fn as_bool(self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_count(self) -> Option<u32> {
        match self {
            Self::Count(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_feedback(self) -> Option<AgentFeedbackMode> {
        match self {
            Self::Feedback(value) => Some(value),
            _ => None,
        }
    }
}

/// The Labs keys of `ClientSettingsSchema`, with the schema's defaults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LabsSettings {
    pub boring_sidebar: bool,
    pub boring_multiline: bool,
    pub legacy_sidebar: bool,
    pub thread_popout_windows: bool,
}

/// The document is bare or wrapped as `{"settings": {...}}` (`decodeClientSettingsJson`).
fn fields(value: &Value) -> Option<&Map<String, Value>> {
    let object = value.as_object()?;
    match object.get("settings") {
        Some(Value::Object(inner)) => Some(inner),
        _ => Some(object),
    }
}

impl LabsSettings {
    /// `boringSidebarEnabled || legacySidebarEnabled`: the Boring sidebar switch's state.
    pub fn boring_checked(self) -> bool {
        self.boring_sidebar || self.legacy_sidebar
    }

    /// The switch writes `{boringSidebarEnabled: checked, legacySidebarEnabled: false}`.
    pub fn set_boring(&mut self, checked: bool) {
        self.boring_sidebar = checked;
        self.legacy_sidebar = false;
    }

    pub fn parse(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let map = fields(&value)?;
        let flag = |key: &str| map.get(key).and_then(Value::as_bool).unwrap_or(false);
        Some(Self {
            boring_sidebar: flag("boringSidebarEnabled"),
            boring_multiline: flag("boringSidebarMultilineRows"),
            legacy_sidebar: flag("legacySidebarEnabled"),
            thread_popout_windows: flag("threadPopoutWindowsEnabled"),
        })
    }

    pub fn entries(self) -> [(&'static str, Value); 4] {
        [
            ("boringSidebarEnabled", json!(self.boring_sidebar)),
            ("boringSidebarMultilineRows", json!(self.boring_multiline)),
            ("legacySidebarEnabled", json!(self.legacy_sidebar)),
            (
                "threadPopoutWindowsEnabled",
                json!(self.thread_popout_windows),
            ),
        ]
    }

    /// Writes these keys into `existing`, keeping every key this tab does not own.
    pub fn to_json(self, existing: Option<&str>) -> String {
        let mut document = existing
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let target = match document.get_mut("settings") {
            Some(inner) if inner.is_object() => inner,
            _ => &mut document,
        };
        if let Some(map) = target.as_object_mut() {
            for (key, value) in self.entries() {
                map.insert(key.to_owned(), value);
            }
        }
        document.to_string()
    }

    fn path() -> Option<PathBuf> {
        crate::settings::DeviceSettings::path()
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    /// Re-reads the file first, so keys the other tabs saved in the meantime survive.
    pub fn save(self) {
        if let Some(path) = Self::path() {
            let existing = std::fs::read_to_string(&path).ok();
            let _ = std::fs::write(path, self.to_json(existing.as_deref()));
        }
    }
}

/// The environment-wide server settings in Labs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ServerKey {
    GuestSharing,
    LinkedEnvironments,
    SimlockHosts,
    McpGateway,
    Workflows,
    FastWorktreeCheckout,
    WorkflowSkippedRuns,
    PromptSuggestions,
    ThreadGroups,
    AgentFeedback,
}

impl ServerKey {
    pub const ALL: [Self; 10] = [
        Self::GuestSharing,
        Self::LinkedEnvironments,
        Self::SimlockHosts,
        Self::McpGateway,
        Self::Workflows,
        Self::FastWorktreeCheckout,
        Self::WorkflowSkippedRuns,
        Self::PromptSuggestions,
        Self::ThreadGroups,
        Self::AgentFeedback,
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::GuestSharing => "guestSharingEnabled",
            Self::LinkedEnvironments => "linkedEnvironmentsEnabled",
            Self::SimlockHosts => "simlockDeviceHostsEnabled",
            Self::McpGateway => "mcpGatewayEnabled",
            Self::Workflows => "workflowsEnabled",
            Self::FastWorktreeCheckout => "fastWorktreeCheckout",
            Self::WorkflowSkippedRuns => "workflowSkippedRunsKept",
            Self::PromptSuggestions => "promptSuggestionsEnabled",
            Self::ThreadGroups => "threadGroupsEnabled",
            Self::AgentFeedback => "agentFeedback",
        }
    }

    /// The `settings.update` payload: `{"patch": {key: value}}`.
    pub fn patch(self, value: impl serde::Serialize) -> Value {
        json!({ "patch": { self.wire(): value } })
    }

    /// Nothing is project-scoped here, so a project scope can never write it.
    pub fn project_scoped(self) -> bool {
        false
    }

    /// The keys whose reads and writes cover every connected environment in scope.
    pub fn is_multi_environment(self) -> bool {
        matches!(
            self,
            Self::McpGateway
                | Self::WorkflowSkippedRuns
                | Self::PromptSuggestions
                | Self::ThreadGroups
                | Self::AgentFeedback
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerFlags {
    pub guest_sharing: bool,
    pub linked_environments: bool,
    pub simlock_hosts: bool,
    pub mcp_gateway: bool,
    pub workflows: bool,
    pub fast_worktree_checkout: bool,
    pub fast_worktree_checkout_supported: bool,
    pub workflow_skipped_runs_kept: u32,
    pub prompt_suggestions: bool,
    pub thread_groups: bool,
    pub agent_feedback_mode: AgentFeedbackMode,
    /// `environment.capabilities.agentFeedback`: older servers drop the setting.
    pub agent_feedback_supported: bool,
    /// `environment.capabilities.threadGroups`: older servers drop the setting.
    pub thread_groups_supported: bool,
    pub locked: HashSet<ServerKey>,
    /// The organization behind `locked`, for the web's "Managed by <organization>." copy.
    pub managed_organization: Option<String>,
}

impl Default for ServerFlags {
    fn default() -> Self {
        Self {
            guest_sharing: false,
            linked_environments: false,
            simlock_hosts: false,
            mcp_gateway: false,
            workflows: false,
            fast_worktree_checkout: false,
            fast_worktree_checkout_supported: false,
            workflow_skipped_runs_kept: DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT,
            prompt_suggestions: false,
            thread_groups: false,
            agent_feedback_mode: AgentFeedbackMode::Off,
            agent_feedback_supported: false,
            thread_groups_supported: false,
            locked: HashSet::new(),
            managed_organization: None,
        }
    }
}

impl ServerFlags {
    pub fn get(&self, key: ServerKey) -> bool {
        match key {
            ServerKey::GuestSharing => self.guest_sharing,
            ServerKey::LinkedEnvironments => self.linked_environments,
            ServerKey::SimlockHosts => self.simlock_hosts,
            ServerKey::McpGateway => self.mcp_gateway,
            ServerKey::Workflows => self.workflows,
            ServerKey::FastWorktreeCheckout => self.fast_worktree_checkout,
            ServerKey::PromptSuggestions => self.prompt_suggestions,
            ServerKey::ThreadGroups => self.thread_groups,
            ServerKey::WorkflowSkippedRuns | ServerKey::AgentFeedback => false,
        }
    }

    pub fn set(&mut self, key: ServerKey, enabled: bool) {
        match key {
            ServerKey::GuestSharing => self.guest_sharing = enabled,
            ServerKey::LinkedEnvironments => self.linked_environments = enabled,
            ServerKey::SimlockHosts => self.simlock_hosts = enabled,
            ServerKey::McpGateway => self.mcp_gateway = enabled,
            ServerKey::Workflows => self.workflows = enabled,
            ServerKey::FastWorktreeCheckout => self.fast_worktree_checkout = enabled,
            ServerKey::PromptSuggestions => self.prompt_suggestions = enabled,
            ServerKey::ThreadGroups => self.thread_groups = enabled,
            ServerKey::WorkflowSkippedRuns | ServerKey::AgentFeedback => {}
        }
    }

    pub fn value(&self, key: ServerKey) -> ServerValue {
        match key {
            ServerKey::GuestSharing => ServerValue::Bool(self.guest_sharing),
            ServerKey::LinkedEnvironments => ServerValue::Bool(self.linked_environments),
            ServerKey::SimlockHosts => ServerValue::Bool(self.simlock_hosts),
            ServerKey::McpGateway => ServerValue::Bool(self.mcp_gateway),
            ServerKey::Workflows => ServerValue::Bool(self.workflows),
            ServerKey::FastWorktreeCheckout => ServerValue::Bool(self.fast_worktree_checkout),
            ServerKey::WorkflowSkippedRuns => ServerValue::Count(self.workflow_skipped_runs_kept),
            ServerKey::PromptSuggestions => ServerValue::Bool(self.prompt_suggestions),
            ServerKey::ThreadGroups => ServerValue::Bool(self.thread_groups),
            ServerKey::AgentFeedback => ServerValue::Feedback(self.agent_feedback_mode),
        }
    }

    /// Applies the settings the server returned after a write. A missing value keeps the
    /// optimistic request, matching the old boolean switches.
    pub fn apply_settings(&mut self, key: ServerKey, settings: &Value, requested: ServerValue) {
        match key {
            ServerKey::WorkflowSkippedRuns => {
                let returned = settings
                    .get(key.wire())
                    .and_then(Value::as_u64)
                    .and_then(|value| u32::try_from(value).ok());
                let fallback = requested
                    .as_count()
                    .unwrap_or(self.workflow_skipped_runs_kept);
                self.workflow_skipped_runs_kept = returned.unwrap_or(fallback);
            }
            ServerKey::AgentFeedback => {
                let returned = settings
                    .get(key.wire())
                    .and_then(|value| value.get("mode"))
                    .and_then(Value::as_str)
                    .and_then(AgentFeedbackMode::parse);
                self.agent_feedback_mode = returned
                    .or_else(|| requested.as_feedback())
                    .unwrap_or(self.agent_feedback_mode);
            }
            _ => {
                let requested = requested.as_bool().unwrap_or_else(|| self.get(key));
                let value = settings
                    .get(key.wire())
                    .and_then(Value::as_bool)
                    .unwrap_or(requested);
                self.set(key, value);
            }
        }
    }
}

/// Where an inline link in a row description goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// Another settings section: the modal switches to it.
    Section(Section),
    /// Opens in the browser.
    External(&'static str),
}

/// A run of a row description: plain text or a link (`underline underline-offset-2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Text(&'static str),
    Link(&'static str, Link),
}

/// `LabsSettingsPanel.tsx:155-162`. `/settings/access` is "Sharing & access".
pub const GUEST_LINKS: &[Piece] = &[
    Piece::Text(
        "Share a thread with a guest who watches it live in a browser and sends messages you approve. Needs T3 Connect: sign in and link this machine in ",
    ),
    Piece::Link("Sharing & access", Link::Section(Section::Access)),
    Piece::Text(". Turning it off stops every guest link."),
];

/// `LabsSettingsPanel.tsx:182-189`.
pub const LINKED_ENVIRONMENTS: &[Piece] = &[
    Piece::Text(
        "Let agents here work on your other machines, and theirs here. Turn it on for each machine, then link them in ",
    ),
    Piece::Link("Connections", Link::Section(Section::Connections)),
    Piece::Text(". While off, nothing new starts over a link; running tasks finish."),
];

/// `LabsSettingsPanel.tsx`'s Thread groups row.
pub const THREAD_GROUPS: &[Piece] = &[Piece::Text(
    "Keep this machine's related threads together in its sidebar, across projects. Its agents can read and change groups. Turn it on for each machine. While off, its threads keep their groups.",
)];

/// `LabsSettingsPanel.tsx:208-225`.
pub const SIMLOCK_HOSTS: &[Piece] = &[
    Piece::Text("Let the Device panel lease simulators and emulators from your own "),
    Piece::Link(
        "Simlock",
        Link::External("https://incubator.callstack.com/simlock/"),
    ),
    Piece::Text(" pool, added in "),
    Piece::Link("Devices", Link::Section(Section::Devices)),
    Piece::Text(". An alpha that may change or break. T3 Code never installs Simlock."),
];

/// `LabsSettingsPanel.tsx`'s MCP gateway row.
pub const MCP_GATEWAY: &[Piece] = &[Piece::Text(
    "Agents reach HTTP MCP servers through T3 Code, which signs them in and keeps the sign-in out of the agent's config. Servers signed in elsewhere sign in again here. Open threads switch over when their agent restarts.",
)];

const fn item(id: &'static str, title: &'static str, terms: &'static str) -> SearchItem {
    SearchItem {
        id,
        title,
        section: Section::Labs,
        terms,
        desktop_only: false,
    }
}

/// The Labs tab's `searchableSetting` entries (settingsSearch.ts:458-497, 863-873).
pub const LABS_ITEMS: &[SearchItem] = &[
    item(
        "workflows-beta",
        "Workflows",
        "run multi-step workflow automation",
    ),
    item(
        "workflow-skipped-runs",
        "Skipped runs kept",
        "workflow history retention delete old skipped runs webhook",
    ),
    item(
        "prompt-suggestions-beta",
        "Suggest next prompt",
        "beta tab autocomplete predict next message claude codex ghost text",
    ),
    item(
        "worktree-fast-checkout",
        "Fast worktree checkout",
        "clone cache mac",
    ),
    item(
        "boring-sidebar",
        "Boring sidebar (group by project)",
        "beta folders project tree legacy old classic sidebar",
    ),
    item(
        "boring-sidebar-multiline",
        "Two-line folder rows",
        "beta boring sidebar folder rows multiline branch pull request details",
    ),
    item(
        "thread-groups",
        "Thread groups",
        "beta group related threads sidebar machines",
    ),
    SearchItem {
        id: "thread-popout-windows",
        title: "Thread pop-out windows",
        section: Section::Labs,
        terms: "beta popout pop out detach floating standalone thread window",
        desktop_only: true,
    },
    item(
        "guest-links",
        "Guest links",
        "beta share guest invite link teammate watch t3 connect tunnel",
    ),
    item(
        "linked-environments-beta",
        "Linked environments",
        "beta link another machine vps peer agents work there delegate",
    ),
    item(
        "mcp-gateway-beta",
        "MCP gateway",
        "beta mcp server gateway sign in oauth token claude codex connector proxy",
    ),
    item(
        "simlock-hosts",
        "Simlock device hosts (alpha)",
        "beta alpha simlock callstack simulator emulator ios android pool lease gateway",
    ),
    item(
        "agent-feedback",
        "Agent feedback",
        "report bug problem t3 team send feedback agents tools automatic when i ask",
    ),
];

/// The id the scope pickers give their "All ..." entry (`ALL_PROJECTS_VALUE`).
pub const ALL: &str = "all";

/// `SettingsScopeSearch` without the checkout axis, which this app has no picker for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeSearch {
    pub project: Option<String>,
    pub machine: Option<String>,
}

impl ScopeSearch {
    /// `selectEnvironmentAxis`: keeps the project.
    pub fn select_environment(&self, value: &str) -> Self {
        Self {
            project: self.project.clone(),
            machine: (value != ALL).then(|| value.to_owned()),
        }
    }

    /// `selectProjectAxis`: keeps the environment.
    pub fn select_project(&self, value: &str) -> Self {
        Self {
            project: (value != ALL).then(|| value.to_owned()),
            machine: self.machine.clone(),
        }
    }

    /// The sentence's middle word (SettingsScopeSentence.tsx:84).
    pub fn joiner(&self) -> &'static str {
        if self.machine.is_some() {
            "on"
        } else {
            "across"
        }
    }
}

/// An environment as the scope bar sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    pub id: String,
    pub label: String,
    /// `host:port`, else the environment id (`settingsScopeEnvironmentAddress`).
    pub address: String,
    /// The URL the address comes from; empty when none is known.
    pub display_url: String,
    pub machine: MachineKind,
    pub connected: bool,
    /// Whether this app holds the connection that can write its server settings.
    pub writable: bool,
    /// The session's effective permissions on this environment's live connection.
    pub permission: PermissionState,
}

/// A project group as the scope bar sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub key: String,
    pub name: String,
    pub root: String,
    pub icon: ProjectIcon,
    pub archived: bool,
    /// The environments with a member of the group.
    pub environments: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeData {
    /// Whether the environment store has produced its first snapshot.
    pub ready: bool,
    pub environments: Vec<Environment>,
    pub projects: Vec<Project>,
}

/// `ResolvedSettingsScope`, reduced to what the tab reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    Environment(String),
    /// A project, on the listed environments.
    Project(Vec<String>),
    Unavailable(&'static str),
}

pub fn resolve(search: &ScopeSearch, data: &ScopeData) -> Scope {
    let environment = search
        .machine
        .as_ref()
        .map(|id| data.environments.iter().any(|e| &e.id == id));
    if environment == Some(false) {
        return Scope::Unavailable("This environment is no longer available.");
    }
    if let Some(key) = &search.project {
        let Some(project) = data.projects.iter().find(|p| &p.key == key) else {
            return Scope::Unavailable("This project is no longer available.");
        };
        let members: Vec<String> = project
            .environments
            .iter()
            .filter(|id| search.machine.as_ref().is_none_or(|machine| machine == *id))
            .cloned()
            .collect();
        if members.is_empty() {
            return Scope::Unavailable("This project has no checkout on this environment.");
        }
        return Scope::Project(members);
    }
    match &search.machine {
        Some(id) => Scope::Environment(id.clone()),
        None => Scope::All,
    }
}

/// Why a server row's control is inert, or the environments its write reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    Targets(Vec<String>),
    Inert(String),
}

/// `planScopedSettingsPatch` for one environment-wide server key: all and environment scopes
/// write every writable connected environment in scope; a project scope cannot write it
/// (settingsLayout.tsx:448); an unavailable scope shows its message.
pub fn reach(key: ServerKey, search: &ScopeSearch, data: &ScopeData) -> Reach {
    let writable = |ids: &[String]| -> Vec<String> {
        ids.iter()
            .filter(|id| {
                data.environments
                    .iter()
                    .any(|e| &e.id == *id && e.connected && e.writable)
            })
            .cloned()
            .collect()
    };
    match resolve(search, data) {
        Scope::Unavailable(message) => Reach::Inert(message.to_owned()),
        Scope::Project(_) if !key.project_scoped() => {
            Reach::Inert("Environment-wide setting. Select an environment to change it.".to_owned())
        }
        Scope::Project(ids) => targets_or_inert(writable(&ids)),
        Scope::Environment(id) => match data.environments.iter().find(|e| e.id == id) {
            Some(e) if !e.connected => Reach::Inert(
                "Reconnect the selected environment to change this setting.".to_owned(),
            ),
            Some(e) if !e.writable => Reach::Inert(format!(
                "Settings of {} cannot be changed from this app yet.",
                e.label
            )),
            _ => targets_or_inert(writable(&[id])),
        },
        Scope::All => {
            let ids: Vec<String> = data.environments.iter().map(|e| e.id.clone()).collect();
            targets_or_inert(writable(&ids))
        }
    }
}

fn targets_or_inert(targets: Vec<String>) -> Reach {
    if targets.is_empty() {
        Reach::Inert("Reconnect the selected environment to change this setting.".to_owned())
    } else {
        Reach::Targets(targets)
    }
}

/// One picker row (`ScopeOption`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub label: String,
    pub secondary: String,
    pub offline: bool,
    pub icon: ChoiceIcon,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChoiceIcon {
    None,
    Layers,
    Machine(MachineKind),
    Project(ProjectIcon),
}

/// `settingsScopeEnvironmentAddress`: the URL's host (`new URL(url).host`), else the URL as given,
/// else the environment id.
pub fn environment_address(display_url: &str, id: &str) -> String {
    if display_url.is_empty() {
        return id.to_owned();
    }
    let Some((scheme, rest)) = display_url.split_once("://") else {
        return display_url.to_owned();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let default_port = match scheme.to_lowercase().as_str() {
        "http" | "ws" => ":80",
        "https" | "wss" => ":443",
        _ => "",
    };
    let host = match host.strip_suffix(default_port) {
        Some(bare) if !default_port.is_empty() => bare,
        _ => &host,
    };
    if host.is_empty() {
        display_url.to_owned()
    } else {
        host.to_owned()
    }
}

/// `settingsScopeEnvironmentLabels`: the secondary text only for a label another environment
/// shares, the full URL when a duplicate also shares the address.
pub(crate) fn environment_secondary(environment: &Environment, all: &[Environment]) -> String {
    let duplicates: Vec<&Environment> = all
        .iter()
        .filter(|other| other.id != environment.id && other.label == environment.label)
        .collect();
    if duplicates.is_empty() {
        return String::new();
    }
    if duplicates
        .iter()
        .any(|other| other.display_url == environment.display_url)
    {
        return environment.id.clone();
    }
    if duplicates
        .iter()
        .any(|other| other.address == environment.address)
    {
        return if environment.display_url.is_empty() {
            environment.id.clone()
        } else {
            environment.display_url.clone()
        };
    }
    environment.address.clone()
}

/// `settingsScopeEnvironmentLabels`: the label, and the text that tells two environments with
/// the same label apart.
pub struct EnvironmentLabels {
    pub primary: String,
    pub secondary: String,
}

pub fn environment_labels(environment: &Environment, all: &[Environment]) -> EnvironmentLabels {
    EnvironmentLabels {
        primary: environment.label.clone(),
        secondary: environment_secondary(environment, all),
    }
}

/// `settingsScopeEnvironmentLabel`: `label · secondary` when the label is shared.
pub fn environment_label(environment: &Environment, all: &[Environment]) -> String {
    let labels = environment_labels(environment, all);
    if labels.secondary.is_empty() {
        labels.primary
    } else {
        format!("{} · {}", labels.primary, labels.secondary)
    }
}

/// The project picker's rows after the "All projects" entry (`ProjectScopeMenu`,
/// `projectScopeMenuGroups`).
pub fn project_choices(search: &ScopeSearch, data: &ScopeData) -> Vec<Choice> {
    let shown: Vec<&Project> = data
        .projects
        .iter()
        .filter(|project| {
            search
                .machine
                .as_ref()
                .is_none_or(|machine| project.environments.contains(machine))
        })
        .collect();
    let machines = |project: &Project| -> String {
        let mut names: Vec<String> = Vec::new();
        for id in &project.environments {
            let name = data.environments.iter().find(|e| &e.id == id).map_or_else(
                || id.clone(),
                |e| format!("{} \u{b7} {}", e.label, e.address),
            );
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join(", ")
    };
    shown
        .iter()
        .map(|project| {
            let same_name: Vec<&&Project> = shown
                .iter()
                .filter(|other| other.key != project.key && other.name == project.name)
                .collect();
            let location = if same_name.is_empty() {
                if data.environments.len() > 1 {
                    project.root.clone()
                } else {
                    String::new()
                }
            } else if same_name
                .iter()
                .any(|other| machines(other) == machines(project))
            {
                format!("{} \u{b7} {}", machines(project), project.root)
            } else {
                machines(project)
            };
            let secondary = if project.archived {
                ["Archived", location.as_str()]
                    .iter()
                    .filter(|part| !part.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" \u{b7} ")
            } else {
                location
            };
            Choice {
                value: project.key.clone(),
                label: project.name.clone(),
                secondary,
                offline: false,
                icon: ChoiceIcon::Project(project.icon.clone()),
            }
        })
        .collect()
}

/// The environment picker's rows after "All environments" (`EnvironmentScopeMenu`): narrowed to
/// the selected project's environments.
pub fn environment_choices(search: &ScopeSearch, data: &ScopeData) -> Vec<Choice> {
    let members = search
        .project
        .as_ref()
        .and_then(|key| data.projects.iter().find(|p| &p.key == key))
        .map(|project| &project.environments);
    data.environments
        .iter()
        .filter(|e| members.is_none_or(|ids| ids.contains(&e.id)))
        .map(|e| Choice {
            value: e.id.clone(),
            label: e.label.clone(),
            secondary: if data.environments.len() <= 1 {
                String::new()
            } else {
                let secondary = environment_secondary(e, &data.environments);
                if secondary.is_empty() {
                    e.address.clone()
                } else {
                    secondary
                }
            },
            offline: !e.connected,
            icon: ChoiceIcon::Machine(e.machine),
        })
        .collect()
}

/// The project picker's trigger label.
pub fn project_label(search: &ScopeSearch, data: &ScopeData) -> String {
    match &search.project {
        None => crate::localization::key_or_text("b80b9f86f2172c46", "All projects"),
        Some(key) => data.projects.iter().find(|p| &p.key == key).map_or_else(
            || crate::localization::key_or_text("3a062e698b951ddc", "Unavailable project"),
            |p| p.name.clone(),
        ),
    }
}

/// The environment picker's trigger label.
pub fn environment_trigger_label(search: &ScopeSearch, data: &ScopeData) -> String {
    match &search.machine {
        None => crate::localization::key_or_text("51bac5d7ec223674", "All environments"),
        Some(id) => data.environments.iter().find(|e| &e.id == id).map_or_else(
            || crate::localization::text("Unavailable environment"),
            |e| environment_label(e, &data.environments),
        ),
    }
}

/// A picker opens a search field past six options (`options.length > 6`).
pub fn searchable(options: usize) -> bool {
    options > 6
}

/// The combobox filter: `label secondary value`, lowercased, contains the trimmed query.
pub fn filter<'a>(choices: &'a [Choice], query: &str) -> Vec<&'a Choice> {
    let needle = query.trim().to_lowercase();
    choices
        .iter()
        .filter(|c| {
            format!("{} {} {}", c.label, c.secondary, c.value)
                .to_lowercase()
                .contains(&needle)
        })
        .collect()
}

#[cfg(test)]
/// The Labs search entries that match `query`, in rank order.
pub fn search_hits(query: &str) -> Vec<&'static str> {
    crate::settings::search(query, LABS_ITEMS)
        .into_iter()
        .map(|item| item.id)
        .collect()
}

/// The scope bar's data from what the status carries: the attached environment (the only one
/// this app can write) and the other saved ones, whose projects arrive without a connection.
pub fn scope_data(
    primary_environment_id: &str,
    primary_label: &str,
    primary_machine: MachineKind,
    primary_url: &str,
    primary: &[crate::projects::ProjectEntry],
    others: &[crate::projects::EnvironmentProjects],
    permissions: &HashMap<String, PermissionState>,
) -> ScopeData {
    const PRIMARY: &str = "primary";
    let permission = |id: &str, connected: bool| {
        if connected {
            permissions.get(id).cloned().unwrap_or_default()
        } else {
            PermissionState::Unknown
        }
    };
    let mut data = ScopeData {
        ready: true,
        ..ScopeData::default()
    };
    data.environments.push(Environment {
        id: PRIMARY.to_owned(),
        label: primary_label.to_owned(),
        address: environment_address(primary_url, PRIMARY),
        display_url: primary_url.to_owned(),
        machine: primary_machine,
        connected: true,
        writable: true,
        permission: permission(primary_environment_id, true),
    });
    let mut add = |env: &str, entries: &[crate::projects::ProjectEntry]| {
        for entry in entries.iter().filter(|e| !e.scratch) {
            let key = entry.scope_key().to_owned();
            match data.projects.iter_mut().find(|p| p.key == key) {
                Some(project) => {
                    if !project.environments.iter().any(|e| e == env) {
                        project.environments.push(env.to_owned());
                    }
                }
                None => data.projects.push(Project {
                    key,
                    name: entry.title.clone(),
                    root: entry.root.clone(),
                    icon: entry.icon.clone(),
                    archived: false,
                    environments: vec![env.to_owned()],
                }),
            }
        }
    };
    add(PRIMARY, primary);
    for other in others {
        add(&other.id, &other.projects);
    }
    sort_projects(&mut data);
    for other in others {
        data.environments.push(Environment {
            id: other.id.clone(),
            label: other.label.clone(),
            address: environment_address(&other.url, &other.id),
            display_url: other.url.clone(),
            machine: other.machine,
            connected: other.connected,
            writable: false,
            permission: permission(&other.id, other.connected),
        });
    }
    data
}

/// Lists the attached environment's archived groups too, as the picker marks them.
pub fn add_archived(data: &mut ScopeData, archived: &[crate::projects::ProjectEntry]) {
    for entry in archived.iter().filter(|e| !e.scratch) {
        if data.projects.iter().any(|p| p.key == entry.scope_key()) {
            continue;
        }
        data.projects.push(Project {
            key: entry.scope_key().to_owned(),
            name: entry.title.clone(),
            root: entry.root.clone(),
            icon: entry.icon.clone(),
            archived: true,
            environments: vec!["primary".to_owned()],
        });
    }
    sort_projects(data);
}

/// `useSettingsProjectGroups`: groups sort by display name (`localeCompare`, lower case first).
pub fn sort_projects(data: &mut ScopeData) {
    data.projects.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| b.name.cmp(&a.name))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::ScopeRequirement;

    fn env(id: &str, label: &str, connected: bool, writable: bool) -> Environment {
        Environment {
            id: id.to_owned(),
            label: label.to_owned(),
            address: format!("{id}.example:3773"),
            display_url: format!("https://{id}.example:3773"),
            machine: MachineKind::Laptop,
            connected,
            writable,
            permission: PermissionState::Unknown,
        }
    }

    fn project(key: &str, name: &str, environments: &[&str]) -> Project {
        Project {
            key: key.to_owned(),
            name: name.to_owned(),
            root: format!("/home/user/projects/{key}"),
            icon: ProjectIcon::for_title(name),
            archived: false,
            environments: environments.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn data() -> ScopeData {
        ScopeData {
            ready: true,
            environments: vec![
                env("a", "Example Mac", true, true),
                env("b", "Example VPS", true, false),
                env("c", "Example Box", false, false),
            ],
            projects: vec![
                project("one", "Example One", &["a", "b"]),
                project("two", "Example Two", &["b"]),
            ],
        }
    }

    #[test]
    fn projects_sort_by_name_ignoring_case() {
        let mut data = ScopeData {
            ready: true,
            environments: Vec::new(),
            projects: vec![
                project("c", "charlie", &["a"]),
                project("b", "Bravo", &["a"]),
                project("a", "alpha", &["a"]),
            ],
        };
        sort_projects(&mut data);
        let names: Vec<_> = data.projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["alpha", "Bravo", "charlie"]);
    }

    fn search(project: Option<&str>, machine: Option<&str>) -> ScopeSearch {
        ScopeSearch {
            project: project.map(str::to_owned),
            machine: machine.map(str::to_owned),
        }
    }

    #[test]
    fn defaults_match_the_contract() {
        let d = LabsSettings::default();
        assert!(!d.boring_sidebar && !d.boring_multiline && !d.legacy_sidebar);
        assert!(!d.thread_popout_windows);
    }

    #[test]
    fn parses_bare_and_wrapped_documents_and_keeps_foreign_keys() {
        let wrapped = LabsSettings::parse(
            r#"{"settings":{"boringSidebarEnabled":true,"threadPopoutWindowsEnabled":true,"toolCallVisibility":"zen","theme":"dark"}}"#,
        )
        .unwrap();
        assert!(wrapped.boring_sidebar);
        assert!(wrapped.thread_popout_windows);
        assert!(LabsSettings::parse("[]").is_none());
        let existing = r#"{"settings":{"theme":"dark","toolCallVisibility":"zen"}}"#;
        let written = LabsSettings::default().to_json(Some(existing));
        let value: Value = serde_json::from_str(&written).unwrap();
        assert_eq!(value["settings"]["theme"], "dark");
        assert_eq!(value["settings"]["toolCallVisibility"], "zen");
        assert_eq!(value["settings"]["threadPopoutWindowsEnabled"], false);
    }

    #[test]
    fn the_boring_switch_reads_either_flag_and_clears_the_legacy_one() {
        let mut s = LabsSettings {
            legacy_sidebar: true,
            ..LabsSettings::default()
        };
        assert!(s.boring_checked());
        s.set_boring(false);
        assert!(!s.boring_checked() && !s.legacy_sidebar);
        s.set_boring(true);
        assert!(s.boring_sidebar && !s.legacy_sidebar);
    }

    #[test]
    fn scope_resolves_like_the_web() {
        let d = data();
        assert_eq!(resolve(&search(None, None), &d), Scope::All);
        assert_eq!(
            resolve(&search(None, Some("b")), &d),
            Scope::Environment("b".into())
        );
        assert_eq!(
            resolve(&search(Some("one"), None), &d),
            Scope::Project(vec!["a".into(), "b".into()])
        );
        assert_eq!(
            resolve(&search(Some("one"), Some("b")), &d),
            Scope::Project(vec!["b".into()])
        );
        assert!(matches!(
            resolve(&search(Some("two"), Some("a")), &d),
            Scope::Unavailable("This project has no checkout on this environment.")
        ));
        assert!(matches!(
            resolve(&search(Some("gone"), None), &d),
            Scope::Unavailable("This project is no longer available.")
        ));
        assert!(matches!(
            resolve(&search(None, Some("gone")), &d),
            Scope::Unavailable("This environment is no longer available.")
        ));
    }

    #[test]
    fn axis_selection_keeps_the_other_axis() {
        let s = search(Some("one"), Some("a"));
        assert_eq!(s.select_project(ALL), search(None, Some("a")));
        assert_eq!(s.select_environment(ALL), search(Some("one"), None));
        assert_eq!(s.select_environment("b"), search(Some("one"), Some("b")));
        assert_eq!(s.joiner(), "on");
        assert_eq!(search(Some("one"), None).joiner(), "across");
    }

    #[test]
    fn server_rows_write_only_writable_connected_environments() {
        let d = data();
        let key = ServerKey::GuestSharing;
        assert_eq!(
            reach(key, &search(None, None), &d),
            Reach::Targets(vec!["a".into()])
        );
        assert_eq!(
            reach(key, &search(None, Some("a")), &d),
            Reach::Targets(vec!["a".into()])
        );
        assert!(
            matches!(reach(key, &search(None, Some("c")), &d), Reach::Inert(m) if m.starts_with("Reconnect"))
        );
        assert!(
            matches!(reach(key, &search(None, Some("b")), &d), Reach::Inert(m) if m.contains("Example VPS"))
        );
        assert_eq!(
            reach(key, &search(Some("one"), None), &d),
            Reach::Inert("Environment-wide setting. Select an environment to change it.".into())
        );
        assert_eq!(
            reach(key, &search(Some("gone"), None), &d),
            Reach::Inert("This project is no longer available.".into())
        );
    }

    #[test]
    fn server_patches_use_the_contract_keys() {
        assert_eq!(
            ServerKey::SimlockHosts.patch(true),
            json!({"patch": {"simlockDeviceHostsEnabled": true}})
        );
        assert_eq!(
            ServerKey::McpGateway.patch(true),
            json!({"patch": {"mcpGatewayEnabled": true}})
        );
        assert_eq!(
            ServerKey::WorkflowSkippedRuns.patch(42),
            json!({"patch": {"workflowSkippedRunsKept": 42}})
        );
        assert_eq!(
            ServerKey::PromptSuggestions.patch(true),
            json!({"patch": {"promptSuggestionsEnabled": true}})
        );
        assert_eq!(
            ServerKey::AgentFeedback.patch(json!({"mode": "auto"})),
            json!({"patch": {"agentFeedback": {"mode": "auto"}}})
        );
        assert!(ServerKey::ALL.iter().all(|k| !k.project_scoped()));
        let mut flags = ServerFlags::default();
        flags.set(ServerKey::LinkedEnvironments, true);
        assert!(flags.get(ServerKey::LinkedEnvironments) && !flags.get(ServerKey::GuestSharing));
        assert_eq!(
            flags.value(ServerKey::WorkflowSkippedRuns),
            ServerValue::Count(DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT)
        );
        assert_eq!(
            flags.value(ServerKey::AgentFeedback),
            ServerValue::Feedback(AgentFeedbackMode::Off)
        );
        flags.workflow_skipped_runs_kept = 25;
        flags.agent_feedback_mode = AgentFeedbackMode::Auto;
        assert_eq!(flags.workflow_skipped_runs_kept, 25);
        assert_eq!(flags.agent_feedback_mode, AgentFeedbackMode::Auto);
    }

    #[test]
    fn agent_feedback_modes_match_the_contract_copy() {
        assert_eq!(AgentFeedbackMode::ALL.len(), 3);
        for mode in AgentFeedbackMode::ALL {
            assert_eq!(AgentFeedbackMode::parse(mode.wire()), Some(mode));
        }
        assert_eq!(AgentFeedbackMode::parse("bogus"), None);
        assert_eq!(AgentFeedbackMode::OnRequest.label(), "When I ask");
        assert_eq!(
            AgentFeedbackMode::Auto.description(),
            "Agents also report T3 Code problems they hit on their own, such as a T3 tool that failed."
        );
        assert_eq!(ServerFlags::default().workflow_skipped_runs_kept, 500);
    }

    #[test]
    fn mcp_gateway_reaches_primary_and_linked_environments_but_not_projects() {
        let mut d = data();
        d.environments[1].writable = true;
        let key = ServerKey::McpGateway;
        assert_eq!(
            reach(key, &search(None, None), &d),
            Reach::Targets(vec!["a".into(), "b".into()])
        );
        assert_eq!(
            reach(key, &search(None, Some("b")), &d),
            Reach::Targets(vec!["b".into()])
        );
        assert_eq!(
            reach(key, &search(Some("one"), None), &d),
            Reach::Inert("Environment-wide setting. Select an environment to change it.".into())
        );
    }

    #[test]
    fn new_labs_rows_are_environment_wide() {
        for key in [
            ServerKey::WorkflowSkippedRuns,
            ServerKey::PromptSuggestions,
            ServerKey::AgentFeedback,
        ] {
            assert_eq!(
                reach(key, &search(Some("one"), None), &data()),
                Reach::Inert(
                    "Environment-wide setting. Select an environment to change it.".into()
                )
            );
        }
    }

    #[test]
    fn mcp_gateway_requires_settings_write_on_every_target() {
        let mut d = data();
        d.environments[0].permission =
            PermissionState::granted(crate::permissions::ScopeRequirement::SettingsWrite);
        d.environments[1].permission =
            PermissionState::granted(crate::permissions::ScopeRequirement::SettingsWrite);
        let targets = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(settings_write_block(&d, &targets), None);

        d.environments[1].permission = PermissionState::denied();
        assert!(
            settings_write_block(&d, &targets)
                .is_some_and(|message| message.contains("Example VPS"))
        );

        d.environments[1].permission = PermissionState::Unknown;
        assert_eq!(
            settings_write_block(&d, &targets),
            Some("Checking permissions…".to_owned())
        );
    }

    #[test]
    fn project_rows_hide_paths_for_one_environment_and_narrow_by_machine() {
        let mut d = data();
        let rows = project_choices(&search(None, None), &d);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].secondary, "/home/user/projects/one");
        assert_eq!(project_choices(&search(None, Some("a")), &d).len(), 1);
        d.environments.truncate(1);
        assert_eq!(project_choices(&search(None, None), &d)[0].secondary, "");
    }

    #[test]
    fn same_named_projects_are_told_apart_by_machine() {
        let mut d = data();
        d.projects = vec![project("x1", "Same", &["a"]), project("x2", "Same", &["b"])];
        let rows = project_choices(&search(None, None), &d);
        assert_eq!(rows[0].secondary, "Example Mac \u{b7} a.example:3773");
        d.projects[1].environments = vec!["a".into()];
        let rows = project_choices(&search(None, None), &d);
        assert!(rows[0].secondary.ends_with("/home/user/projects/x1"));
        d.projects[0].archived = true;
        assert!(
            project_choices(&search(None, None), &d)[0]
                .secondary
                .starts_with("Archived \u{b7} ")
        );
    }

    #[test]
    fn environment_rows_narrow_to_the_project_and_flag_offline() {
        let d = data();
        let rows = environment_choices(&search(Some("two"), None), &d);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, "b");
        let all = environment_choices(&search(None, None), &d);
        assert_eq!(all.len(), 3);
        assert!(all[2].offline && !all[0].offline);
        assert_eq!(all[0].secondary, "a.example:3773");
    }

    #[test]
    fn trigger_labels_cover_the_stale_cases() {
        let d = data();
        assert_eq!(project_label(&search(None, None), &d), "All projects");
        assert_eq!(project_label(&search(Some("one"), None), &d), "Example One");
        assert_eq!(
            project_label(&search(Some("gone"), None), &d),
            "Unavailable project"
        );
        assert_eq!(
            environment_trigger_label(&search(None, None), &d),
            "All environments"
        );
        assert_eq!(
            environment_trigger_label(&search(None, Some("gone")), &d),
            "Unavailable environment"
        );
        let mut dup = data();
        dup.environments[1].label = "Example Mac".into();
        assert_eq!(
            environment_trigger_label(&search(None, Some("a")), &dup),
            "Example Mac \u{b7} a.example:3773"
        );
    }

    #[test]
    fn picker_search_matches_label_secondary_and_value() {
        let d = data();
        let rows = project_choices(&search(None, None), &d);
        assert_eq!(filter(&rows, "  EXAMPLE two ").len(), 1);
        assert_eq!(filter(&rows, "projects/one").len(), 1);
        assert_eq!(filter(&rows, "two").len(), 1);
        assert!(filter(&rows, "nothing").is_empty());
        assert_eq!(filter(&rows, "").len(), 2);
        assert!(!searchable(6) && searchable(7));
    }

    #[test]
    fn avatars_follow_the_web_algorithm() {
        assert_eq!(crate::projects::initials("my-app"), "MA");
        assert_eq!(crate::projects::initials("Example One"), "EO");
        assert_eq!(crate::projects::initials("app2go"), "A2");
        assert_eq!(crate::projects::initials("!!!"), "PR");
        assert_eq!(
            crate::projects::color_index(""),
            crate::projects::color_index("project")
        );
        assert_eq!(
            crate::projects::color_index(" Example "),
            crate::projects::color_index("example")
        );
        assert_ne!(
            crate::projects::palette_hex(5, false),
            crate::projects::palette_hex(5, true)
        );
        assert_eq!(
            crate::projects::palette_hex(18, false),
            crate::projects::palette_hex(0, false)
        );
    }

    #[test]
    fn search_finds_every_labs_row_and_nothing_from_other_tabs() {
        assert!(search_hits("zen").is_empty());
        assert_eq!(search_hits("simlock").first(), Some(&"simlock-hosts"));
        assert_eq!(search_hits("guest").first(), Some(&"guest-links"));
        assert_eq!(search_hits("mcp").first(), Some(&"mcp-gateway-beta"));
        assert_eq!(search_hits("workflow").first(), Some(&"workflows-beta"));
        assert_eq!(
            search_hits("skipped runs").first(),
            Some(&"workflow-skipped-runs")
        );
        assert_eq!(
            search_hits("autocomplete").first(),
            Some(&"prompt-suggestions-beta")
        );
        assert_eq!(search_hits("thread groups").first(), Some(&"thread-groups"));
        assert_eq!(search_hits("feedback").first(), Some(&"agent-feedback"));
        assert!(LABS_ITEMS.iter().all(|i| i.section == Section::Labs));
    }

    #[test]
    fn links_point_where_the_web_does() {
        let links = |pieces: &[Piece]| -> Vec<Link> {
            pieces
                .iter()
                .filter_map(|p| match p {
                    Piece::Link(_, link) => Some(*link),
                    Piece::Text(_) => None,
                })
                .collect()
        };
        assert_eq!(links(GUEST_LINKS), [Link::Section(Section::Access)]);
        assert_eq!(
            links(LINKED_ENVIRONMENTS),
            [Link::Section(Section::Connections)]
        );
        assert_eq!(
            links(SIMLOCK_HOSTS),
            [
                Link::External("https://incubator.callstack.com/simlock/"),
                Link::Section(Section::Devices)
            ]
        );
        assert!(
            GUEST_LINKS
                .iter()
                .all(|p| !matches!(p, Piece::Text(t) if t.contains('\u{2014}')))
        );
    }
    fn entry(key: &str, scratch: bool, logical: Option<&str>) -> crate::projects::ProjectEntry {
        crate::projects::ProjectEntry {
            key: key.to_owned(),
            id: key.to_owned(),
            member_ids: vec![key.to_owned()],
            title: key.to_owned(),
            icon: crate::projects::ProjectIcon::for_title(""),
            pinned: false,
            scratch,
            root: format!("/home/user/projects/{key}"),
            logical_key: logical.map(str::to_owned),
            remote: Vec::new(),
            members: Vec::new(),
            archived: false,
            repository: None,
        }
    }

    #[test]
    fn scope_data_merges_projects_across_environments() {
        let other = crate::projects::EnvironmentProjects {
            id: "env-2".to_owned(),
            label: "Example Mac".to_owned(),
            url: "http://mac.example.test:13774/".to_owned(),
            connected: false,
            machine: MachineKind::Laptop,
            projects: vec![
                entry("b", false, Some("repo")),
                entry("only-b", false, None),
            ],
            thread_titles: Default::default(),
            notification_activities: Vec::new(),
            project_scripts: Default::default(),
            thread_scopes: Default::default(),
            relationships: Default::default(),
            thread_groups: false,
            thread_groups_supported: false,
            rows: Vec::new(),
            group_threads: Default::default(),
            side_threads: Default::default(),
        };
        let data = scope_data(
            "env-1",
            "Example Server",
            MachineKind::Server,
            "http://server.example.test:13773",
            &[
                entry("a", false, Some("repo")),
                entry("scratch", true, None),
            ],
            &[other],
            &HashMap::new(),
        );
        assert_eq!(data.environments.len(), 2);
        assert!(data.environments[0].writable && !data.environments[1].writable);
        assert_eq!(data.environments[0].address, "server.example.test:13773");
        assert_eq!(data.environments[1].address, "mac.example.test:13774");
        // The flag comes from the connection, not from whether projects arrived.
        assert!(data.environments[0].connected && !data.environments[1].connected);
        assert_eq!(environment_address("", "env-9"), "env-9");
        assert_eq!(environment_address("not a url", "env-9"), "not a url");
        assert_eq!(
            environment_address("https://Example.test:443/p", "e"),
            "example.test"
        );
        let names: Vec<_> = data.projects.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(names, ["repo", "only-b"]);
        assert_eq!(data.projects[0].environments, ["primary", "env-2"]);
    }

    #[test]
    fn scope_permissions_follow_the_connected_environment_identity() {
        let other = |id: &str, connected: bool| crate::projects::EnvironmentProjects {
            id: id.to_owned(),
            label: id.to_owned(),
            url: String::new(),
            connected,
            machine: MachineKind::Laptop,
            projects: Vec::new(),
            thread_titles: Default::default(),
            notification_activities: Vec::new(),
            project_scripts: Default::default(),
            thread_scopes: Default::default(),
            relationships: Default::default(),
            thread_groups: false,
            thread_groups_supported: false,
            rows: Vec::new(),
            group_threads: Default::default(),
            side_threads: Default::default(),
        };
        let permissions = HashMap::from([
            (
                "env-1".to_owned(),
                PermissionState::granted(ScopeRequirement::OrchestrationOperate),
            ),
            (
                "env-2".to_owned(),
                PermissionState::granted(crate::permissions::ScopeRequirement::SettingsWrite),
            ),
            (
                "offline".to_owned(),
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
            // The scope bar's synthetic id must never receive another
            // environment's grants.
            (
                "primary".to_owned(),
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
        ]);
        let data = scope_data(
            "env-1",
            "Primary",
            MachineKind::Server,
            "",
            &[],
            &[other("env-2", true), other("offline", false)],
            &permissions,
        );
        let primary = &data.environments[0];
        assert!(
            primary
                .permission
                .grants(ScopeRequirement::OrchestrationOperate)
        );
        assert!(!primary.permission.grants(ScopeRequirement::SettingsWrite));
        assert!(
            !primary
                .permission
                .grants(ScopeRequirement::OrchestrationRead)
        );

        let linked = &data.environments[1];
        assert!(linked.permission.grants(ScopeRequirement::SettingsWrite));
        assert!(
            !linked
                .permission
                .grants(ScopeRequirement::OrchestrationOperate)
        );

        let offline = &data.environments[2];
        assert_eq!(offline.permission, PermissionState::Unknown);
        assert!(
            !offline
                .permission
                .denied_scope(ScopeRequirement::OrchestrationRead)
        );
    }
}
