//! Settings > Sharing & access (`ConnectionsSettings.tsx` with `view="access"`): the environment
//! picker, the current session's permissions, and authorized-client management.

mod connect_row;
mod dialogs;
mod network_rows;
mod rename;

use super::access_devices_panel::{AccessDevicesPanel, ConfigFacts};
use super::components::{Toggle, group, note_row, row, section_with_action, switch};
use super::connections_panel::{MACHINES, machine_icon};
use super::devices_panel::widgets::{Variant, icon_button, menu_item, problem, xs_button};
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::scope_pickers::{Picker, PickerStyle, picker};
use super::tokens::Tokens;
use super::*;
use crate::cloud::{self, CloudState};
use crate::connection::{Action, ActionSender, Call};
use crate::desktop_settings::{DesktopSettings, ExposureState, ServerExposureMode};
use crate::environment_prefs;
use crate::environment_state;
use crate::localization::settings_text as tr;
use crate::projects::MachineKind;
use crate::relay::TunnelUsage;
use crate::server_maintenance::{self, UpdateRequest, UpdateState};
use crate::settings_access::{
    self, AccessMutation, AccessMutationResult, AccessSnapshot, ClientSession, PRIMARY_ENVIRONMENT,
    PairingCredential, PairingLink,
};
use crate::settings_labs::{self, Environment};
use crate::settings_links::PeerLinkAccess;
use crate::settings_mcp::{self, McpChoice, McpPrimaryAction};
use crate::ui::add_to_machine::Notice;
use gpui::{Anchor, ClipboardItem, FontWeight, Subscription};
use gpui_component::popover::Popover;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub(super) type RestartBackend =
    Arc<dyn Fn(DesktopSettings) -> Result<(), String> + Send + Sync + 'static>;

use self::network_rows::TailscaleSetupDialog;

#[derive(Clone)]
enum EnvironmentAction {
    Rename {
        action_id: String,
        label: String,
    },
    Icon {
        action_id: String,
        requested: MachineKind,
        previous: MachineKind,
    },
    PreviewTunnel(bool),
}

#[derive(Clone)]
struct PendingEnvironmentAction {
    environment: String,
    generation: u64,
    action: EnvironmentAction,
}

fn is_loopback_url(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

fn http_url(base: &str) -> Option<url::Url> {
    let url = url::Url::parse(base).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

/// `localEnvironmentMcpUrl`: agents sign in over HTTPS or loopback only.
fn local_mcp_url(base: &str) -> Option<String> {
    let mut url = http_url(base)?;
    if url.scheme() != "https" && !is_loopback_url(&url) {
        return None;
    }
    url.set_path("/mcp");
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string())
}

struct AccessRequest {
    token: u64,
    environment: String,
    generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LocalTailscaleKey {
    environment: String,
    generation: u64,
    network_accessible: bool,
    serve_enabled: bool,
}

#[derive(Default)]
enum CloudLink {
    #[default]
    Idle,
    Loading {
        request: AccessRequest,
        /// The last good state, which stays visible while a refresh is in flight.
        previous: Option<CloudLinkFacts>,
    },
    Loaded(Option<CloudLinkFacts>),
}

pub(super) use crate::settings_access::CloudLinkFacts;

impl CloudLinkFacts {
    fn mcp_url(&self) -> Option<String> {
        let host = self.tunnel_hostname.as_deref()?;
        if !self.tunnel_active()
            || !host.contains('.')
            || !host.split('.').all(|label| {
                !label.is_empty()
                    && label
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
            })
        {
            return None;
        }
        local_mcp_url(&format!("https://{host}"))
    }
}

struct PendingAccessMutation {
    token: u64,
    environment: String,
    generation: u64,
    mutation: AccessMutation,
}

#[derive(Clone)]
struct PendingCloudPreferences {
    token: u64,
    environment: String,
    generation: u64,
}

struct PendingCloudEnvironmentLink {
    token: u64,
    environment: String,
    generation: u64,
    publish: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MutationTarget {
    Create,
    McpApproval,
    Pairing(String),
    Client(String),
    Device(String),
    Others,
}

impl From<&AccessMutation> for MutationTarget {
    fn from(mutation: &AccessMutation) -> Self {
        match mutation {
            AccessMutation::CreatePairing { .. } => Self::Create,
            AccessMutation::CreateMcpApproval { .. } => Self::McpApproval,
            AccessMutation::RevokePairingLink { id } => Self::Pairing(id.clone()),
            AccessMutation::RevokeClient { session_id } => Self::Client(session_id.clone()),
            AccessMutation::RevokeOtherClients => Self::Others,
            AccessMutation::ApproveConnectDevice { pairing_link_id } => {
                Self::Pairing(pairing_link_id.clone())
            }
            AccessMutation::RevokeConnectDevice {
                proof_key_thumbprint,
            } => Self::Device(proof_key_thumbprint.clone()),
        }
    }
}

#[derive(Clone)]
struct CreatedPairing {
    credential: PairingCredential,
    scopes: Vec<String>,
}

#[derive(Clone)]
struct CreatePairingDialog {
    label: Entity<InputState>,
    scopes: Vec<String>,
    focus_label: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum McpStep {
    App,
    Access,
    Connect,
}

impl McpStep {
    fn index(self) -> usize {
        match self {
            Self::App => 0,
            Self::Access => 1,
            Self::Connect => 2,
        }
    }

    fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::App),
            1 => Some(Self::Access),
            2 => Some(Self::Connect),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct McpApproval {
    credential: String,
    expires_at: String,
}

#[derive(Clone)]
struct McpWizard {
    environment: String,
    step: McpStep,
    choice: Option<McpChoice>,
    access: Option<PeerLinkAccess>,
    route_id: Option<String>,
    another_way: bool,
    minting: bool,
    approval: Option<McpApproval>,
    error: Option<String>,
}

/// Clipboard and browser effects for the MCP handoff, injectable so tests never open a browser.
trait McpWizardEffects: 'static {
    fn copy(&mut self, value: &str, cx: &mut App);
    fn open(&mut self, url: &str, cx: &mut App);
}

struct GpuiMcpWizardEffects;

impl McpWizardEffects for GpuiMcpWizardEffects {
    fn copy(&mut self, value: &str, cx: &mut App) {
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(value.to_owned()),
        );
    }

    fn open(&mut self, url: &str, cx: &mut App) {
        cx.open_url(url);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RevealMode {
    Share,
    Code,
}

#[derive(Clone)]
struct RevealDialog {
    link_id: String,
    mode: RevealMode,
    endpoint_id: Option<String>,
    value: String,
    is_url: bool,
}

#[derive(Clone)]
enum AccessConfirm {
    RevokeOthers,
    RevokeClient { session_id: String, label: String },
    NetworkAccess(ServerExposureMode),
    TailscaleDisable,
}

pub(super) struct AccessPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    devices: Entity<AccessDevicesPanel>,
    desktop_managed: bool,
    desktop_settings_path: Option<PathBuf>,
    exposure: ExposureState,
    restart_backend: RestartBackend,
    local_tailscale_reader: settings_access::TailscaleStatusReader,
    local_tailscale_key: Option<LocalTailscaleKey>,
    local_tailscale_result: Option<Result<Option<String>, ()>>,
    local_tailscale_request: Option<u64>,
    tailscale_setup: Option<TailscaleSetupDialog>,
    search: Entity<InputState>,
    primary_environment_id: Option<String>,
    requested_environment: Option<String>,
    environment: Option<String>,
    generation: u64,
    request: Option<AccessRequest>,
    cloud_link: CloudLink,
    cloud: CloudState,
    tunnel_usage: Option<TunnelUsage>,
    tunnel_usage_requested: bool,
    tunnel_usage_task: Option<gpui::Task<()>>,
    cloud_preferences_pending: Option<PendingCloudPreferences>,
    cloud_environment_link_pending: Option<PendingCloudEnvironmentLink>,
    snapshot: Option<AccessSnapshot>,
    error: Option<String>,
    mutation_error: Option<String>,
    mutation_notice: Option<String>,
    pending_mutations: Vec<PendingAccessMutation>,
    created: HashMap<String, CreatedPairing>,
    create_dialog: Option<CreatePairingDialog>,
    mcp_wizard: Option<McpWizard>,
    mcp_effects: Box<dyn McpWizardEffects>,
    mcp_clock: u64,
    reveal: Option<RevealDialog>,
    confirm: Option<AccessConfirm>,
    last_permission: Option<crate::permissions::PermissionState>,
    permissions_open: bool,
    scopes_open: Option<String>,
    picker_open: bool,
    menu_open: bool,
    icon_menu: bool,
    rename: Option<rename::RenameDialog>,
    environment_pending: HashMap<u64, PendingEnvironmentAction>,
    icon_overrides: HashMap<String, MachineKind>,
    label_overrides: HashMap<String, String>,
    endpoints_expanded: bool,
    share_endpoints: HashMap<String, String>,
    active: bool,
    _subscriptions: Vec<Subscription>,
}

impl gpui::EventEmitter<Notice> for AccessPanel {}

impl AccessPanel {
    pub(super) fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search environments")));
        let devices = cx.new(|_| AccessDevicesPanel::new(actions.clone()));
        let managed_config = if cfg!(test) || crate::config::Attach::from_env().is_some() {
            None
        } else {
            crate::config::Config::from_env()
        };
        let desktop_managed = managed_config.is_some();
        let desktop_settings_path = managed_config
            .as_ref()
            .map(|config| crate::desktop_settings::path_for_home(&config.t3_home));
        let exposure = ExposureState::new(
            managed_config
                .map(|config| config.exposure)
                .unwrap_or_else(DesktopSettings::default),
        );
        #[cfg(test)]
        let local_tailscale_reader: settings_access::TailscaleStatusReader =
            Arc::new(|| Ok(settings_access::TailscaleStatus::default()));
        #[cfg(not(test))]
        let local_tailscale_reader: settings_access::TailscaleStatusReader =
            Arc::new(settings_access::read_status);
        if !cfg!(test) {
            let mut maintenance = server_maintenance::subscribe();
            cx.spawn(async move |this, cx| {
                while maintenance.changed().await.is_ok() {
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        let observed_scope = cx.observe(&scope, |this, _, cx| this.scope_changed(cx));
        let observed_devices = cx.observe(&devices, |this, _, cx| {
            this.sync_local_tailscale(cx);
            cx.notify();
        });
        let search_changes = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let mut cloud_changes = cloud::service().subscribe();
        let cloud = cloud_changes.borrow_and_update().clone();
        if !cfg!(test) {
            cx.spawn(async move |this, cx| {
                while cloud_changes.changed().await.is_ok() {
                    let state = cloud_changes.borrow_and_update().clone();
                    if this
                        .update(cx, |panel, cx| {
                            let was_signed_in = panel.cloud.signed_in;
                            panel.cloud = state;
                            if panel.cloud.signed_in != was_signed_in {
                                panel.refresh_tunnel_usage();
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        Self {
            actions,
            scope,
            devices,
            desktop_managed,
            desktop_settings_path,
            exposure,
            restart_backend: Arc::new(crate::server::restart_managed),
            local_tailscale_reader,
            local_tailscale_key: None,
            local_tailscale_result: None,
            local_tailscale_request: None,
            tailscale_setup: None,
            search,
            primary_environment_id: None,
            requested_environment: None,
            environment: None,
            generation: 0,
            request: None,
            cloud_link: CloudLink::Idle,
            cloud,
            tunnel_usage: None,
            tunnel_usage_requested: false,
            tunnel_usage_task: None,
            cloud_preferences_pending: None,
            cloud_environment_link_pending: None,
            snapshot: None,
            error: None,
            mutation_error: None,
            mutation_notice: None,
            pending_mutations: Vec::new(),
            created: HashMap::new(),
            create_dialog: None,
            mcp_wizard: None,
            mcp_effects: Box::new(GpuiMcpWizardEffects),
            mcp_clock: 0,
            reveal: None,
            confirm: None,
            last_permission: None,
            permissions_open: false,
            scopes_open: None,
            picker_open: false,
            menu_open: false,
            icon_menu: false,
            rename: None,
            environment_pending: HashMap::new(),
            icon_overrides: HashMap::new(),
            label_overrides: HashMap::new(),
            endpoints_expanded: false,
            share_endpoints: HashMap::new(),
            active: false,
            _subscriptions: vec![observed_scope, observed_devices, search_changes],
        }
    }

    pub(super) fn set_primary_environment_id(&mut self, id: String, cx: &mut Context<Self>) {
        if self.primary_environment_id.as_deref() != Some(id.as_str()) {
            if self.environment.as_deref() == Some(PRIMARY_ENVIRONMENT) {
                self.cloud_link = CloudLink::Idle;
            }
            self.primary_environment_id = Some(id);
            cx.notify();
        }
    }

    pub(super) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.sync_selection(cx);
            self.sync_access(cx);
        } else {
            self.stop_request();
            self.snapshot = None;
            self.error = None;
            self.scopes_open = None;
            self.clear_mutations();
            self.last_permission = None;
            self.menu_open = false;
            self.icon_menu = false;
            self.rename = None;
            self.endpoints_expanded = false;
            self.mcp_wizard = None;
            self.tailscale_setup = None;
            self.sync_devices(cx);
        }
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .devices
            .update(cx, |devices, cx| devices.close_overlay(cx))
        {
            return true;
        }
        if self.rename.is_some() {
            if !self.rename.as_ref().is_some_and(|rename| rename.busy) {
                self.rename = None;
                cx.notify();
            }
            return true;
        }
        if self.menu_open || self.icon_menu {
            self.menu_open = false;
            self.icon_menu = false;
            cx.notify();
            return true;
        }
        if self.mcp_wizard.take().is_some() {
            cx.notify();
            return true;
        }
        let picker_open = std::mem::take(&mut self.picker_open);
        let scopes_open = self.scopes_open.take().is_some();
        let dialog_open = self.create_dialog.take().is_some();
        let tailscale_setup_open = self.tailscale_setup.take().is_some();
        let reveal_open = self.reveal.take().is_some();
        let confirm_open = self.confirm.take().is_some();
        let was_open = picker_open
            || scopes_open
            || dialog_open
            || tailscale_setup_open
            || reveal_open
            || confirm_open;
        if was_open {
            cx.notify();
        }
        was_open
    }

    fn scope_changed(&mut self, cx: &mut Context<Self>) {
        if self.active {
            for environment in self.candidates(cx) {
                let id = self.action_id(&environment);
                if self.label_overrides.get(&id) == Some(&environment.label) {
                    self.label_overrides.remove(&id);
                }
                if self.icon_overrides.get(&id) == Some(&environment.machine) {
                    self.icon_overrides.remove(&id);
                }
            }
            self.sync_selection(cx);
            self.sync_access(cx);
        }
        cx.notify();
    }

    fn candidates(&self, cx: &App) -> Vec<Environment> {
        let data = self.scope.read(cx).data().clone();
        let prefs = crate::environment_prefs::load();
        settings_access::candidates(&data, self.requested_environment.as_deref(), |id| {
            prefs.enabled(id)
        })
    }

    fn selected_environment(&self, cx: &App) -> Option<Environment> {
        let id = self.environment.as_deref()?;
        self.candidates(cx)
            .into_iter()
            .find(|environment| environment.id == id)
    }

    fn current_local_tailscale_key(&self, cx: &App) -> Option<LocalTailscaleKey> {
        if !self.active || self.remote_clients_denial(cx).is_some() {
            return None;
        }
        let environment = self.selected_environment(cx)?;
        if !self.can_manage_local_backend(&environment) {
            return None;
        }
        let network_accessible = self
            .exposure
            .active
            .server_exposure_mode
            .is_network_accessible();
        let serve_enabled = self.exposure.active.tailscale_serve_enabled;
        (network_accessible || serve_enabled).then(|| LocalTailscaleKey {
            environment: environment.id,
            generation: self.generation,
            network_accessible,
            serve_enabled,
        })
    }

    /// The managed local backend's Tailscale daemon knows its MagicDNS name even when no SSH
    /// route makes `remoteOpenTargets` include it. Other environments stay on their own config.
    fn sync_local_tailscale(&mut self, cx: &mut Context<Self>) {
        let key = self.current_local_tailscale_key(cx);
        if self.local_tailscale_key != key {
            self.local_tailscale_key = key.clone();
            self.local_tailscale_result = None;
            self.local_tailscale_request = None;
        }
        if key.is_none()
            || self.local_tailscale_result.is_some()
            || self.local_tailscale_request.is_some()
        {
            return;
        }
        let token = settings_access::next_token();
        self.local_tailscale_request = Some(token);
        let reader = self.local_tailscale_reader.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { reader() })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.local_tailscale_request != Some(token) {
                    return;
                }
                let current = this.current_local_tailscale_key(cx);
                if this.local_tailscale_key != current {
                    return;
                }
                this.local_tailscale_request = None;
                this.local_tailscale_result = Some(match result {
                    Ok(status) => Ok(status.magic_dns_host().map(str::to_owned)),
                    Err(_) => Err(()),
                });
                if this.tailscale_setup.is_some() {
                    let facts = this.devices.read(cx).config_facts();
                    let endpoint_url = this
                        .tailscale_endpoint(&facts, cx)
                        .map(|endpoint| endpoint.http_base_url)
                        .filter(|url| !url.is_empty());
                    if let Some(dialog) = &mut this.tailscale_setup {
                        dialog.endpoint_url = endpoint_url;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn tailscale_host(&self, facts: &ConfigFacts, cx: &App) -> Option<String> {
        if let Some(host) = &facts.tailscale_host {
            return Some(host.clone());
        }
        let local_key = self.current_local_tailscale_key(cx);
        if self.local_tailscale_key.is_some()
            && self.local_tailscale_key == local_key
            && let Some(Ok(Some(host))) = &self.local_tailscale_result
        {
            return Some(host.clone());
        }
        None
    }

    fn tailscale_endpoint(
        &self,
        facts: &ConfigFacts,
        cx: &App,
    ) -> Option<settings_access::AdvertisedEndpoint> {
        settings_access::tailscale_https_endpoint(
            &facts.direct_endpoints,
            self.exposure.active.tailscale_serve_enabled,
            self.exposure
                .active
                .server_exposure_mode
                .is_network_accessible(),
            self.tailscale_host(facts, cx).as_deref(),
        )
    }

    fn sync_devices(&mut self, cx: &mut Context<Self>) {
        let environment = self.active.then(|| self.selected_environment(cx)).flatten();
        self.sync_cloud_link(environment.as_ref());
        let snapshot = self.snapshot.as_ref();
        let generation = self.generation;
        let loaded = snapshot.is_some();
        let config_without_access = environment.as_ref().is_some_and(|environment| {
            !settings_access::can_read(&environment.permission, environment.connected)
        });
        self.devices.update(cx, |devices, cx| {
            devices.sync(environment.as_ref(), generation, snapshot, cx);
            if loaded || config_without_access {
                devices.ensure_config_for_access();
            }
        });
        self.sync_local_tailscale(cx);
    }

    fn sync_cloud_link(&mut self, environment: Option<&Environment>) {
        let eligible = environment.is_some_and(|environment| {
            environment.connected
                && environment
                    .permission
                    .grants(crate::permissions::ScopeRequirement::RelayRead)
        });
        if !eligible {
            self.cloud_link = CloudLink::Idle;
            return;
        }
        if !matches!(self.cloud_link, CloudLink::Idle) {
            return;
        }
        self.load_cloud_link(environment, None);
    }

    fn load_cloud_link(
        &mut self,
        environment: Option<&Environment>,
        previous: Option<CloudLinkFacts>,
    ) {
        let Some(environment) = environment.filter(|environment| {
            environment.connected
                && environment
                    .permission
                    .grants(crate::permissions::ScopeRequirement::RelayRead)
        }) else {
            self.cloud_link = CloudLink::Idle;
            return;
        };
        let Some(sender) = self.sender_for(&environment.id) else {
            return;
        };
        let token = settings_access::next_token();
        if sender
            .try_send(Action::Call {
                token,
                call: Call::CloudLinkState,
                payload: json!({}),
            })
            .is_ok()
        {
            self.cloud_link = CloudLink::Loading {
                request: AccessRequest {
                    token,
                    environment: environment.id.clone(),
                    generation: self.generation,
                },
                previous,
            };
        }
    }

    fn cloud_link_facts(&self) -> Option<&CloudLinkFacts> {
        match &self.cloud_link {
            CloudLink::Loaded(facts) => facts.as_ref(),
            CloudLink::Loading { previous, .. } => previous.as_ref(),
            CloudLink::Idle => None,
        }
    }

    fn cloud_link_visible(&self) -> bool {
        !matches!(self.cloud_link, CloudLink::Idle)
    }

    fn cloud_link_pending(&self) -> bool {
        matches!(self.cloud_link, CloudLink::Loading { .. })
    }

    fn refresh_cloud_link(&mut self, cx: &mut Context<Self>) {
        let previous = self.cloud_link_facts().cloned();
        let environment = self.selected_environment(cx);
        self.cloud_link = CloudLink::Idle;
        self.load_cloud_link(environment.as_ref(), previous);
    }

    fn action_id(&self, environment: &Environment) -> String {
        if environment.id == PRIMARY_ENVIRONMENT {
            self.primary_environment_id
                .clone()
                .unwrap_or_else(|| environment.id.clone())
        } else {
            environment.id.clone()
        }
    }

    fn effective_machine(&self, environment: &Environment) -> MachineKind {
        self.icon_overrides
            .get(&self.action_id(environment))
            .copied()
            .unwrap_or(environment.machine)
    }

    fn effective_label(&self, environment: &Environment) -> String {
        self.label_overrides
            .get(&self.action_id(environment))
            .cloned()
            .unwrap_or_else(|| environment.label.clone())
    }

    fn icon_lock(environment: &Environment, facts: &ConfigFacts) -> Option<&'static str> {
        if !environment.connected {
            Some("Connect to this environment to change its icon.")
        } else if !facts.loaded {
            Some("Checking this environment's settings…")
        } else if !facts.environment_icon {
            Some("Update T3 Code on this environment to change its icon.")
        } else if facts
            .managed_policy
            .as_ref()
            .is_some_and(|policy| policy.locks("environmentIcon"))
        {
            Some("This icon is managed by your organization.")
        } else if !environment
            .permission
            .grants(crate::permissions::ScopeRequirement::SettingsWrite)
        {
            Some("Your session on this environment cannot change its settings.")
        } else {
            None
        }
    }

    fn rename_block(environment: &Environment, facts: &ConfigFacts) -> Option<&'static str> {
        if !environment.connected {
            Some("Connect to this environment to rename it.")
        } else if !facts.loaded {
            Some("Checking this environment's settings…")
        } else if !facts.environment_name {
            Some("Update T3 Code on this environment to rename it.")
        } else if facts
            .managed_policy
            .as_ref()
            .is_some_and(|policy| policy.locks("environmentName"))
        {
            Some("This name is managed by your organization.")
        } else if !environment
            .permission
            .grants(crate::permissions::ScopeRequirement::SettingsWrite)
        {
            Some("Your session on this environment cannot change its settings.")
        } else {
            None
        }
    }

    fn notice(
        &mut self,
        title: impl Into<String>,
        description: Option<String>,
        error: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(Notice {
            title: title.into(),
            description,
            error,
        });
    }

    /// `EnvironmentIconMenu`'s write, through the selected environment's own connection.
    fn set_environment_icon(&mut self, kind: MachineKind, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let facts = self.devices.read(cx).config_facts();
        if Self::icon_lock(&environment, &facts).is_some()
            || self.environment_pending.values().any(|pending| {
                pending.environment == environment.id
                    && matches!(pending.action, EnvironmentAction::Icon { .. })
            })
        {
            return;
        }
        let previous = self.effective_machine(&environment);
        self.menu_open = false;
        self.icon_menu = false;
        if previous == kind {
            cx.notify();
            return;
        }
        let action_id = self.action_id(&environment);
        let detected = facts.detected_machine.unwrap_or(MachineKind::Server);
        let value = if kind == detected {
            serde_json::Value::Null
        } else {
            json!(kind.wire())
        };
        let Some(sender) = self.sender_for(&environment.id) else {
            self.notice(
                "Could not change the icon",
                Some(tr("Connect to this environment to change its icon.").into()),
                true,
                cx,
            );
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        let sent = sender
            .try_send(Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: json!({ "patch": { "environmentIcon": value } }),
            })
            .is_ok();
        if !sent {
            self.notice(
                "Could not change the icon",
                Some(tr("This environment is not connected.").into()),
                true,
                cx,
            );
            cx.notify();
            return;
        }
        self.environment_pending.insert(
            token,
            PendingEnvironmentAction {
                environment: environment.id.clone(),
                generation: self.generation,
                action: EnvironmentAction::Icon {
                    action_id: action_id.clone(),
                    requested: kind,
                    previous,
                },
            },
        );
        self.icon_overrides.insert(action_id.clone(), kind);
        environment_state::update(&action_id, |state| state.machine = kind);
        cx.notify();
    }

    pub(super) fn set_device_approval(
        &mut self,
        environment: &str,
        required: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.active
            || !self.selected_environment(cx).is_some_and(|selected| {
                selected.id == environment
                    && selected.connected
                    && selected
                        .permission
                        .grants(crate::permissions::ScopeRequirement::OrchestrationRead)
            })
        {
            return;
        }
        self.devices.update(cx, |devices, cx| {
            devices.set_approval_requirement(environment, required, cx)
        });
    }

    fn sync_selection(&mut self, cx: &mut Context<Self>) {
        let candidates = self.candidates(cx);
        let resolved = settings_access::resolve_environment(
            &candidates,
            self.requested_environment.as_deref(),
        );
        if self.environment == resolved {
            return;
        }
        self.environment = resolved;
        self.generation = self.generation.wrapping_add(1);
        self.cloud_link = CloudLink::Idle;
        self.permissions_open = false;
        self.scopes_open = None;
        self.menu_open = false;
        self.icon_menu = false;
        self.rename = None;
        self.endpoints_expanded = false;
        self.snapshot = None;
        self.error = None;
        self.clear_mutations();
        self.last_permission = None;
        self.stop_request();
        self.sync_devices(cx);
        cx.notify();
    }

    fn clear_mutations(&mut self) {
        self.pending_mutations.clear();
        self.cloud_preferences_pending = None;
        self.cloud_environment_link_pending = None;
        self.created.clear();
        self.create_dialog = None;
        self.mcp_wizard = None;
        self.tailscale_setup = None;
        self.reveal = None;
        self.confirm = None;
        self.mutation_error = None;
        self.mutation_notice = None;
        self.share_endpoints.clear();
    }

    fn sender_for(&self, environment: &str) -> Option<ActionSender> {
        if environment == PRIMARY_ENVIRONMENT {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn sync_access(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            self.stop_request();
            self.clear_mutations();
            self.sync_devices(cx);
            return;
        };
        if !environment.connected {
            self.clear_mutations();
        }
        let permission = environment.permission.clone();
        if let Some(previous) = self.last_permission.replace(permission.clone()) {
            if previous != permission {
                self.created.clear();
                self.reveal = None;
                self.pending_mutations.clear();
                self.mutation_error = None;
                self.mutation_notice = None;
                if let Some(wizard) = self.mcp_wizard.as_mut() {
                    wizard.minting = false;
                    wizard.approval = None;
                    wizard.error = None;
                }
                self.mcp_clock = self.mcp_clock.wrapping_add(1);
                if !settings_access::can_write(&permission, environment.connected) {
                    self.create_dialog = None;
                    self.confirm = None;
                }
                cx.notify();
            }
        }
        if !settings_access::can_read(&environment.permission, environment.connected) {
            self.stop_request();
            self.scopes_open = None;
            if self.snapshot.is_some() || self.error.is_some() {
                self.snapshot = None;
                self.error = None;
            }
            self.sync_devices(cx);
            cx.notify();
            return;
        }
        if self.request.as_ref().is_some_and(|request| {
            request.environment == environment.id && request.generation == self.generation
        }) {
            self.sync_devices(cx);
            return;
        }
        self.stop_request();
        let Some(sender) = self.sender_for(&environment.id) else {
            self.snapshot = None;
            self.error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        let sent = sender
            .try_send(Action::Call {
                token,
                call: Call::SubscribeAuthAccess,
                payload: json!({}),
            })
            .is_ok();
        if sent {
            self.request = Some(AccessRequest {
                token,
                environment: environment.id,
                generation: self.generation,
            });
            self.snapshot = None;
            self.error = None;
        } else {
            self.snapshot = None;
            self.error = Some("The environment's connection is unavailable.".to_owned());
        }
        self.sync_devices(cx);
        cx.notify();
    }

    fn stop_request(&mut self) {
        let Some(request) = self.request.take() else {
            return;
        };
        if let Some(sender) = self.sender_for(&request.environment) {
            let _ = sender.try_send(Action::EndCall {
                token: request.token,
            });
        }
    }

    fn mutation_allowed(environment: &Environment, mutation: &AccessMutation) -> bool {
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return false;
        }
        match mutation {
            AccessMutation::CreatePairing { scopes, .. } => {
                !scopes.is_empty()
                    && scopes
                        .iter()
                        .all(|scope| environment.permission.grants_named(scope))
            }
            AccessMutation::CreateMcpApproval { access } => {
                crate::settings_links::may_pair_through(&environment.permission, *access)
            }
            _ => true,
        }
    }

    fn mutation_pending(&self, target: MutationTarget) -> bool {
        self.pending_mutations.iter().any(|pending| {
            pending.generation == self.generation
                && self.environment.as_deref() == Some(pending.environment.as_str())
                && MutationTarget::from(&pending.mutation) == target
        })
    }

    fn start_mutation(&mut self, mutation: AccessMutation, cx: &mut Context<Self>) -> bool {
        let Some(environment) = self.selected_environment(cx) else {
            return false;
        };
        if !Self::mutation_allowed(&environment, &mutation)
            || self.mutation_pending(MutationTarget::from(&mutation))
        {
            return false;
        }
        let Some(sender) = self.sender_for(&environment.id) else {
            self.mutation_error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return false;
        };
        let token = settings_access::next_token();
        if sender
            .try_send(Action::AccessMutation {
                token,
                mutation: mutation.clone(),
            })
            .is_err()
        {
            self.mutation_error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return false;
        }
        self.pending_mutations.push(PendingAccessMutation {
            token,
            environment: environment.id,
            generation: self.generation,
            mutation,
        });
        self.mutation_error = None;
        self.mutation_notice = None;
        cx.notify();
        true
    }

    /// The HTTP reply of a mutation. A changed environment, permission, or generation drops it.
    pub(super) fn on_access_mutation(
        &mut self,
        token: u64,
        result: Result<AccessMutationResult, String>,
        cx: &mut Context<Self>,
    ) {
        if self.devices.read(cx).owns_token(token) {
            self.sync_devices(cx);
            self.devices
                .update(cx, |devices, cx| devices.on_mutation(token, result, cx));
            return;
        }
        let Some(index) = self
            .pending_mutations
            .iter()
            .position(|pending| pending.token == token)
        else {
            return;
        };
        let pending = self.pending_mutations.remove(index);
        let allowed = self.active
            && pending.generation == self.generation
            && self.environment.as_deref() == Some(pending.environment.as_str())
            && self
                .selected_environment(cx)
                .is_some_and(|environment| Self::mutation_allowed(&environment, &pending.mutation));
        if !allowed {
            if let AccessMutation::CreateMcpApproval { .. } = pending.mutation
                && let Some(wizard) = self.mcp_wizard.as_mut()
                && wizard.environment == pending.environment
            {
                wizard.minting = false;
            }
            return;
        }
        match result {
            Ok(AccessMutationResult::PairingCreated(credential)) => {
                let AccessMutation::CreatePairing { scopes, .. } = &pending.mutation else {
                    return;
                };
                let id = credential.id.clone();
                self.created.insert(
                    id.clone(),
                    CreatedPairing {
                        credential,
                        scopes: scopes.clone(),
                    },
                );
                self.create_dialog = None;
                self.mutation_error = None;
                self.mutation_notice = Some("Pairing link created.".to_owned());
                self.open_reveal(id, true, cx);
            }
            Ok(AccessMutationResult::McpApprovalCreated(credential)) => {
                let AccessMutation::CreateMcpApproval { access } = &pending.mutation else {
                    return;
                };
                let mut show_code = false;
                if let Some(wizard) = self.mcp_wizard.as_mut()
                    && wizard.environment == pending.environment
                {
                    wizard.minting = false;
                    if wizard.access == Some(*access) {
                        wizard.approval = Some(McpApproval {
                            credential: credential.credential,
                            expires_at: credential.expires_at,
                        });
                        wizard.error = None;
                        show_code = true;
                    }
                }
                if show_code {
                    self.start_mcp_clock(cx);
                }
            }
            Ok(AccessMutationResult::DeviceApproved(_)) => {}
            Ok(AccessMutationResult::Revoked(revoked)) => {
                if let AccessMutation::RevokePairingLink { id } = &pending.mutation {
                    self.forget_pairing(id);
                    self.mutation_notice = Some(if revoked {
                        "Pairing link revoked.".to_owned()
                    } else {
                        "No active pairing link was found.".to_owned()
                    });
                } else {
                    self.mutation_notice = Some(if revoked {
                        "Client access revoked.".to_owned()
                    } else {
                        "No active client session was found.".to_owned()
                    });
                }
                self.mutation_error = None;
            }
            Ok(AccessMutationResult::OtherClientsRevoked(count)) => {
                self.mutation_error = None;
                self.mutation_notice = Some(match count {
                    0 => "No other clients were signed in.".to_owned(),
                    1 => "Revoked 1 other client.".to_owned(),
                    count => format!("Revoked {count} other clients."),
                });
            }
            Err(message) => {
                if let AccessMutation::CreateMcpApproval { access } = &pending.mutation {
                    if let Some(wizard) = self.mcp_wizard.as_mut()
                        && wizard.environment == pending.environment
                    {
                        wizard.minting = false;
                        if wizard.access == Some(*access) {
                            wizard.error = Some(message);
                        }
                    }
                } else {
                    self.mutation_error = Some(message);
                    self.mutation_notice = None;
                }
            }
        }
        cx.notify();
    }

    fn open_create_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation_pending(MutationTarget::Create) {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return;
        }
        let scopes = settings_access::preset_scopes(
            settings_access::STANDARD_CLIENT_SCOPES,
            &environment.permission,
        );
        self.create_dialog = Some(CreatePairingDialog {
            label: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Living room iPad")),
            scopes,
            focus_label: true,
        });
        self.mutation_error = None;
        self.mutation_notice = None;
        cx.notify();
    }

    fn open_mcp_wizard(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        self.create_dialog = None;
        self.reveal = None;
        self.confirm = None;
        self.menu_open = false;
        self.icon_menu = false;
        self.mcp_wizard = Some(McpWizard {
            environment: environment.id,
            step: McpStep::App,
            choice: None,
            access: None,
            route_id: None,
            another_way: false,
            minting: false,
            approval: None,
            error: None,
        });
        cx.notify();
    }

    fn mcp_access(
        &self,
        environment: &Environment,
        wizard: &McpWizard,
        cx: &App,
    ) -> Option<PeerLinkAccess> {
        let facts = self.devices.read(cx).config_facts();
        let label = self.effective_label(environment);
        wizard.access.or_else(|| {
            settings_mcp::default_access(
                &environment.permission,
                environment.connected,
                facts.managed_policy.as_ref(),
                &label,
            )
        })
    }

    fn set_mcp_choice(&mut self, choice: McpChoice, cx: &mut Context<Self>) {
        let Some(wizard) = self.mcp_wizard.as_mut() else {
            return;
        };
        wizard.choice = Some(choice);
        wizard.another_way = false;
        cx.notify();
    }

    fn set_mcp_access(&mut self, access: PeerLinkAccess, cx: &mut Context<Self>) {
        let Some(wizard) = self.mcp_wizard.as_mut() else {
            return;
        };
        if wizard.access != Some(access) {
            wizard.access = Some(access);
            wizard.approval = None;
            wizard.error = None;
            wizard.minting = false;
            cx.notify();
        }
    }

    fn set_mcp_step(&mut self, step: McpStep, cx: &mut Context<Self>) {
        let Some(wizard) = self.mcp_wizard.as_mut() else {
            return;
        };
        if wizard.step != step {
            wizard.step = step;
            cx.notify();
        }
    }

    fn set_mcp_route(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        let Some(wizard) = self.mcp_wizard.as_mut() else {
            return;
        };
        if wizard.route_id.as_deref() != Some(endpoint_id.as_str()) {
            wizard.route_id = Some(endpoint_id);
            cx.notify();
        }
    }

    fn set_mcp_another_way(&mut self, another_way: bool, cx: &mut Context<Self>) {
        let Some(wizard) = self.mcp_wizard.as_mut() else {
            return;
        };
        wizard.another_way = another_way;
        cx.notify();
    }

    fn mint_mcp_approval(&mut self, cx: &mut Context<Self>) {
        let Some(wizard) = self.mcp_wizard.clone() else {
            return;
        };
        if wizard.minting {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if environment.id != wizard.environment {
            return;
        }
        let facts = self.devices.read(cx).config_facts();
        let label = self.effective_label(&environment);
        let access = self.mcp_access(&environment, &wizard, cx);
        let Some(access) = access else {
            if let Some(wizard) = self.mcp_wizard.as_mut() {
                wizard.error = Some("This session cannot grant an MCP access level.".to_owned());
            }
            cx.notify();
            return;
        };
        if let Some(reason) = settings_mcp::access_denial(
            &environment.permission,
            environment.connected,
            facts.managed_policy.as_ref(),
            access,
            &label,
        ) {
            if let Some(wizard) = self.mcp_wizard.as_mut() {
                wizard.error = Some(reason);
            }
            cx.notify();
            return;
        }
        if !facts.loaded || !facts.mcp_approval_codes {
            if let Some(wizard) = self.mcp_wizard.as_mut() {
                wizard.error = Some(format!(
                    "Update T3 Code on {label} to approve another app's sign-in."
                ));
            }
            cx.notify();
            return;
        }
        let started = self.start_mutation(AccessMutation::CreateMcpApproval { access }, cx);
        if let Some(wizard) = self.mcp_wizard.as_mut() {
            if started {
                wizard.access = Some(access);
                wizard.minting = true;
                wizard.error = None;
            } else {
                wizard.error = Some("An approval code is already being requested.".to_owned());
            }
        }
        cx.notify();
    }

    /// Redraws the approval countdown once a second while it is on screen, then stops at expiry.
    fn start_mcp_clock(&mut self, cx: &mut Context<Self>) {
        let Some(wizard) = self.mcp_wizard.as_ref() else {
            return;
        };
        let environment = wizard.environment.clone();
        self.mcp_clock = self.mcp_clock.wrapping_add(1);
        let clock = self.mcp_clock;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let live = this
                    .update(cx, |this, cx| {
                        if this.mcp_clock != clock {
                            return false;
                        }
                        let Some(wizard) = &this.mcp_wizard else {
                            return false;
                        };
                        if wizard.environment != environment {
                            return false;
                        }
                        let Some(approval) = &wizard.approval else {
                            return false;
                        };
                        let expired = crate::usage::parse_timestamp(&approval.expires_at)
                            .is_none_or(|expires| expires <= crate::auth::now_ms() as i64);
                        cx.notify();
                        !expired
                    })
                    .unwrap_or(false);
                if !live {
                    break;
                }
            }
        })
        .detach();
    }

    fn copy_mcp_text(&mut self, value: String, title: &str, cx: &mut Context<Self>) {
        self.mcp_effects.copy(&value, cx);
        self.notice(title.to_owned(), None, false, cx);
        cx.notify();
    }

    fn open_mcp_url(&mut self, url: String, cx: &mut Context<Self>) {
        self.mcp_effects.open(&url, cx);
    }

    fn set_dialog_preset(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.mutation_pending(MutationTarget::Create) {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let Some(dialog) = self.create_dialog.as_mut() else {
            return;
        };
        let preset = if read_only {
            settings_access::READ_ONLY_SCOPES
        } else {
            settings_access::STANDARD_CLIENT_SCOPES
        };
        dialog.scopes = settings_access::preset_scopes(preset, &environment.permission);
        cx.notify();
    }

    fn toggle_dialog_scope(&mut self, scope: &str, checked: bool, cx: &mut Context<Self>) {
        if self.mutation_pending(MutationTarget::Create) {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !environment.permission.grants_named(scope) {
            return;
        }
        let Some(dialog) = self.create_dialog.as_mut() else {
            return;
        };
        dialog.scopes = settings_access::toggle_scope(&dialog.scopes, scope, checked);
        cx.notify();
    }

    fn create_pairing(&mut self, cx: &mut Context<Self>) {
        if self.mutation_pending(MutationTarget::Create) {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let Some(dialog) = self.create_dialog.as_ref() else {
            return;
        };
        let label = dialog.label.read(cx).value().trim().to_owned();
        let scopes = dialog
            .scopes
            .iter()
            .filter(|scope| environment.permission.grants_named(scope))
            .cloned()
            .collect::<Vec<_>>();
        if scopes.is_empty() {
            return;
        }
        self.start_mutation(
            AccessMutation::CreatePairing {
                label: (!label.is_empty()).then_some(label),
                scopes,
            },
            cx,
        );
    }

    fn endpoint_inventory(
        &self,
        environment: &Environment,
        cx: &App,
    ) -> settings_access::EndpointInventory {
        let facts = self.devices.read(cx).config_facts();
        settings_access::inventory(environment, &facts.direct_endpoints)
    }

    fn endpoint_preference_id(&self, environment: &Environment) -> String {
        self.action_id(environment)
    }

    fn saved_endpoint_key(&self, environment: &Environment) -> Option<String> {
        crate::environment_prefs::load()
            .default_advertised_endpoint(&self.endpoint_preference_id(environment))
            .map(str::to_owned)
    }

    fn default_network_endpoint(
        &self,
        environment: &Environment,
        inventory: &settings_access::EndpointInventory,
    ) -> Option<settings_access::AdvertisedEndpoint> {
        let saved = self.saved_endpoint_key(environment);
        settings_access::select_pairing_endpoint(&inventory.network, saved.as_deref()).cloned()
    }

    fn default_share_endpoint_key(
        &self,
        environment: &Environment,
        inventory: &settings_access::EndpointInventory,
    ) -> Option<String> {
        self.default_network_endpoint(environment, inventory)
            .map(|endpoint| endpoint.preference_key())
    }

    fn sync_reveal(&mut self, cx: &App) {
        let Some(reveal) = self.reveal.as_ref() else {
            return;
        };
        let link_id = reveal.link_id.clone();
        let mode = reveal.mode;
        let endpoint_id = reveal.endpoint_id.clone();
        let Some(created) = self.live_pairing(&link_id) else {
            self.reveal = None;
            return;
        };
        let credential = created.credential.credential.clone();
        if mode == RevealMode::Code {
            if let Some(reveal) = self.reveal.as_mut() {
                reveal.endpoint_id = None;
                reveal.value = credential;
                reveal.is_url = false;
            }
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            self.reveal = None;
            return;
        };
        let inventory = self.endpoint_inventory(&environment, cx);
        let default_key = self.default_share_endpoint_key(&environment, &inventory);
        let selected = settings_access::select_share_endpoint(
            &inventory.all,
            endpoint_id.as_deref(),
            default_key.as_deref(),
        );
        let endpoint_id = selected.map(|endpoint| endpoint.id.clone());
        let (value, is_url) = match selected {
            Some(endpoint) => {
                match settings_access::shareable_pairing_url(&endpoint.http_base_url, &credential) {
                    Some(url) => (url, true),
                    None => (credential.clone(), false),
                }
            }
            None => (credential.clone(), false),
        };
        if let Some(reveal) = self.reveal.as_mut() {
            reveal.endpoint_id = endpoint_id;
            reveal.value = value;
            reveal.is_url = is_url;
        }
    }

    fn open_reveal(&mut self, link_id: String, prefer_url: bool, cx: &mut Context<Self>) {
        let Some(created) = self.live_pairing(&link_id) else {
            return;
        };
        let endpoint_id = prefer_url
            .then(|| self.share_endpoints.get(&link_id).cloned())
            .flatten();
        self.reveal = Some(RevealDialog {
            link_id,
            mode: if prefer_url {
                RevealMode::Share
            } else {
                RevealMode::Code
            },
            endpoint_id,
            value: created.credential.credential.clone(),
            is_url: false,
        });
        self.sync_reveal(cx);
        cx.notify();
    }

    fn select_reveal_endpoint(
        &mut self,
        link_id: &str,
        endpoint_id: String,
        cx: &mut Context<Self>,
    ) {
        if !self
            .reveal
            .as_ref()
            .is_some_and(|reveal| reveal.link_id == link_id && reveal.mode == RevealMode::Share)
        {
            return;
        }
        self.share_endpoints
            .insert(link_id.to_owned(), endpoint_id.clone());
        if let Some(reveal) = self.reveal.as_mut() {
            reveal.endpoint_id = Some(endpoint_id);
        }
        self.sync_reveal(cx);
        cx.notify();
    }

    fn live_pairing(&self, id: &str) -> Option<&CreatedPairing> {
        self.created.get(id).filter(|created| {
            crate::usage::parse_timestamp(&created.credential.expires_at)
                .is_some_and(|expires| expires > crate::auth::now_ms() as i64)
        })
    }

    fn forget_pairing(&mut self, id: &str) {
        self.created.remove(id);
        if self
            .reveal
            .as_ref()
            .is_some_and(|reveal| reveal.link_id == id)
        {
            self.reveal = None;
        }
    }

    fn copy_reveal(&mut self, id: &str, copy_link: bool, cx: &mut Context<Self>) {
        let Some(reveal) = self.reveal.as_ref().filter(|reveal| reveal.link_id == id) else {
            return;
        };
        let Some(created) = self.live_pairing(id) else {
            self.forget_pairing(id);
            cx.notify();
            return;
        };
        let value = if copy_link && reveal.is_url {
            &reveal.value
        } else {
            &created.credential.credential
        };
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(value.clone()),
        );
        self.mutation_notice = Some(
            if copy_link {
                "Pairing link copied."
            } else {
                "Pairing code copied."
            }
            .to_owned(),
        );
        cx.notify();
    }

    fn revoke_pairing_link(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return;
        }
        self.start_mutation(AccessMutation::RevokePairingLink { id }, cx);
    }

    fn request_revoke_client(&mut self, session_id: String, label: String, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return;
        }
        if self.mutation_pending(MutationTarget::Client(session_id.clone())) {
            return;
        }
        self.confirm = Some(AccessConfirm::RevokeClient { session_id, label });
        cx.notify();
    }

    fn can_revoke_others(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot
                .client_sessions
                .iter()
                .any(|session| !session.current)
        })
    }

    fn request_revoke_others(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return;
        }
        if !self.can_revoke_others() || self.mutation_pending(MutationTarget::Others) {
            return;
        }
        self.confirm = Some(AccessConfirm::RevokeOthers);
        cx.notify();
    }

    fn confirm_current(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm.clone() else {
            return;
        };
        match &confirm {
            AccessConfirm::NetworkAccess(mode) => {
                self.confirm_network_access(*mode, cx);
                return;
            }
            AccessConfirm::TailscaleDisable => {
                self.confirm_tailscale_disable(cx);
                return;
            }
            _ => {}
        }
        let mutation = match confirm {
            AccessConfirm::RevokeOthers => AccessMutation::RevokeOtherClients,
            AccessConfirm::RevokeClient { session_id, .. } => {
                AccessMutation::RevokeClient { session_id }
            }
            AccessConfirm::NetworkAccess(_) | AccessConfirm::TailscaleDisable => {
                unreachable!("handled above")
            }
        };
        if self.start_mutation(mutation, cx) {
            self.confirm = None;
        }
        cx.notify();
    }

    fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        cx.notify();
    }

    /// A response for a selection that has since changed must not replace the new environment.
    pub(super) fn on_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        if self
            .cloud_environment_link_pending
            .as_ref()
            .is_some_and(|pending| pending.token == token)
        {
            if matches!(event, crate::status::CallEvent::Progress(_)) {
                return;
            }
            let pending = self.cloud_environment_link_pending.take().expect("pending");
            let environment = self.selected_environment(cx);
            let current = self.active
                && pending.generation == self.generation
                && self.environment.as_deref() == Some(pending.environment.as_str())
                && environment.as_ref().is_some_and(|environment| {
                    environment.id == pending.environment
                        && environment.connected
                        && environment
                            .permission
                            .grants(crate::permissions::ScopeRequirement::RelayWrite)
                        && environment
                            .permission
                            .grants(crate::permissions::ScopeRequirement::RelayRead)
                });
            if !current {
                cx.notify();
                return;
            }
            match event {
                crate::status::CallEvent::Done(_) if !pending.publish => {
                    self.refresh_tunnel_usage();
                    self.refresh_cloud_link(cx);
                }
                crate::status::CallEvent::Done(_) => {
                    let environment = environment.expect("current environment");
                    let blocked =
                        self.connect_denial(cx).is_some() || !Self::can_manage_relay(&environment);
                    self.refresh_tunnel_usage();
                    self.start_cloud_preferences(
                        &environment,
                        json!({ "publishAgentActivity": pending.publish }),
                        cx,
                    );
                    if self.cloud_preferences_pending.is_none() {
                        if blocked {
                            let reason = self.connect_denial(cx).unwrap_or_else(|| {
                                tr("Your session does not have permission to manage T3 Connect access.")
                            });
                            self.notice(tr("Could not update T3 Connect"), Some(reason), true, cx);
                        }
                        self.refresh_cloud_link(cx);
                    }
                }
                crate::status::CallEvent::Failed(message) => {
                    self.notice(tr("Could not update T3 Connect"), Some(message), true, cx);
                    self.refresh_tunnel_usage();
                    self.refresh_cloud_link(cx);
                }
                crate::status::CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if self
            .cloud_preferences_pending
            .as_ref()
            .is_some_and(|pending| pending.token == token)
        {
            if matches!(event, crate::status::CallEvent::Progress(_)) {
                return;
            }
            let pending = self.cloud_preferences_pending.take().expect("pending");
            let current = self.active
                && pending.generation == self.generation
                && self.environment.as_deref() == Some(pending.environment.as_str())
                && self.selected_environment(cx).is_some_and(|environment| {
                    environment.id == pending.environment
                        && environment.connected
                        && environment
                            .permission
                            .grants(crate::permissions::ScopeRequirement::RelayWrite)
                        && environment
                            .permission
                            .grants(crate::permissions::ScopeRequirement::RelayRead)
                });
            if !current {
                cx.notify();
                return;
            }
            match event {
                crate::status::CallEvent::Done(value) => {
                    self.refresh_tunnel_usage();
                    match serde_json::from_value::<CloudLinkFacts>(value) {
                        Ok(mut facts) => {
                            if facts.linkable_here.is_none() {
                                facts.linkable_here = self
                                    .cloud_link_facts()
                                    .and_then(|facts| facts.linkable_here);
                            }
                            self.cloud_link = CloudLink::Loaded(Some(facts));
                        }
                        Err(_) => {
                            self.notice(
                                tr("Could not update T3 Connect"),
                                Some("The environment's answer could not be read.".to_owned()),
                                true,
                                cx,
                            );
                            self.refresh_cloud_link(cx);
                        }
                    }
                }
                crate::status::CallEvent::Failed(message) => {
                    self.notice(tr("Could not update T3 Connect"), Some(message), true, cx);
                    self.refresh_tunnel_usage();
                    self.refresh_cloud_link(cx);
                }
                crate::status::CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if let CloudLink::Loading { request, .. } = &self.cloud_link
            && request.token == token
        {
            if matches!(event, crate::status::CallEvent::Progress(_)) {
                return;
            }
            let current = self.active
                && request.generation == self.generation
                && self.selected_environment(cx).is_some_and(|environment| {
                    environment.id == request.environment
                        && environment.connected
                        && environment
                            .permission
                            .grants(crate::permissions::ScopeRequirement::RelayRead)
                });
            self.cloud_link = if current {
                CloudLink::Loaded(match event {
                    crate::status::CallEvent::Done(value) => serde_json::from_value(value).ok(),
                    _ => None,
                })
            } else {
                CloudLink::Idle
            };
            cx.notify();
            return;
        }
        if self.devices.read(cx).owns_token(token) {
            self.sync_devices(cx);
            self.devices
                .update(cx, |devices, cx| devices.on_call(token, event, cx));
            return;
        }
        if let Some(pending) = self.environment_pending.remove(&token) {
            if matches!(event, crate::status::CallEvent::Progress(_)) {
                self.environment_pending.insert(token, pending);
                return;
            }
            let current = self.active
                && pending.generation == self.generation
                && self.environment.as_deref() == Some(pending.environment.as_str());
            match pending.action {
                EnvironmentAction::Rename { action_id, label } => match event {
                    crate::status::CallEvent::Done(_) => {
                        if !label.trim().is_empty() {
                            self.label_overrides
                                .insert(action_id.clone(), label.clone());
                            environment_state::update(&action_id, |state| {
                                state.label = label.clone()
                            });
                        } else {
                            self.label_overrides.remove(&action_id);
                        }
                        if current
                            && self
                                .rename
                                .as_ref()
                                .is_some_and(|rename| rename.environment == pending.environment)
                        {
                            self.rename = None;
                        }
                    }
                    crate::status::CallEvent::Failed(message) => {
                        if current
                            && let Some(rename) = self.rename.as_mut()
                            && rename.environment == pending.environment
                        {
                            rename.busy = false;
                            rename.error = Some(message.clone());
                        }
                        self.notice("Could not rename environment", Some(message), true, cx);
                    }
                    crate::status::CallEvent::Progress(_) => {}
                },
                EnvironmentAction::Icon {
                    action_id,
                    requested,
                    previous,
                } => {
                    if let crate::status::CallEvent::Failed(message) = event {
                        if self.icon_overrides.get(&action_id) == Some(&requested) {
                            self.icon_overrides.remove(&action_id);
                        }
                        environment_state::update(&action_id, |state| {
                            if state.machine == requested {
                                state.machine = previous;
                            }
                        });
                        self.notice("Could not change the icon", Some(message), true, cx);
                    }
                }
                EnvironmentAction::PreviewTunnel(enabled) if current => match event {
                    crate::status::CallEvent::Done(settings)
                        if settings["enablePreviewTunnel"].as_bool() == Some(enabled) =>
                    {
                        self.devices
                            .update(cx, |devices, cx| devices.set_preview_tunnel(enabled, cx));
                    }
                    crate::status::CallEvent::Done(_) => self.notice(
                        "Could not update the preview tunnel",
                        Some("The environment did not confirm the new setting.".to_owned()),
                        true,
                        cx,
                    ),
                    crate::status::CallEvent::Failed(message) => self.notice(
                        "Could not update the preview tunnel",
                        Some(message),
                        true,
                        cx,
                    ),
                    crate::status::CallEvent::Progress(_) => {}
                },
                EnvironmentAction::PreviewTunnel(_) => {}
            }
            cx.notify();
            return;
        }
        let Some(request) = self.request.as_ref() else {
            return;
        };
        if request.token != token || request.generation != self.generation {
            return;
        }
        let allowed = self.active
            && self.selected_environment(cx).is_some_and(|environment| {
                environment.id == request.environment
                    && settings_access::can_read(&environment.permission, environment.connected)
            });
        if !allowed {
            self.stop_request();
            self.snapshot = None;
            self.error = None;
            self.scopes_open = None;
            self.sync_devices(cx);
            cx.notify();
            return;
        }
        match event {
            crate::status::CallEvent::Progress(value) => {
                match self
                    .snapshot
                    .get_or_insert_with(AccessSnapshot::default)
                    .apply_json(value)
                {
                    Ok(removed) => {
                        self.error = None;
                        if let Some(id) = removed {
                            self.forget_pairing(&id);
                        }
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            crate::status::CallEvent::Done(_) => {
                self.request = None;
            }
            crate::status::CallEvent::Failed(message) => {
                self.request = None;
                self.snapshot = None;
                self.error = Some(message);
            }
        }
        self.sync_devices(cx);
        cx.notify();
    }

    fn choose_environment(&mut self, id: String, cx: &mut Context<Self>) {
        self.requested_environment = Some(id);
        self.picker_open = false;
        self.sync_selection(cx);
        self.sync_access(cx);
        cx.notify();
    }

    fn environment_picker(
        &self,
        candidates: &[Environment],
        selected: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let label = settings_labs::environment_label(selected, candidates);
        let choices = candidates
            .iter()
            .map(|environment| settings_labs::Choice {
                value: environment.id.clone(),
                label: settings_labs::environment_label(environment, candidates),
                secondary: String::new(),
                offline: !environment.connected,
                icon: settings_labs::ChoiceIcon::Machine(environment.machine),
            })
            .collect();
        let search = self.search.clone();
        let query = search.read(cx).value().to_string();
        let on_open = {
            let view = view.clone();
            let search = search.clone();
            Rc::new(move |opened, window: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.picker_open = opened;
                    if opened {
                        let handle = search.read(cx).focus_handle(cx);
                        window.focus(&handle, cx);
                    }
                    cx.notify();
                });
            })
        };
        let on_pick = {
            let view = view.clone();
            Rc::new(move |value: String, _: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| this.choose_environment(value, cx));
            })
        };
        picker(
            Picker {
                id: "settings-access-environment",
                label,
                icon: Some(settings_labs::ChoiceIcon::Machine(selected.machine)),
                all: None,
                choices,
                selected: selected.id.clone(),
                open: self.picker_open,
                search,
                query,
                on_open,
                on_pick,
                style: PickerStyle::default(),
            },
            window,
            cx,
        )
    }

    fn permissions_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let open = self.permissions_open;
        h_flex()
            .id("settings-access-permissions")
            .debug_selector(|| "settings-access-permissions".to_owned())
            .min_h(px(44.))
            .w_full()
            .items_center()
            .gap_2()
            .px_4()
            .cursor_pointer()
            .child(
                Icon::new(Icons::ChevronRight)
                    .size(px(14.))
                    .text_color(theme.muted_foreground)
                    .when(open, |icon| icon.rotate(gpui::turns(0.25))),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("Permissions")),
            )
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.permissions_open = !this.permissions_open;
                    cx.notify();
                });
            })
            .into_any_element()
    }

    fn permissions_detail(&self, environment: &Environment, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let body = if !environment.connected {
            div()
                .text_color(theme.muted_foreground)
                .child(tr(
                    "Connect to this environment to view this session’s permissions.",
                ))
                .into_any_element()
        } else {
            match environment.permission.authenticated() {
                None => div()
                    .text_color(theme.muted_foreground)
                    .child(tr("Checking permissions…"))
                    .into_any_element(),
                Some(false) => div()
                    .text_color(theme.muted_foreground)
                    .child(tr(
                        "This environment did not accept your session. Reconnect to try again.",
                    ))
                    .into_any_element(),
                Some(true) => v_flex()
                    .gap_3()
                    .child(div().text_color(theme.muted_foreground).child(tr(
                        "These permissions apply to this client’s current connection.",
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(24.))
                            .gap_y(px(8.))
                            .children(settings_access::SCOPE_OPTIONS.iter().map(
                                |(scope, title)| {
                                    let granted = environment.permission.grants_named(scope);
                                    h_flex()
                                        .w(px(280.))
                                        .items_start()
                                        .justify_between()
                                        .gap_3()
                                        .child(div().child(*title))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(theme.muted_foreground)
                                                .child(if granted {
                                                    tr("Allowed")
                                                } else {
                                                    tr("Not granted")
                                                }),
                                        )
                                },
                            )),
                    )
                    .into_any_element(),
            }
        };
        div()
            .px_4()
            .py_3()
            .text_xs()
            .line_height(px(16.))
            .child(body)
            .into_any_element()
    }

    fn environment_section(
        &mut self,
        environment: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let facts = self.devices.read(cx).config_facts();
        let mut rows = Vec::new();
        if let Some(notice) = self.managed_notice(&facts, cx) {
            rows.push(notice);
        }
        if let Some(version) = self.maintenance_row(environment, cx) {
            rows.push(version);
        }
        rows.extend(self.network_access_rows(environment, window, cx));
        rows.extend(self.advertised_endpoint_rows(environment, cx));
        if let Some(tailscale) = self.tailscale_https_row(environment, window, cx) {
            rows.push(tailscale);
        }
        rows.extend(self.t3_connect_rows(environment, window, cx));
        if let Some(publish) = self.publish_activity_row(environment, window, cx) {
            rows.push(publish);
        }
        if let Some(hold) = self.hold_webhooks_row(environment, window, cx) {
            rows.push(hold);
        }
        if let Some(approval) = self.approval_row(window, cx) {
            rows.push(approval);
        }
        if let Some(mcp) = self.mcp_url_row(environment, cx) {
            rows.push(mcp);
        }
        if let Some(preview) = self.preview_tunnel_row(environment, &facts, window, cx) {
            rows.push(preview);
        }
        rows.push(self.permissions_trigger(cx));
        if self.permissions_open {
            rows.push(self.permissions_detail(environment, cx));
        }
        section_with_action(
            self.effective_label(environment),
            Some(self.environment_actions(environment, cx)),
            group(rows, cx),
        )
        .into_any_element()
    }

    fn maintenance_sender(&self, environment: &Environment) -> Option<ActionSender> {
        if environment.id == PRIMARY_ENVIRONMENT {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(&self.action_id(environment))
        }
    }

    fn start_environment_update(&mut self, environment: &Environment, cx: &mut Context<Self>) {
        if !environment.connected
            || !environment
                .permission
                .grants(crate::permissions::ScopeRequirement::EnvironmentMaintain)
        {
            return;
        }
        let id = self.action_id(environment);
        let Some(machine) = server_maintenance::get(&id) else {
            return;
        };
        let Some(mismatch) = server_maintenance::resolve_version_mismatch(
            machine.descriptor.server_version.as_deref(),
            server_maintenance::client_server_version(),
        ) else {
            return;
        };
        if !machine.descriptor.supports_client_update()
            || machine
                .descriptor
                .client_update_denial(&mismatch.client_version)
                .is_some()
            || server_maintenance::crosses_release_track(
                &mismatch.server_version,
                &mismatch.client_version,
            )
        {
            return;
        }
        let Some(sender) = self.maintenance_sender(environment) else {
            return;
        };
        let _ = server_maintenance::start_update(
            UpdateRequest {
                environment_id: id,
                target_version: mismatch.client_version,
                channel: None,
                target_database_migration: None,
                allow_track_crossing: false,
            },
            sender,
        );
        cx.notify();
    }

    /// `Version` row of the web's Sharing & access page: the selected environment's version,
    /// update progress, failure and retry.
    fn maintenance_row(
        &self,
        environment: &Environment,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !environment.connected
            || !environment
                .permission
                .grants(crate::permissions::ScopeRequirement::EnvironmentMaintain)
        {
            return None;
        }
        let id = self.action_id(environment);
        let machine = server_maintenance::get(&id);
        let descriptor = machine
            .as_ref()
            .map(|machine| machine.descriptor.clone())
            .unwrap_or_default();
        let update = machine
            .map(|machine| machine.update)
            .unwrap_or(UpdateState::Idle);
        let theme = Tokens::of(cx);
        let mut description = v_flex().gap_1();
        if let Some(version) = descriptor.server_version.as_deref() {
            let address = if environment.display_url.is_empty() {
                version.to_owned()
            } else {
                format!("{version} \u{b7} {}", environment.display_url)
            };
            description = description.child(div().child(address));
        } else {
            description = description.child(div().child(tr("Loading\u{2026}")));
        }
        if let Some(denial) = descriptor.managed.denial(None) {
            description = description.child(div().text_color(theme.muted_foreground).child(denial));
        }
        match &update {
            UpdateState::Idle => {}
            UpdateState::Running { stage, .. } => {
                description = description.child(div().child(stage.label()));
            }
            UpdateState::Failed { message, .. } => {
                description =
                    description.child(div().text_color(theme.destructive).child(message.clone()));
            }
        }
        let mismatch = server_maintenance::resolve_version_mismatch(
            descriptor.server_version.as_deref(),
            server_maintenance::client_server_version(),
        );
        let managed_denial = mismatch
            .as_ref()
            .and_then(|mismatch| descriptor.client_update_denial(&mismatch.client_version));
        let cross_track = mismatch.as_ref().is_some_and(|mismatch| {
            server_maintenance::crosses_release_track(
                &mismatch.server_version,
                &mismatch.client_version,
            )
        });
        let can_update = mismatch.is_some()
            && descriptor.supports_client_update()
            && managed_denial.is_none()
            && !cross_track;
        let view = cx.entity();
        let environment = environment.clone();
        let control = if update.is_running() {
            xs_button(
                "settings-access-version-updating",
                Variant::Outline,
                false,
                cx,
            )
            .debug_selector(|| "settings-access-version-updating".to_owned())
            .child(tr("Updating\u{2026}"))
            .into_any_element()
        } else if can_update {
            let label = if update.is_failed() {
                tr("Retry update")
            } else {
                format!(
                    "Update to {}",
                    mismatch
                        .as_ref()
                        .map(|mismatch| mismatch.client_version.as_str())
                        .unwrap_or_default()
                )
            };
            xs_button("settings-access-version-update", Variant::Outline, true, cx)
                .debug_selector(|| "settings-access-version-update".to_owned())
                .child(label)
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.start_environment_update(&environment, cx)
                    });
                })
                .into_any_element()
        } else if mismatch.is_some() {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(if managed_denial.is_some() {
                    tr("Managed")
                } else if descriptor.self_update
                    == Some(server_maintenance::SelfUpdateCapability::DesktopManaged)
                    && !descriptor.desktop_app_update
                {
                    tr("Update the desktop app on this machine")
                } else if descriptor.self_update.is_none() {
                    tr("Update on this machine")
                } else if cross_track {
                    tr("Switch tracks in About")
                } else {
                    tr("Unavailable")
                })
                .into_any_element()
        } else if descriptor.server_version.is_some() {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr("Up to date"))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        Some(
            row(tr("Version"), description, None, control, true, cx)
                .id("settings-access-version")
                .debug_selector(|| "settings-access-version".to_owned())
                .into_any_element(),
        )
    }

    fn advertised_endpoint_rows(
        &self,
        environment: &Environment,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = Tokens::of(cx);
        let facts = self.devices.read(cx).config_facts();
        let inventory = settings_access::inventory(environment, &facts.direct_endpoints);
        let tailscale = self.tailscale_endpoint(&facts, cx);
        let mut visible = inventory.network.clone();
        if let Some(tailscale) = tailscale.clone()
            && !visible.iter().any(|endpoint| endpoint.id == tailscale.id)
        {
            visible.push(tailscale);
        }
        let can_read = settings_access::can_read(&environment.permission, environment.connected);
        let can_write = settings_access::can_write(&environment.permission, environment.connected);
        let can_discover = environment.connected
            && environment
                .permission
                .grants(crate::permissions::ScopeRequirement::OrchestrationRead);
        let default = self.default_network_endpoint(environment, &inventory);
        let (description, mut expandable) = if !environment.connected {
            (
                "Offline. Connect to this environment to discover and use advertised endpoints."
                    .to_owned(),
                false,
            )
        } else if can_discover && !facts.loaded {
            (
                if facts.discovery_failed {
                    "Endpoint discovery failed. Showing only this connection's route.".to_owned()
                } else {
                    "Discovering reachable endpoints…".to_owned()
                },
                false,
            )
        } else if let Some(endpoint) = default.as_ref() {
            (
                if endpoint.reachability == settings_access::EndpointReachability::Loopback {
                    format!("This machine (code only): {}", endpoint.http_base_url)
                } else {
                    format!("Reachable at {}", endpoint.http_base_url)
                },
                inventory.network.len() > 1,
            )
        } else if !can_discover {
            (
                "Endpoint discovery is unavailable for this session.".to_owned(),
                false,
            )
        } else {
            (
                "Limited to this machine. Loopback pairing is code-only.".to_owned(),
                false,
            )
        };
        if tailscale.is_some() {
            expandable = true;
        }
        let control = if expandable {
            let view = cx.entity();
            xs_button(
                "settings-access-endpoints-toggle",
                Variant::Outline,
                true,
                cx,
            )
            .debug_selector(|| "settings-access-endpoints-toggle".to_owned())
            .child(if self.endpoints_expanded {
                tr("Hide")
            } else if visible.len() > 1 {
                format!("+{}", visible.len().saturating_sub(1))
            } else {
                tr("Show")
            })
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.endpoints_expanded = !this.endpoints_expanded;
                    cx.notify();
                });
            })
            .into_any_element()
        } else {
            div().into_any_element()
        };
        let mut rows = vec![
            row(
                tr("Advertised endpoints"),
                description,
                None,
                control,
                true,
                cx,
            )
            .id("settings-access-endpoints")
            .debug_selector(|| "settings-access-endpoints".to_owned())
            .into_any_element(),
        ];
        if environment.connected && self.endpoints_expanded {
            for (index, endpoint) in visible.iter().enumerate() {
                let is_default = default
                    .as_ref()
                    .is_some_and(|selected| selected.id == endpoint.id);
                let is_tailscale = endpoint.is_tailscale_https();
                let needs_setup =
                    is_tailscale && endpoint.status != settings_access::EndpointStatus::Available;
                let can_disable =
                    is_tailscale && endpoint.status == settings_access::EndpointStatus::Available;
                let mut action = h_flex().flex_shrink_0().items_center().gap_2();
                if endpoint.reachability == settings_access::EndpointReachability::Loopback {
                    action = action.child(
                        div()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.muted)
                            .px_2()
                            .py_0p5()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(tr("Code only")),
                    );
                }
                action = action.child(if needs_setup {
                    let denial = facts
                        .managed_policy
                        .as_ref()
                        .and_then(crate::providers::ManagedPolicy::remote_clients_denial);
                    let enabled = denial.is_none() && !self.exposure.updating;
                    let endpoint = endpoint.clone();
                    let view = cx.entity();
                    xs_button(
                        SharedString::from(format!("settings-access-endpoint-setup-{index}")),
                        Variant::Outline,
                        enabled,
                        cx,
                    )
                    .debug_selector({
                        let id = format!("settings-access-endpoint-setup-{index}");
                        move || id.clone()
                    })
                    .child(if self.exposure.updating {
                        tr("Saving…")
                    } else {
                        tr("Setup")
                    })
                    .when(enabled, |button| {
                        button.on_click(move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.open_tailscale_setup(endpoint.clone(), window, cx)
                            });
                        })
                    })
                    .into_any_element()
                } else if can_disable {
                    let view = cx.entity();
                    xs_button(
                        SharedString::from(format!("settings-access-endpoint-disable-{index}")),
                        Variant::DestructiveOutline,
                        !self.exposure.updating,
                        cx,
                    )
                    .debug_selector({
                        let id = format!("settings-access-endpoint-disable-{index}");
                        move || id.clone()
                    })
                    .child(if self.exposure.updating {
                        tr("Saving…")
                    } else {
                        tr("Disable")
                    })
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.confirm = Some(AccessConfirm::TailscaleDisable);
                            cx.notify();
                        });
                    })
                    .into_any_element()
                } else if is_default {
                    div()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(theme.primary.opacity(0.3))
                        .bg(theme.primary.opacity(0.1))
                        .px_2()
                        .py_0p5()
                        .text_size(px(10.))
                        .text_color(theme.primary)
                        .child(tr("Default"))
                        .into_any_element()
                } else {
                    let environment_id = self.endpoint_preference_id(environment);
                    let endpoint_key = endpoint.preference_key();
                    let view = cx.entity();
                    xs_button(
                        SharedString::from(format!("settings-access-endpoint-default-{index}")),
                        Variant::Outline,
                        true,
                        cx,
                    )
                    .debug_selector({
                        let id = format!("settings-access-endpoint-default-{index}");
                        move || id.clone()
                    })
                    .child(tr("Set as default"))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |_, cx| {
                            environment_prefs::set_default_advertised_endpoint(
                                &environment_id,
                                Some(endpoint_key.clone()),
                            );
                            cx.notify();
                        });
                    })
                    .into_any_element()
                });
                rows.push(
                    v_flex()
                        .w_full()
                        .px_4()
                        .py_3()
                        .child(
                            h_flex()
                                .w_full()
                                .items_start()
                                .justify_between()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .min_w_0()
                                        .gap_0p5()
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(endpoint.label.clone()),
                                                )
                                                .when(needs_setup, |row| {
                                                    row.child(
                                                        div()
                                                            .rounded(px(6.))
                                                            .border_1()
                                                            .border_color(
                                                                theme.border.opacity(0.7),
                                                            )
                                                            .px_1()
                                                            .text_size(px(10.))
                                                            .text_color(
                                                                theme.muted_foreground,
                                                            )
                                                            .debug_selector({
                                                                let id = format!(
                                                                    "settings-access-endpoint-setup-required-{index}"
                                                                );
                                                                move || id.clone()
                                                            })
                                                            .child(tr("Setup required")),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(if needs_setup {
                                                    String::new()
                                                } else {
                                                    endpoint.http_base_url.clone()
                                                }),
                                        ),
                                )
                                .child(action),
                        )
                        .into_any_element(),
                );
            }
        }
        if !environment.connected {
            rows.push(
                div()
                    .id("settings-access-endpoints-offline")
                    .debug_selector(|| "settings-access-endpoints-offline".to_owned())
                    .child(note_row(
                        "Reconnect to view the selected environment's endpoints and pairing controls.",
                        true,
                        cx,
                    ))
                    .into_any_element(),
            );
        } else {
            if can_read && !can_write {
                rows.push(
                    div()
                        .id("settings-access-endpoints-readonly")
                        .debug_selector(|| "settings-access-endpoints-readonly".to_owned())
                        .child(note_row(
                            "Read-only access. You can view endpoints and pairing links; creating and revoking links requires access:write.",
                            true,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            if !can_discover {
                rows.push(
                    note_row(
                        "Showing only this connection's route. Endpoint discovery needs permission to read the environment's configuration.",
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
            } else if facts.loaded && inventory.network.is_empty() {
                rows.push(
                    note_row(
                        "Loopback endpoints are code-only. Use Copy code to pair from this machine.",
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        rows
    }

    fn managed_notice(&self, facts: &ConfigFacts, cx: &mut Context<Self>) -> Option<AnyElement> {
        let policy = facts.managed_policy.as_ref()?;
        let theme = Tokens::of(cx);
        let mut line = h_flex()
            .items_start()
            .gap_2()
            .child(
                Icon::new(Icons::Building2)
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "This environment is managed by {}.",
                        policy.organization
                    )),
            );
        if let Some(url) = policy.support_url.as_deref().and_then(http_url) {
            line = line.child(
                div()
                    .id("settings-access-managed-help")
                    .debug_selector(|| "settings-access-managed-help".to_owned())
                    .cursor_pointer()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.foreground)
                    .child(tr("Get help"))
                    .on_click(move |_, _, cx| cx.open_url(url.as_str())),
            );
        }
        Some(
            div()
                .id("settings-access-managed-notice")
                .debug_selector(|| "settings-access-managed-notice".to_owned())
                .px_4()
                .py_3()
                .child(line)
                .into_any_element(),
        )
    }

    fn environment_actions(&self, environment: &Environment, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let environment_id = environment.id.clone();
        let action_id = self.action_id(environment);
        let pinned = environment_prefs::load().pinned(&action_id);
        let facts = self.devices.read(cx).config_facts();
        let machine = self.effective_machine(environment);
        let icon_open = self.icon_menu;
        let icon_lock = Self::icon_lock(environment, &facts);
        let trigger = icon_button("settings-access-actions", Variant::GhostMuted, true, cx)
            .debug_selector(|| "settings-access-actions".to_owned())
            .child(Icon::new(Icons::Ellipsis).size(px(16.)));
        Popover::new("settings-access-actions-popover")
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(self.menu_open)
            .p_0()
            .appearance(false)
            .on_open_change({
                let view = view.clone();
                move |opened, _, cx| {
                    view.update(cx, |this, cx| {
                        this.menu_open = *opened;
                        if !*opened {
                            this.icon_menu = false;
                        }
                        cx.notify();
                    });
                }
            })
            .trigger(PopTrigger::new(trigger))
            .content(move |_, _, cx| {
                let theme = Tokens::of(cx);
                let mut items = popup_shell(cx).w(px(240.)).p_1();
                let pin_label = if pinned { "Unpin" } else { "Pin" };
                let pin_action = action_id.clone();
                items = items.child(
                    menu_item("settings-access-menu-pin", pin_label, false, cx)
                        .debug_selector(|| "settings-access-menu-pin".to_owned())
                        .child(
                            Icon::new(if pinned { Icons::PinOff } else { Icons::Pin })
                                .size(px(14.)),
                        )
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    environment_prefs::set_pinned(&pin_action, !pinned);
                                    this.menu_open = false;
                                    this.icon_menu = false;
                                    cx.notify();
                                });
                            }
                        }),
                );
                items = items.child(
                    menu_item("settings-access-menu-icon", "Icon", false, cx)
                        .debug_selector(|| "settings-access-menu-icon".to_owned())
                        .justify_between()
                        .child(Icon::new(Icons::ChevronRight).size(px(14.)))
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.icon_menu = !this.icon_menu;
                                    cx.notify();
                                });
                            }
                        }),
                );
                if icon_open {
                    if let Some(lock) = icon_lock {
                        items = items.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(lock),
                        );
                    }
                    let detected_kind = facts.detected_machine.unwrap_or(MachineKind::Server);
                    for (kind, label) in MACHINES {
                        let detected = kind == detected_kind;
                        let selected = kind == machine;
                        let enabled = icon_lock.is_none();
                        let environment_id = environment_id.clone();
                        items = items.child(
                            h_flex()
                                .id((
                                    SharedString::from(format!(
                                        "settings-access-icon-{}-{}",
                                        environment_id,
                                        kind.wire()
                                    )),
                                    0usize,
                                ))
                                .debug_selector({
                                    let id = format!(
                                        "settings-access-icon-{}-{}",
                                        environment_id,
                                        kind.wire()
                                    );
                                    move || id.clone()
                                })
                                .min_h(px(28.))
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .pl(px(16.))
                                .text_sm()
                                .when(selected, |row| row.bg(theme.foreground.opacity(0.08)))
                                .when(enabled, |row| {
                                    row.cursor_pointer().hover(|style| style.bg(theme.accent))
                                })
                                .when(!enabled, |row| row.opacity(0.64))
                                .child(Icon::new(machine_icon(kind)).size(px(14.)))
                                .child(label)
                                .when(detected, |row| {
                                    row.child(
                                        div().text_xs().text_color(theme.muted_foreground).child(
                                            if facts.detected_machine.is_some() {
                                                "detected"
                                            } else {
                                                "default"
                                            },
                                        ),
                                    )
                                })
                                .when(enabled, |row| {
                                    let view = view.clone();
                                    row.on_click(move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            this.set_environment_icon(kind, cx)
                                        });
                                    })
                                }),
                        );
                    }
                    items = items.child(div().h(px(1.)).my_1().bg(theme.border.opacity(0.5)));
                }
                items = items.child(
                    menu_item("settings-access-menu-rename", "Rename…", false, cx)
                        .debug_selector(|| "settings-access-menu-rename".to_owned())
                        .child(Icon::new(Icons::SquarePen).size(px(14.)))
                        .on_click({
                            let view = view.clone();
                            move |_, window, cx| {
                                view.update(cx, |this, cx| this.open_rename(window, cx));
                            }
                        }),
                );
                items
            })
            .into_any_element()
    }

    fn mcp_url_row(&self, environment: &Environment, cx: &mut Context<Self>) -> Option<AnyElement> {
        if environment.id != PRIMARY_ENVIRONMENT {
            return None;
        }
        let facts = self.cloud_link_facts();
        let tunnel_url = facts.and_then(CloudLinkFacts::mcp_url);
        let via_tunnel = tunnel_url.is_some();
        let url = tunnel_url.or_else(|| local_mcp_url(&environment.display_url))?;
        let loopback = url::Url::parse(&url)
            .ok()
            .is_some_and(|parsed| is_loopback_url(&parsed));
        let description = if via_tunnel {
            match facts
                .and_then(|facts| facts.reachability.as_ref())
                .map(|reachability| reachability.status.as_str())
            {
                Some("reachable") => format!(
                    "Tunnel connected. Give this URL to a hosted agent, such as ChatGPT: {url}"
                ),
                Some("unreachable") => format!(
                    "T3 Connect is unreachable right now. A hosted agent can use this URL after the tunnel recovers: {url}"
                ),
                _ => format!("Give this URL to a hosted agent, such as ChatGPT: {url}"),
            }
        } else if loopback {
            format!("Give this URL to an agent running on this machine: {url}")
        } else {
            format!("Give this URL to an agent that can reach this environment: {url}")
        };
        let view = cx.entity();
        let copy_url = url.clone();
        let copy = xs_button("settings-access-mcp-copy", Variant::Outline, true, cx)
            .debug_selector(|| "settings-access-mcp-copy".to_owned())
            .child(tr("Copy"))
            .on_click(move |_, _, cx| {
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    ClipboardItem::new_string(copy_url.clone()),
                );
                view.update(cx, |this, cx| {
                    this.notice(
                        tr("MCP URL copied"),
                        Some("Paste it into your agent’s MCP settings.".to_owned()),
                        false,
                        cx,
                    );
                });
            })
            .into_any_element();
        Some(
            div()
                .id("settings-access-mcp-url")
                .debug_selector(|| "settings-access-mcp-url".to_owned())
                .child(row(tr("MCP URL"), description, None, copy, true, cx))
                .into_any_element(),
        )
    }

    fn can_manage_relay(environment: &Environment) -> bool {
        environment.connected
            && environment
                .permission
                .grants(crate::permissions::ScopeRequirement::RelayWrite)
    }

    fn can_configure_relay(environment: &Environment) -> bool {
        environment.connected
            && environment
                .permission
                .grants(crate::permissions::ScopeRequirement::RelayConfigure)
    }

    fn connect_denial(&self, cx: &App) -> Option<String> {
        let facts = self.devices.read(cx).config_facts();
        facts
            .managed_policy
            .as_ref()
            .and_then(|policy| policy.connect_denial())
    }

    /// `cloudChangeReplacesLink`: the change needs relay:configure because it links or relinks.
    fn cloud_change_replaces_link(&self, managed_tunnel: bool, publish: bool) -> bool {
        let Some(facts) = self.cloud_link_facts() else {
            return false;
        };
        (managed_tunnel || publish)
            && (!facts.linked || facts.link_revoked || facts.tunnel_active() != managed_tunnel)
    }

    fn needs_relay_configuration(
        &self,
        environment: &Environment,
        managed_tunnel: bool,
        publish: bool,
    ) -> bool {
        !Self::can_configure_relay(environment)
            && self.cloud_link_facts().is_some()
            && self.cloud_change_replaces_link(managed_tunnel, publish)
    }

    fn start_cloud_preferences(
        &mut self,
        environment: &Environment,
        payload: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        if !Self::can_manage_relay(environment)
            || self.cloud_preferences_pending.is_some()
            || self.cloud_environment_link_pending.is_some()
            || self.connect_denial(cx).is_some()
        {
            return;
        }
        let Some(sender) = self.sender_for(&environment.id) else {
            self.notice(
                tr("Could not update T3 Connect"),
                Some("The environment's connection is unavailable.".to_owned()),
                true,
                cx,
            );
            return;
        };
        let token = settings_access::next_token();
        if sender
            .try_send(Action::Call {
                token,
                call: Call::CloudLinkPreferences,
                payload,
            })
            .is_err()
        {
            self.notice(
                tr("Could not update T3 Connect"),
                Some("The environment's connection is unavailable.".to_owned()),
                true,
                cx,
            );
            return;
        }
        self.cloud_preferences_pending = Some(PendingCloudPreferences {
            token,
            environment: environment.id.clone(),
            generation: self.generation,
        });
        cx.notify();
    }

    fn start_cloud_environment_change(
        &mut self,
        environment: &Environment,
        managed_tunnel: bool,
        publish: bool,
        cx: &mut Context<Self>,
    ) {
        if ((managed_tunnel || publish) && !Self::can_configure_relay(environment))
            || !Self::can_manage_relay(environment)
            || self.cloud_environment_link_pending.is_some()
            || self.cloud_preferences_pending.is_some()
            || self.connect_denial(cx).is_some()
        {
            return;
        }
        let Some(sender) = self.sender_for(&environment.id) else {
            self.notice(
                tr("Could not update T3 Connect"),
                Some("The environment's connection is unavailable.".to_owned()),
                true,
                cx,
            );
            return;
        };
        let token = settings_access::next_token();
        let (call, payload) = if managed_tunnel || publish {
            (
                Call::CloudEnvironmentLink,
                json!({ "managedTunnelsEnabled": managed_tunnel }),
            )
        } else {
            (Call::CloudEnvironmentUnlink, json!({}))
        };
        if sender
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .is_err()
        {
            self.notice(
                tr("Could not update T3 Connect"),
                Some("The environment's connection is unavailable.".to_owned()),
                true,
                cx,
            );
            return;
        }
        self.cloud_environment_link_pending = Some(PendingCloudEnvironmentLink {
            token,
            environment: environment.id.clone(),
            generation: self.generation,
            publish,
        });
        cx.notify();
    }

    fn toggle_publish_agent_activity(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let Some(facts) = self.cloud_link_facts() else {
            return;
        };
        if !Self::can_manage_relay(&environment)
            || self.cloud_preferences_pending.is_some()
            || self.cloud_environment_link_pending.is_some()
            || self.cloud_link_pending()
            || self.connect_denial(cx).is_some()
        {
            return;
        }
        let publish = !facts.publish_agent_activity;
        let managed_tunnel = facts.tunnel_active();
        if self.needs_relay_configuration(&environment, managed_tunnel, publish) {
            return;
        }
        if (!publish && !managed_tunnel) || self.cloud_change_replaces_link(managed_tunnel, publish)
        {
            self.start_cloud_environment_change(&environment, managed_tunnel, publish, cx);
            return;
        }
        self.start_cloud_preferences(&environment, json!({ "publishAgentActivity": publish }), cx);
    }

    fn toggle_hold_webhooks(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let Some(facts) = self.cloud_link_facts() else {
            return;
        };
        if !facts.tunnel_active()
            || !Self::can_manage_relay(&environment)
            || self.cloud_preferences_pending.is_some()
            || self.cloud_environment_link_pending.is_some()
            || self.cloud_link_pending()
            || self.connect_denial(cx).is_some()
        {
            return;
        }
        let hold = !facts.hold_webhooks_while_offline;
        self.start_cloud_preferences(
            &environment,
            json!({
                "publishAgentActivity": facts.publish_agent_activity,
                "holdWebhooksWhileOffline": hold,
            }),
            cx,
        );
    }

    fn cloud_switch_control(
        &self,
        id: &'static str,
        checked: bool,
        disabled: bool,
        reason: Option<String>,
        on_toggle: Toggle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .when(disabled, |control| control.opacity(0.55))
            .when_some(reason, |control, reason| control.tooltip(tooltip(reason)))
            .child(switch(
                format!("{id}-toggle"),
                checked,
                on_toggle,
                window,
                cx,
            ))
            .into_any_element()
    }

    fn publish_activity_row(
        &self,
        environment: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.cloud_link_visible() {
            return None;
        }
        let denial = self.connect_denial(cx);
        let can_write = Self::can_manage_relay(environment);
        let tunnel_active = self
            .cloud_link_facts()
            .is_some_and(CloudLinkFacts::tunnel_active);
        let linkable_here = self
            .cloud_link_facts()
            .and_then(|facts| facts.linkable_here)
            .unwrap_or(false);
        let show_switch = denial.is_some() || (linkable_here && can_write) || tunnel_active;
        let signed_out = !self.cloud.signed_in;
        if signed_out && show_switch {
            return None;
        }
        let publish = self
            .cloud_link_facts()
            .is_some_and(|facts| facts.publish_agent_activity);
        let needs_configure = self.needs_relay_configuration(environment, tunnel_active, !publish);
        let pending = self.cloud_preferences_pending.is_some()
            || self.cloud_environment_link_pending.is_some()
            || self.cloud_link_pending();
        let data_loaded = self.cloud_link_facts().is_some();
        let disabled = denial.is_some() || !can_write || !data_loaded || pending || needs_configure;
        let reason = denial.clone().or_else(|| {
            if !can_write {
                Some(tr("Your session does not have permission to manage T3 Connect access."))
            } else if needs_configure {
                Some(
                    tr("This connection needs the relay configuration permission to configure T3 Connect."),
                )
            } else {
                None
            }
        });
        let view = cx.entity();
        let control = if signed_out {
            let enabled = denial.is_none() && !self.cloud.signing_in;
            let button = xs_button(
                "settings-access-publish-agent-activity-sign-in",
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(|| "settings-access-publish-agent-activity-sign-in".to_owned())
            .child(if self.cloud.signing_in {
                tr("Waiting for browser")
            } else {
                tr("Sign in")
            })
            .when(enabled, |button| {
                button.on_click(|_, _, _| cloud::spawn_sign_in())
            });
            if let Some(reason) = denial {
                div()
                    .id("settings-access-publish-agent-activity-managed")
                    .opacity(0.55)
                    .tooltip(tooltip(reason))
                    .child(button)
                    .into_any_element()
            } else {
                button.into_any_element()
            }
        } else {
            let toggle: Toggle = Rc::new({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| this.toggle_publish_agent_activity(cx));
                }
            });
            self.cloud_switch_control(
                "settings-access-publish-agent-activity-switch",
                publish,
                disabled,
                reason,
                toggle,
                window,
                cx,
            )
        };
        Some(
            div()
                .id("settings-access-publish-agent-activity")
                .debug_selector(|| "settings-access-publish-agent-activity".to_owned())
                .child(row(
                    tr("Publish agent activity"),
                    tr("Send activity to mobile notifications and Live Activities without T3 Connect."),
                    None,
                    control,
                    true,
                    cx,
                ))
                .into_any_element(),
        )
    }

    fn hold_webhooks_row(
        &self,
        environment: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.cloud.signed_in {
            return None;
        }
        let facts = self.cloud_link_facts()?;
        if !facts.tunnel_active() {
            return None;
        }
        let denial = self.connect_denial(cx);
        let can_write = Self::can_manage_relay(environment);
        let pending = self.cloud_preferences_pending.is_some()
            || self.cloud_environment_link_pending.is_some()
            || self.cloud_link_pending();
        let disabled = denial.is_some() || !can_write || pending;
        let reason = denial.clone().or_else(|| {
            (!can_write)
                .then(|| tr("Your session does not have permission to manage T3 Connect access."))
        });
        let view = cx.entity();
        let toggle: Toggle = Rc::new({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| this.toggle_hold_webhooks(cx));
            }
        });
        let control = self.cloud_switch_control(
            "settings-access-hold-webhooks-switch",
            facts.hold_webhooks_while_offline,
            disabled,
            reason,
            toggle,
            window,
            cx,
        );
        Some(
            div()
                .id("settings-access-hold-webhooks")
                .debug_selector(|| "settings-access-hold-webhooks".to_owned())
                .child(row(
                    tr("Hold webhooks while offline"),
                    tr("Keep webhook requests for up to 24 hours while this environment is offline, then deliver them. Off: T3 Connect only forwards requests and stores nothing."),
                    None,
                    control,
                    true,
                    cx,
                ))
                .into_any_element(),
        )
    }

    fn approval_row(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self
            .cloud_link_facts()
            .is_some_and(CloudLinkFacts::tunnel_active)
        {
            return None;
        }
        let control = self.devices.read(cx).approval_control()?;
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let required = control.required;
        let enabled = control.disabled_reason.is_none() && !control.saving;
        let on_toggle: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| {
                    if !this
                        .cloud_link_facts()
                        .is_some_and(CloudLinkFacts::tunnel_active)
                    {
                        return;
                    }
                    this.devices.update(cx, |devices, cx| {
                        devices.set_approval_required(!required, cx)
                    });
                });
            }
        });
        let control_el = div()
            .id("settings-access-approval-switch")
            .debug_selector(|| "settings-access-approval-switch".to_owned())
            .when(!enabled, |control| control.opacity(0.55))
            .child(switch(
                "settings-access-approval-toggle",
                required,
                on_toggle,
                window,
                cx,
            ))
            .into_any_element();
        let mut container = v_flex().child(row(
            tr("Require approval for new devices"),
            tr("Devices that sign in to your T3 Connect account wait until someone already connected here approves them."),
            None,
            control_el,
            true,
            cx,
        ));
        if control.saving {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("Saving…")),
            );
        }
        if let Some(reason) = control.disabled_reason {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(reason),
            );
        }
        if let Some(error) = control.error {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .debug_selector(|| "settings-access-approval-error".to_owned())
                    .child(problem(error, cx)),
            );
        }
        Some(
            div()
                .id("settings-access-approval")
                .debug_selector(|| "settings-access-approval".to_owned())
                .child(container)
                .into_any_element(),
        )
    }

    fn preview_tunnel_block(
        &self,
        environment: &Environment,
        facts: &ConfigFacts,
    ) -> Option<String> {
        if let Some(policy) = &facts.managed_policy
            && (policy.preview_tunnel_disabled() || policy.locks("enablePreviewTunnel"))
        {
            return Some(policy.managed_message());
        }
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return Some(tr(
                "Your session does not have permission to manage access.",
            ));
        }
        self.environment_pending
            .values()
            .any(|pending| {
                pending.environment == environment.id
                    && matches!(pending.action, EnvironmentAction::PreviewTunnel(_))
            })
            .then(|| tr("Saving…"))
    }

    fn toggle_preview_tunnel(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let facts = self.devices.read(cx).config_facts();
        let Some(enabled) = facts.preview_tunnel else {
            return;
        };
        if self.preview_tunnel_block(&environment, &facts).is_some() {
            return;
        }
        let token = settings_access::next_token();
        let sent = self.sender_for(&environment.id).is_some_and(|sender| {
            sender
                .try_send(Action::Call {
                    token,
                    call: Call::UpdateSettings,
                    payload: json!({"patch": {"enablePreviewTunnel": !enabled}}),
                })
                .is_ok()
        });
        if sent {
            self.environment_pending.insert(
                token,
                PendingEnvironmentAction {
                    environment: environment.id,
                    generation: self.generation,
                    action: EnvironmentAction::PreviewTunnel(!enabled),
                },
            );
        } else {
            self.notice(
                "Could not update the preview tunnel",
                Some("The environment's connection is unavailable.".to_owned()),
                true,
                cx,
            );
        }
        cx.notify();
    }

    fn preview_tunnel_row(
        &self,
        environment: &Environment,
        facts: &ConfigFacts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let configured = facts.preview_tunnel?;
        let policy_disabled = facts
            .managed_policy
            .as_ref()
            .is_some_and(|policy| policy.preview_tunnel_disabled());
        let blocked = self.preview_tunnel_block(environment, facts);
        let view = cx.entity();
        let toggle: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
            view.update(cx, |this, cx| this.toggle_preview_tunnel(cx));
        });
        let control = div()
            .id("settings-access-preview-tunnel")
            .debug_selector(|| "settings-access-preview-tunnel".to_owned())
            .when_some(blocked, |control, reason| {
                control.opacity(0.55).tooltip(tooltip(reason))
            })
            .child(switch(
                "settings-access-preview-tunnel-toggle",
                configured && !policy_disabled,
                toggle,
                window,
                cx,
            ))
            .into_any_element();
        Some(row(
            tr("Preview tunnel"),
            tr("Lets other devices open this machine's local servers: browser tabs loaded on the device, Open on this device, and port forwarding. Off: browser tabs stream from this machine."),
            None,
            control,
            true,
            cx,
        ).into_any_element())
    }

    fn scope_summary(&self, key: String, scopes: &[String], cx: &mut Context<Self>) -> AnyElement {
        if scopes.is_empty() {
            return div()
                .child(settings_access::scope_count_label(scopes))
                .into_any_element();
        }
        let view = cx.entity();
        let open = self.scopes_open.as_ref() == Some(&key);
        let trigger_id = format!("settings-access-scopes-{key}");
        let trigger = xs_button(
            SharedString::from(trigger_id.clone()),
            Variant::GhostMuted,
            true,
            cx,
        )
        .debug_selector(move || trigger_id.clone())
        .child(settings_access::scope_count_label(scopes));
        let labels: Vec<String> = scopes
            .iter()
            .map(|scope| {
                settings_access::SCOPE_OPTIONS
                    .iter()
                    .find_map(|(id, label)| (*id == scope).then_some(*label))
                    .unwrap_or(scope)
                    .to_owned()
            })
            .collect();
        Popover::new(SharedString::from(format!(
            "settings-access-scope-list-{key}"
        )))
        .anchor(Anchor::TopLeft)
        .open(open)
        .p_0()
        .appearance(false)
        .on_open_change(move |opened, _, cx| {
            view.update(cx, |this, cx| {
                if *opened {
                    this.scopes_open = Some(key.clone());
                } else if this.scopes_open.as_ref() == Some(&key) {
                    this.scopes_open = None;
                }
                cx.notify();
            });
        })
        .trigger(PopTrigger::new(trigger.into_any_element()))
        .content(move |_, _, cx| {
            popup_shell(cx).child(
                v_flex()
                    .id("settings-access-scope-list")
                    .debug_selector(|| "settings-access-scope-list".to_owned())
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .children(labels.iter().cloned().map(|label| div().child(label))),
            )
        })
        .into_any_element()
    }

    fn pairing_link_row(
        &self,
        link: &PairingLink,
        can_write: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let now = crate::auth::now_ms() as i64;
        let expires = settings_access::expires_label(&link.expires_at, now);
        let created_at = Some(link.created_at.as_str());
        let created = crate::usage::parse_timestamp(&link.created_at).map(|_| {
            format!(
                "Created {}",
                crate::settings_scheduled_tasks::relative_label(created_at, now)
            )
        });
        let details = created
            .into_iter()
            .chain([expires])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let scopes = self.scope_summary(format!("link-{}", link.id), &link.scopes, cx);
        let view = cx.entity();
        let created = self.live_pairing(&link.id);
        let mut actions = h_flex().gap_2().flex_wrap().items_center();
        if created.is_some() {
            let environment = self.selected_environment(cx);
            let shareable = environment.as_ref().is_some_and(|environment| {
                self.endpoint_inventory(environment, cx)
                    .all
                    .iter()
                    .any(|endpoint| endpoint.qr_shareable())
            });
            let share_id = format!("settings-access-share-link-{}", link.id);
            let link_id = link.id.clone();
            actions = actions.child(
                xs_button(
                    SharedString::from(share_id.clone()),
                    Variant::Outline,
                    true,
                    cx,
                )
                .debug_selector(move || share_id.clone())
                .child(if shareable {
                    tr("Share")
                } else {
                    tr("Show code")
                })
                .on_click({
                    let view = view.clone();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.open_reveal(link_id.clone(), shareable, cx)
                        });
                    }
                }),
            );
            if shareable {
                let show_id = format!("settings-access-show-link-{}", link.id);
                let link_id = link.id.clone();
                actions = actions.child(
                    xs_button(
                        SharedString::from(show_id.clone()),
                        Variant::Outline,
                        true,
                        cx,
                    )
                    .debug_selector(move || show_id.clone())
                    .child(tr("Show code"))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.open_reveal(link_id.clone(), false, cx));
                    }),
                );
            }
        }
        if can_write {
            let revoking = self.mutation_pending(MutationTarget::Pairing(link.id.clone()));
            let revoke_id = format!("settings-access-revoke-link-{}", link.id);
            let link_id = link.id.clone();
            actions = actions.child(
                xs_button(
                    SharedString::from(revoke_id.clone()),
                    Variant::DestructiveOutline,
                    !revoking,
                    cx,
                )
                .debug_selector(move || revoke_id.clone())
                .child(if revoking {
                    tr("Revoking…")
                } else {
                    tr("Revoke")
                })
                .on_click({
                    let view = cx.entity();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.revoke_pairing_link(link_id.clone(), cx));
                    }
                }),
            );
        }
        let details = v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                div().text_sm().font_weight(FontWeight::MEDIUM).child(
                    link.label
                        .clone()
                        .unwrap_or_else(|| "Pairing link".to_owned()),
                ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().child(details))
                    .child(scopes),
            );
        let details = if created.is_some() {
            details
        } else {
            details.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("Create a new link to share from this client.")),
            )
        };
        v_flex()
            .px_4()
            .py_3()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(details)
                    .child(actions),
            )
            .into_any_element()
    }

    fn client_row(
        &self,
        session: &ClientSession,
        can_write: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let live = session.current || session.connected;
        let mut title = h_flex()
            .min_h(px(20.))
            .items_center()
            .gap_2()
            .child(
                div()
                    .size(px(8.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if live {
                        gpui::rgb(0x22c55e).into()
                    } else {
                        theme.muted_foreground.opacity(0.4)
                    }),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(settings_access::client_primary_label(session)),
            );
        if session.current {
            title = title.child(
                div()
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .px_1()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child(tr("This device")),
            );
        }
        let mut details = settings_access::client_details(&session.client);
        details.push(settings_access::session_age_label(
            session,
            crate::auth::now_ms() as i64,
        ));
        let scopes = self.scope_summary(
            format!("session-{}", session.session_id),
            &session.scopes,
            cx,
        );
        let mut actions = h_flex().gap_2().items_center();
        if can_write && !session.current {
            let revoking =
                self.mutation_pending(MutationTarget::Client(session.session_id.clone()));
            let revoke_id = format!("settings-access-revoke-client-{}", session.session_id);
            let session_id = session.session_id.clone();
            let label = settings_access::client_primary_label(session);
            actions = actions.child(
                xs_button(
                    SharedString::from(revoke_id.clone()),
                    Variant::DestructiveOutline,
                    !revoking,
                    cx,
                )
                .debug_selector(move || revoke_id.clone())
                .child(if revoking {
                    tr("Revoking…")
                } else {
                    tr("Revoke")
                })
                .on_click({
                    let view = cx.entity();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.request_revoke_client(session_id.clone(), label.clone(), cx)
                        });
                    }
                }),
            );
        }
        v_flex()
            .px_4()
            .py_3()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex().flex_1().min_w_0().gap_1().child(title).child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .items_center()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(div().child(details.join(" · ")))
                                .child(scopes),
                        ),
                    )
                    .child(actions),
            )
            .into_any_element()
    }

    fn authorized_clients(
        &self,
        environment: &Environment,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let can_read = settings_access::can_read(&environment.permission, environment.connected);
        let can_write = settings_access::can_write(&environment.permission, environment.connected);
        if !can_read && !can_write && environment.connected {
            return None;
        }
        let theme = Tokens::of(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut pairing_links = if can_read {
            self.snapshot
                .as_ref()
                .map(|snapshot| {
                    snapshot
                        .pairing_links
                        .iter()
                        .filter(|link| link.connect_device_request.is_none())
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if !can_read || self.snapshot.is_none() {
            for created in self.created.values() {
                if pairing_links
                    .iter()
                    .any(|link| link.id == created.credential.id)
                {
                    continue;
                }
                pairing_links.push(PairingLink {
                    id: created.credential.id.clone(),
                    label: created.credential.label.clone(),
                    scopes: created.scopes.clone(),
                    created_at: String::new(),
                    expires_at: created.credential.expires_at.clone(),
                    connect_device_request: None,
                });
            }
        }
        if !can_read && !can_write {
            rows.push(
                note_row(
                    "Connect to this environment to use it in another app and manage access.",
                    true,
                    cx,
                )
                .into_any_element(),
            );
        } else if !can_read {
            rows.push(
                note_row(
                    tr("This connection can create access links but cannot view authorized clients."),
                    true,
                    cx,
                )
                .into_any_element(),
            );
        } else if let Some(error) = &self.error {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .child(problem(error.clone(), cx))
                    .into_any_element(),
            );
        } else if let Some(snapshot) = &self.snapshot {
            if snapshot.is_empty() && pairing_links.is_empty() {
                rows.push(
                    note_row(tr("No pairing links or client sessions."), true, cx)
                        .into_any_element(),
                );
            }
        } else {
            rows.push(note_row(tr("Loading…"), true, cx).into_any_element());
        }
        if !pairing_links.is_empty() || self.snapshot.is_some() {
            rows.extend(
                pairing_links
                    .iter()
                    .map(|link| self.pairing_link_row(link, can_write, cx)),
            );
        }
        if let Some(snapshot) = &self.snapshot {
            if can_read {
                rows.extend(
                    snapshot
                        .client_sessions
                        .iter()
                        .map(|session| self.client_row(session, can_write, cx)),
                );
            }
        }
        if let Some(error) = &self.mutation_error {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .child(problem(error.clone(), cx))
                    .into_any_element(),
            );
        } else if let Some(notice) = &self.mutation_notice {
            rows.push(note_row(notice.clone(), true, cx).into_any_element());
        }
        let summary = self.snapshot.as_ref().filter(|_| can_read).map(|snapshot| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(snapshot.summary())
                .into_any_element()
        });
        let mut actions = h_flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .justify_end()
            .children(summary);
        let view = cx.entity();
        actions = actions.child(
            xs_button("settings-access-use-mcp", Variant::Outline, true, cx)
                .debug_selector(|| "settings-access-use-mcp".to_owned())
                .child(tr("Use in another app (MCP)"))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.open_mcp_wizard(cx));
                }),
        );
        if can_write {
            let creating = self.mutation_pending(MutationTarget::Create);
            actions = actions.child(
                xs_button(
                    "settings-access-create-link",
                    Variant::Primary,
                    !creating,
                    cx,
                )
                .debug_selector(|| "settings-access-create-link".to_owned())
                .child(if creating {
                    tr("Creating…")
                } else {
                    tr("Create link")
                })
                .on_click({
                    let view = cx.entity();
                    move |_, window, cx| {
                        view.update(cx, |this, cx| this.open_create_dialog(window, cx));
                    }
                }),
            );
            let revoking = self.mutation_pending(MutationTarget::Others);
            actions = actions.child(
                xs_button(
                    "settings-access-revoke-others",
                    Variant::DestructiveOutline,
                    self.can_revoke_others() && !revoking,
                    cx,
                )
                .debug_selector(|| "settings-access-revoke-others".to_owned())
                .child(if revoking {
                    tr("Revoking…")
                } else {
                    tr("Revoke others")
                })
                .on_click({
                    let view = cx.entity();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.request_revoke_others(cx));
                    }
                }),
            );
        }
        Some(
            section_with_action(
                tr("Authorized clients"),
                Some(actions.into_any_element()),
                group(rows, cx),
            )
            .id("settings-access-authorized")
            .debug_selector(|| "settings-access-authorized".to_owned())
            .into_any_element(),
        )
    }
}

impl Render for AccessPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::settings::sync_placeholder(&self.search, "Search environments", window, cx);
        let candidates = self.candidates(cx);
        let selected = self.selected_environment(cx);
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(selected) = selected.as_ref() {
            if candidates.len() > 1 {
                let theme = Tokens::of(cx);
                children.push(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .px_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(div().flex_shrink_0().child(tr("Showing access for")))
                        .child(
                            div()
                                .debug_selector(|| "settings-access-environment".to_owned())
                                .child(self.environment_picker(&candidates, selected, window, cx)),
                        )
                        .into_any_element(),
                );
            }
            children.push(self.environment_section(selected, window, cx));
            children.extend(self.authorized_clients(selected, cx));
            if settings_access::can_read(&selected.permission, selected.connected) {
                children.push(self.devices.clone().into_any_element());
            }
        }
        v_flex().gap(px(24.)).children(children)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement, SessionGrants};
    use crate::projects::MachineKind;
    use crate::settings_labs::ScopeData;

    fn environment(id: &str, connected: bool, permission: PermissionState) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: false,
            permission,
        }
    }

    fn scope_data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn access_permission() -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::AccessRead.as_str().to_owned(),
            ScopeRequirement::AccessWrite.as_str().to_owned(),
        ]))
    }

    fn full_permission() -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            settings_access::SCOPE_OPTIONS
                .iter()
                .map(|(scope, _)| (*scope).to_owned())
                .collect(),
        ))
    }

    fn read_only_permission() -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            settings_access::SCOPE_OPTIONS
                .iter()
                .map(|(scope, _)| *scope)
                .filter(|scope| *scope != "access:write")
                .map(str::to_owned)
                .collect(),
        ))
    }

    struct AccessHost {
        panel: Entity<AccessPanel>,
    }

    impl Render for AccessHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let panel = self.panel.clone().into_any_element();
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div().size_full().child(panel).children(overlay)
        }
    }

    fn open_panel(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<AccessPanel>,
        Entity<ScopeBar>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let mut scope = None;
        let mut panel = None;
        let (_host, mut cx) = cx.add_window_view(|window, cx| {
            let bar = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar
            });
            scope = Some(bar.clone());
            let access = cx.new(|cx| AccessPanel::new(actions, bar, window, cx));
            panel = Some(access.clone());
            AccessHost { panel: access }
        });
        let panel = panel.expect("access panel");
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        (panel, scope.expect("scope"), calls, cx)
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call) {
        let (token, call, _) = next_action(calls);
        (token, call)
    }

    fn next_mutation(calls: &async_channel::Receiver<Action>) -> (u64, AccessMutation) {
        while let Ok(action) = calls.try_recv() {
            if let Action::AccessMutation { token, mutation } = action {
                return (token, mutation);
            }
        }
        panic!("no access mutation");
    }

    fn has_mutation(calls: &async_channel::Receiver<Action>) -> bool {
        let mut found = false;
        while let Ok(action) = calls.try_recv() {
            found |= matches!(action, Action::AccessMutation { .. });
        }
        found
    }

    fn inject_pairing(panel: &Entity<AccessPanel>, id: &str, cx: &mut gpui::VisualTestContext) {
        let credential = PairingCredential {
            id: id.to_owned(),
            credential: "FIXTURE-CODE".to_owned(),
            label: Some("Fixture".to_owned()),
            expires_at: "2099-01-01T00:00:00.000Z".to_owned(),
            access: None,
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.created.insert(
                    id.to_owned(),
                    CreatedPairing {
                        credential,
                        scopes: Vec::new(),
                    },
                );
                cx.notify();
            });
        });
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked_with_frame();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked_with_frame();
    }

    fn snapshot(label: &str) -> serde_json::Value {
        json!({
            "version": 1,
            "revision": 1,
            "type": "snapshot",
            "payload": {
                "pairingLinks": [],
                "clientSessions": [{
                    "sessionId": label,
                    "subject": label,
                    "scopes": ["access:read"],
                    "permissions": ["access:read"],
                    "method": "bearer-access-token",
                    "client": {"deviceType": "desktop", "label": label},
                    "issuedAt": "2026-01-01T00:00:00.000Z",
                    "expiresAt": "2026-01-02T00:00:00.000Z",
                    "lastConnectedAt": null,
                    "connected": true,
                    "current": true
                }]
            }
        })
    }

    #[gpui::test]
    fn renders_the_picker_permissions_and_authorized_clients(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment("offline", false, PermissionState::Unknown),
            ]),
        );
        let (token, _) = next_call(&calls);
        let mut event = snapshot("This Mac");
        event["payload"]["pairingLinks"] = json!([{
            "id": "fixture-link",
            "label": "Fixture link",
            "scopes": ["access:read"],
            "createdAt": "2026-01-01T00:00:00.000Z",
            "expiresAt": "2099-01-01T00:00:00.000Z",
        }]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Progress(event), cx);
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-access-environment").is_some());
        assert!(cx.debug_bounds("settings-access-permissions").is_some());
        assert!(cx.debug_bounds("settings-access-authorized").is_some());

        let point = cx
            .debug_bounds("settings-access-permissions")
            .unwrap()
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        assert!(cx.update(|_, cx| panel.read(cx).permissions_open));
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds("settings-access-scopes-link-fixture-link")
                .is_some()
        );
        let scopes = cx
            .debug_bounds("settings-access-scopes-session-This Mac")
            .unwrap()
            .center();
        cx.simulate_click(scopes, gpui::Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("settings-access-scope-list").is_some());
    }

    #[gpui::test]
    fn renders_connect_devices_and_loads_their_approval_setting(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (token, _) = next_call(&calls);
        let mut event = snapshot("This Mac");
        event["payload"]["pairingLinks"] = json!([{
            "id": "connect-link",
            "subject": "t3-connect",
            "scopes": [],
            "createdAt": "2026-01-01T00:00:00.000Z",
            "expiresAt": "2026-01-02T00:00:00.000Z",
            "connectDeviceRequest": {
                "verificationCode": "ABCD-1234",
                "client": {"label": "Phone", "deviceType": "mobile"}
            }
        }]);
        event["payload"]["connectDevices"] = json!([{
            "proofKeyThumbprint": "thumb-1",
            "verificationCode": "WXYZ-5678",
            "client": {"label": "Laptop", "deviceType": "desktop", "os": "macOS"},
            "approvedAt": "2026-01-01T00:00:00.000Z"
        }]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Progress(event), cx);
            });
        });
        let (config_token, config_call) = next_call(&calls);
        assert_eq!(config_call, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    config_token,
                    crate::status::CallEvent::Done(
                        json!({"settings": {"requireConnectDeviceApproval": false}}),
                    ),
                    cx,
                );
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-access-connect-devices").is_some());
        assert!(
            cx.debug_bounds("settings-access-connect-approve-connect-link")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-connect-revoke-thumb-1")
                .is_some()
        );
    }

    #[gpui::test]
    fn linked_selection_subscribes_on_the_linked_transport(cx: &mut gpui::TestAppContext) {
        let linked = "linked-access";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment(linked, true, access_permission()),
            ]),
        );
        let (primary_token, primary_call) = next_call(&primary_calls);
        assert_eq!(primary_call, Call::SubscribeAuthAccess);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx);
            });
        });
        let (linked_token, linked_call) = next_call(&linked_calls);
        assert_eq!(linked_call, Call::SubscribeAuthAccess);
        assert_ne!(linked_token, primary_token);
        assert!(
            !primary_calls
                .try_recv()
                .is_ok_and(|action| matches!(action, Action::Call { .. })),
            "selection must not fall back to the primary transport"
        );
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn scope_loss_ends_the_stream_clears_clients_and_ignores_late_replies(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, access_permission())]),
        );
        let (token, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("one")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_some()));

        let write_only = PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::AccessWrite.as_str().to_owned(),
        ]));
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_data(
                    scope_data(vec![environment("primary", true, write_only)]),
                    cx,
                );
            });
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("revoked")),
                    cx,
                );
                assert!(panel.snapshot.is_none());
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.request.is_none() && panel.snapshot.is_none()
        }));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("stale")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_none()));
    }

    #[gpui::test]
    fn stale_replies_from_the_previous_environment_are_ignored(cx: &mut gpui::TestAppContext) {
        let linked = "linked-stale";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment(linked, true, access_permission()),
            ]),
        );
        let (old_token, _) = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (new_token, _) = next_call(&linked_calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    old_token,
                    crate::status::CallEvent::Progress(snapshot("old")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_none()));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    new_token,
                    crate::status::CallEvent::Progress(snapshot("new")),
                    cx,
                );
            });
        });
        let label = cx.update(|_, cx| {
            panel
                .read(cx)
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.client_sessions.first())
                .and_then(|session| session.client.label.clone())
        });
        assert_eq!(label.as_deref(), Some("new"));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn create_link_presets_payload_reveal_and_duplicate_clicks(cx: &mut gpui::TestAppContext) {
        let linked = "linked-create";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let mut linked_environment = environment(linked, true, full_permission());
        linked_environment.display_url = "https://fixture.example".to_owned();
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                linked_environment,
            ]),
        );
        let _ = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (stream, _) = next_call(&linked_calls);
        draw(cx);
        click(cx, "settings-access-create-link");
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).create_dialog.is_some()));

        let input = cx.update(|_, cx| {
            panel
                .read(cx)
                .create_dialog
                .as_ref()
                .expect("create dialog")
                .label
                .clone()
        });
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.set_value("Fixture iPad".to_owned(), window, cx)
            });
        });
        click(cx, "settings-access-preset-read-only");
        assert!(cx.update(|_, cx| {
            panel.read(cx).create_dialog.as_ref().is_some_and(|dialog| {
                dialog.scopes
                    == settings_access::READ_ONLY_SCOPES
                        .iter()
                        .map(|scope| (*scope).to_owned())
                        .collect::<Vec<_>>()
            })
        }));
        click(cx, "settings-access-scope-terminal:operate");
        assert!(cx.update(|_, cx| {
            panel.read(cx).create_dialog.as_ref().is_some_and(|dialog| {
                dialog
                    .scopes
                    .iter()
                    .any(|scope| scope == "terminal:operate")
                    && dialog.scopes.iter().any(|scope| scope == "terminal:read")
            })
        }));
        click(cx, "settings-access-scope-terminal:read");
        assert!(cx.update(|_, cx| {
            panel.read(cx).create_dialog.as_ref().is_some_and(|dialog| {
                !dialog
                    .scopes
                    .iter()
                    .any(|scope| scope == "terminal:operate")
                    && !dialog.scopes.iter().any(|scope| scope == "terminal:read")
            })
        }));
        click(cx, "settings-access-preset-standard");
        assert!(cx.update(|_, cx| {
            panel.read(cx).create_dialog.as_ref().is_some_and(|dialog| {
                dialog.scopes
                    == settings_access::STANDARD_CLIENT_SCOPES
                        .iter()
                        .map(|scope| (*scope).to_owned())
                        .collect::<Vec<_>>()
            })
        }));
        click(cx, "settings-access-preset-read-only");
        click(cx, "settings-access-create-submit");

        let (token, mutation) = next_mutation(&linked_calls);
        assert_eq!(
            mutation,
            AccessMutation::CreatePairing {
                label: Some("Fixture iPad".to_owned()),
                scopes: settings_access::READ_ONLY_SCOPES
                    .iter()
                    .map(|scope| (*scope).to_owned())
                    .collect(),
            }
        );
        assert!(!has_mutation(&primary_calls));

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.create_pairing(cx)));
        assert!(!has_mutation(&linked_calls), "duplicate create was sent");

        let credential = PairingCredential {
            id: "fixture-link".to_owned(),
            credential: "FIXTURE-CODE".to_owned(),
            label: Some("Fixture iPad".to_owned()),
            expires_at: "2099-01-01T00:00:00.000Z".to_owned(),
            access: None,
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::PairingCreated(credential)),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.create_dialog.is_none()
                && panel.created.contains_key("fixture-link")
                && panel.reveal.as_ref().is_some_and(|reveal| {
                    reveal.is_url
                        && reveal.value == "https://fixture.example/pair#token=FIXTURE-CODE"
                })
        }));
        click(cx, "settings-access-copy-link");
        let copied = cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        });
        assert_eq!(
            copied.as_deref(),
            Some("https://fixture.example/pair#token=FIXTURE-CODE")
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.reveal = None;
                cx.notify();
            });
        });
        draw(cx);
        click(cx, "settings-access-share-link-fixture-link");
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .reveal
                .as_ref()
                .is_some_and(|reveal| reveal.is_url)
        }));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    stream,
                    crate::status::CallEvent::Progress(json!({
                        "type": "pairingLinkRemoved", "payload": {"id": "fixture-link"}
                    })),
                    cx,
                );
                assert!(panel.reveal.is_none());
                assert!(!panel.created.contains_key("fixture-link"));
            });
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn pairing_and_client_revocation_use_the_selected_environment(cx: &mut gpui::TestAppContext) {
        let linked = "linked-revoke";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let _ = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (token, _) = next_call(&linked_calls);
        let mut event = snapshot("This Mac");
        event["payload"]["pairingLinks"] = json!([{
            "id": "fixture-link",
            "label": "Fixture link",
            "scopes": ["access:read"],
            "createdAt": "2026-01-01T00:00:00.000Z",
            "expiresAt": "2099-01-01T00:00:00.000Z",
        }]);
        event["payload"]["clientSessions"]
            .as_array_mut()
            .expect("sessions")
            .push(json!({
                "sessionId": "other-session",
                "subject": "other",
                "scopes": ["access:read"],
                "permissions": ["access:read"],
                "method": "bearer-access-token",
                "client": {"deviceType": "mobile", "label": "Fixture phone"},
                "issuedAt": "2026-01-01T00:00:00.000Z",
                "expiresAt": "2099-01-01T00:00:00.000Z",
                "lastConnectedAt": null,
                "connected": true,
                "current": false
            }));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Progress(event), cx);
            });
        });
        draw(cx);
        click(cx, "settings-access-revoke-link-fixture-link");
        let (_, mutation) = next_mutation(&linked_calls);
        assert_eq!(
            mutation,
            AccessMutation::RevokePairingLink {
                id: "fixture-link".to_owned()
            }
        );
        assert!(!has_mutation(&primary_calls));

        click(cx, "settings-access-revoke-client-other-session");
        assert!(cx.update(|_, cx| {
            matches!(
                panel.read(cx).confirm,
                Some(AccessConfirm::RevokeClient { .. })
            )
        }));
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.confirm_current(cx)));
        let (_, mutation) = next_mutation(&linked_calls);
        assert_eq!(
            mutation,
            AccessMutation::RevokeClient {
                session_id: "other-session".to_owned()
            }
        );

        click(cx, "settings-access-revoke-others");
        assert!(cx.update(|_, cx| {
            matches!(panel.read(cx).confirm, Some(AccessConfirm::RevokeOthers))
        }));
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.confirm_current(cx)));
        let (_, mutation) = next_mutation(&linked_calls);
        assert_eq!(mutation, AccessMutation::RevokeOtherClients);
        assert!(!has_mutation(&primary_calls));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn scope_loss_discards_pending_and_cached_pairing_credentials(cx: &mut gpui::TestAppContext) {
        let (panel, scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let _ = next_call(&calls);
        draw(cx);
        click(cx, "settings-access-create-link");
        draw(cx);
        click(cx, "settings-access-create-submit");
        let (token, _) = next_mutation(&calls);
        let credential = PairingCredential {
            id: "fixture-link".to_owned(),
            credential: "FIXTURE-CODE".to_owned(),
            label: None,
            expires_at: "2099-01-01T00:00:00.000Z".to_owned(),
            access: None,
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::PairingCreated(credential.clone())),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).created.contains_key("fixture-link")));

        let reduced = PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::AccessRead.as_str().to_owned(),
            ScopeRequirement::AccessWrite.as_str().to_owned(),
        ]));
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_data(scope_data(vec![environment("primary", true, reduced)]), cx);
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.created.is_empty() && panel.reveal.is_none() && panel.pending_mutations.is_empty()
        }));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::PairingCreated(credential)),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).created.is_empty()));
    }

    #[gpui::test]
    fn stale_mutation_reply_after_environment_switch_is_ignored(cx: &mut gpui::TestAppContext) {
        let linked = "linked-stale-mutation";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let _ = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let _ = next_call(&linked_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.start_mutation(AccessMutation::RevokeOtherClients, cx);
            });
        });
        let (token, _) = next_mutation(&linked_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment("primary".to_owned(), cx);
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::OtherClientsRevoked(2)),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.mutation_notice.is_none() && panel.pending_mutations.is_empty()
        }));
        assert!(!has_mutation(&primary_calls));
        crate::environments::set_sender_for_test(linked, None);
    }

    fn config_payload(
        managed: bool,
        environment_name: bool,
        environment_icon: bool,
        approval: bool,
    ) -> serde_json::Value {
        let mut config = json!({
            "settings": {"requireConnectDeviceApproval": approval},
            "environment": {
                "label": "Fixture",
                "platform": {"machine": "desktop"},
                "capabilities": {
                    "environmentName": environment_name,
                    "environmentIcon": environment_icon,
                }
            }
        });
        if managed {
            config["managedPolicy"] = json!({
                "organization": "Example Org",
                "supportUrl": "https://example.com/help",
                "lockedSettings": [],
            });
        }
        config
    }

    fn next_rpc(calls: &async_channel::Receiver<Action>) -> (u64, Call, serde_json::Value) {
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call,
                payload,
            } = action
            {
                return (token, call, payload);
            }
        }
        panic!("no RPC call");
    }

    fn next_action(calls: &async_channel::Receiver<Action>) -> (u64, Call, serde_json::Value) {
        loop {
            let action = next_rpc(calls);
            if action.1 != Call::CloudLinkState {
                return action;
            }
        }
    }

    fn prime_config(
        panel: &Entity<AccessPanel>,
        calls: &async_channel::Receiver<Action>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        config: serde_json::Value,
    ) {
        let mut event = snapshot("This Mac");
        event["payload"]["connectDevices"] = json!([]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Progress(event), cx);
            });
        });
        let (config_token, call, _) = next_action(calls);
        assert_eq!(call, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(config_token, crate::status::CallEvent::Done(config), cx);
            });
        });
        draw(cx);
    }

    #[gpui::test]
    fn more_actions_show_the_managed_notice_and_pin_the_real_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (token, call, _) = next_action(&calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_primary_environment_id("primary-real".to_owned(), cx)
            });
        });
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(true, true, true, false),
        );
        assert!(cx.debug_bounds("settings-access-managed-notice").is_some());
        assert!(cx.debug_bounds("settings-access-managed-help").is_some());

        click(cx, "settings-access-actions");
        assert!(cx.debug_bounds("settings-access-menu-pin").is_some());
        click(cx, "settings-access-menu-pin");
        assert!(environment_prefs::load().pinned("primary-real"));
        draw(cx);
        click(cx, "settings-access-actions");
        click(cx, "settings-access-menu-pin");
        assert!(!environment_prefs::load().pinned("primary-real"));
    }

    #[gpui::test]
    fn icon_choice_uses_the_selected_environment_and_rolls_back(cx: &mut gpui::TestAppContext) {
        let linked = "linked-icon";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let mut state =
            crate::environment_state::EnvState::new(linked.to_owned(), "Linked Icon".to_owned());
        state.machine = MachineKind::Desktop;
        state.detected_machine = Some(MachineKind::Desktop);
        environment_state::put(state);
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let _ = next_action(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (token, call, _) = next_action(&linked_calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        prime_config(
            &panel,
            &linked_calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        click(cx, "settings-access-actions");
        click(cx, "settings-access-menu-icon");
        assert!(
            cx.debug_bounds("settings-access-icon-linked-icon-laptop")
                .is_some()
        );
        click(cx, "settings-access-icon-linked-icon-laptop");
        let (icon_token, call, payload) = next_action(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(payload, json!({"patch": {"environmentIcon": "laptop"}}));
        assert_eq!(
            environment_state::get(linked).map(|state| state.machine),
            Some(MachineKind::Laptop)
        );
        assert!(!primary_calls.try_recv().is_ok_and(|action| matches!(
            action,
            Action::Call {
                call: Call::UpdateSettings,
                ..
            }
        )));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    icon_token,
                    crate::status::CallEvent::Failed("denied".to_owned()),
                    cx,
                );
            });
        });
        assert_eq!(
            environment_state::get(linked).map(|state| state.machine),
            Some(MachineKind::Desktop)
        );
        crate::environments::set_sender_for_test(linked, None);
        environment_state::remove(linked);
    }

    #[gpui::test]
    fn rename_dispatches_the_selected_environment_and_closes_on_success(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-rename";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let _ = next_action(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (token, call, _) = next_action(&linked_calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        prime_config(
            &panel,
            &linked_calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        click(cx, "settings-access-actions");
        click(cx, "settings-access-menu-rename");
        assert!(cx.debug_bounds("settings-access-rename-name").is_some());
        cx.simulate_keystrokes("cmd-a r e n a m e d");
        cx.run_until_parked();
        click(cx, "settings-access-rename-save");
        let (rename_token, call, payload) = next_action(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(payload, json!({"patch": {"environmentName": "renamed"}}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    rename_token,
                    crate::status::CallEvent::Done(json!({"environmentName": "renamed"})),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).rename.is_none()));
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .label_overrides
                .get(linked)
                .is_some_and(|label| label == "renamed")
        }));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn rename_failure_keeps_the_dialog_and_its_error(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        click(cx, "settings-access-actions");
        click(cx, "settings-access-menu-rename");
        cx.simulate_keystrokes("cmd-a f a i l");
        cx.run_until_parked();
        click(cx, "settings-access-rename-save");
        let (rename_token, _, _) = next_action(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    rename_token,
                    crate::status::CallEvent::Failed("denied".to_owned()),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .rename
                .as_ref()
                .is_some_and(|rename| rename.error.as_deref() == Some("denied"))
        }));
    }

    #[gpui::test]
    fn approval_switch_distinguishes_saving_failure_and_success(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (cloud_token, cloud_call, _) = next_rpc(&calls);
        assert_eq!(cloud_call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        assert!(cx.debug_bounds("settings-access-approval").is_none());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    cloud_token,
                    crate::status::CallEvent::Done(json!({
                        "linked": true,
                        "managedTunnelActive": true,
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-access-approval").is_some());
        click(cx, "settings-access-approval-switch");
        let (approval_token, call, payload) = next_action(&calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"requireConnectDeviceApproval": true}})
        );
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .devices
                .read(cx)
                .approval_control()
                .is_some_and(|control| control.saving)
        }));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    approval_token,
                    crate::status::CallEvent::Failed("denied".to_owned()),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-access-approval-error").is_some());
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .devices
                .read(cx)
                .approval_control()
                .is_some_and(|control| !control.required && !control.saving)
        }));

        click(cx, "settings-access-approval-switch");
        let (approval_token, _, _) = next_action(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    approval_token,
                    crate::status::CallEvent::Done(json!({"requireConnectDeviceApproval": true})),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-access-approval-error").is_none());
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .devices
                .read(cx)
                .approval_control()
                .is_some_and(|control| control.required && !control.saving)
        }));
    }

    #[gpui::test]
    fn linked_approval_uses_its_own_tunnel_state_and_sender(cx: &mut gpui::TestAppContext) {
        let linked = "linked-tunnel-approval";
        let (actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(actions));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let (primary_cloud, call, _) = next_rpc(&primary_calls);
        assert_eq!(call, Call::CloudLinkState);
        let _ = next_action(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (linked_cloud, call, _) = next_rpc(&linked_calls);
        assert_eq!(call, Call::CloudLinkState);
        let (stream, call, _) = next_action(&linked_calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        prime_config(
            &panel,
            &linked_calls,
            cx,
            stream,
            config_payload(false, true, true, false),
        );
        let managed = json!({"linked": true, "managedTunnelActive": true});
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    primary_cloud,
                    crate::status::CallEvent::Done(managed.clone()),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-access-approval").is_none());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(linked_cloud, crate::status::CallEvent::Done(managed), cx)
            });
        });
        draw(cx);
        click(cx, "settings-access-approval-switch");
        let (_, call, payload) = next_action(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"requireConnectDeviceApproval": true}})
        );
        while let Ok(action) = primary_calls.try_recv() {
            assert!(!matches!(
                action,
                Action::Call {
                    call: Call::UpdateSettings,
                    ..
                }
            ));
        }
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn preview_tunnel_writes_only_the_selected_environment_and_respects_policy(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-preview-tunnel";
        let (sender, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(sender));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let (primary_stream, _, _) = next_action(&primary_calls);
        prime_config(
            &panel,
            &primary_calls,
            cx,
            primary_stream,
            config_payload(false, true, true, false),
        );
        assert!(cx.debug_bounds("settings-access-preview-tunnel").is_none());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (stream, _, _) = next_action(&linked_calls);
        let mut config = config_payload(false, true, true, false);
        config["environment"]["capabilities"]["previewTunnelSetting"] = json!(true);
        config["settings"]["enablePreviewTunnel"] = json!(true);
        prime_config(&panel, &linked_calls, cx, stream, config.clone());
        click(cx, "settings-access-preview-tunnel");
        let (token, call, payload) = next_action(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(payload, json!({"patch": {"enablePreviewTunnel": false}}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Done(json!({"enablePreviewTunnel": false})),
                    cx,
                )
            });
        });
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .devices
                .read(cx)
                .config_facts()
                .preview_tunnel),
            Some(false)
        );
        while let Ok(action) = primary_calls.try_recv() {
            assert!(!matches!(
                action,
                Action::Call {
                    call: Call::UpdateSettings,
                    ..
                }
            ));
        }

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment("primary".to_owned(), cx)
            });
        });
        let (stream, _, _) = next_action(&primary_calls);
        config["managedPolicy"] =
            json!({"organization": "Fixture", "limits": {"previewTunnel": false}});
        prime_config(&panel, &primary_calls, cx, stream, config);
        click(cx, "settings-access-preview-tunnel");
        assert!(primary_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn mcp_url_row_copies_the_primary_agent_url(cx: &mut gpui::TestAppContext) {
        assert_eq!(
            local_mcp_url("http://127.0.0.1:3773").as_deref(),
            Some("http://127.0.0.1:3773/mcp")
        );
        assert_eq!(
            local_mcp_url("https://example.com/base").as_deref(),
            Some("https://example.com/mcp")
        );
        assert!(local_mcp_url("http://192.168.1.2:3773").is_none());
        assert_eq!(
            local_mcp_url("http://[::1]:3773").as_deref(),
            Some("http://[::1]:3773/mcp")
        );
        assert!(local_mcp_url("https://user@example.com").is_none());
        let mut primary = environment("primary", true, full_permission());
        primary.display_url = "http://127.0.0.1:3773".to_owned();
        let (panel, scope, calls, ref mut cx) = open_panel(cx, scope_data(vec![primary.clone()]));
        let (cloud_token, cloud_call, _) = next_rpc(&calls);
        assert_eq!(cloud_call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        assert!(cx.debug_bounds("settings-access-mcp-url").is_some());
        click(cx, "settings-access-mcp-copy");
        let copied = cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        });
        assert_eq!(copied.as_deref(), Some("http://127.0.0.1:3773/mcp"));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    cloud_token,
                    crate::status::CallEvent::Done(json!({
                        "linked": true,
                        "managedTunnelActive": true,
                        "tunnelHostname": "tunnel.example.test",
                        "reachability": {"status": "reachable"}
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "settings-access-mcp-copy");
        let copied = cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        });
        assert_eq!(copied.as_deref(), Some("https://tunnel.example.test/mcp"));

        primary.permission = access_permission();
        cx.update(|_, cx| {
            scope.update(cx, |bar, cx| bar.set_data(scope_data(vec![primary]), cx));
        });
        draw(cx);
        click(cx, "settings-access-mcp-copy");
        let copied = cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        });
        assert_eq!(copied.as_deref(), Some("http://127.0.0.1:3773/mcp"));
        assert!(cx.debug_bounds("settings-access-approval").is_none());
    }

    #[gpui::test]
    fn advertised_endpoints_expand_and_share_stay_on_the_selected_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-endpoints";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        environment_prefs::set_default_advertised_endpoint(linked, None);
        environment_prefs::set_default_advertised_endpoint("primary-endpoints-real", None);
        let mut primary = environment("primary", true, full_permission());
        primary.display_url = "http://127.0.0.1:3773".to_owned();
        let mut linked_environment = environment(linked, true, full_permission());
        linked_environment.display_url = "https://linked.example".to_owned();
        let (panel, _scope, primary_calls, ref mut cx) =
            open_panel(cx, scope_data(vec![primary, linked_environment]));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_primary_environment_id("primary-endpoints-real".to_owned(), cx)
            });
        });
        let (primary_stream, call, _) = next_action(&primary_calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        let mut primary_config = config_payload(false, true, true, false);
        primary_config["directEndpoints"] = json!([
            {"kind": "lan", "httpBaseUrl": "http://10.0.0.2:3773/"}
        ]);
        prime_config(
            &panel,
            &primary_calls,
            cx,
            primary_stream,
            primary_config.clone(),
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (linked_stream, call, _) = next_action(&linked_calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        let mut linked_config = config_payload(false, true, true, false);
        linked_config["directEndpoints"] = json!([
            {"kind": "lan", "httpBaseUrl": "http://192.168.1.42:3773/"},
            {"kind": "tailnet", "httpBaseUrl": "http://100.84.12.7:3773/"}
        ]);
        prime_config(&panel, &linked_calls, cx, linked_stream, linked_config);
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .devices
                    .read(cx)
                    .config_facts()
                    .direct_endpoints
                    .len()
            }),
            2
        );
        assert!(cx.debug_bounds("settings-access-endpoints").is_some());
        assert!(
            cx.debug_bounds("settings-access-endpoints-toggle")
                .is_some()
        );
        click(cx, "settings-access-endpoints-toggle");
        assert!(
            cx.debug_bounds("settings-access-endpoint-default-0")
                .is_some()
        );
        click(cx, "settings-access-endpoint-default-2");
        assert_eq!(
            environment_prefs::load().default_advertised_endpoint(linked),
            Some("tailscale:ip:http")
        );
        assert_eq!(
            environment_prefs::load().default_advertised_endpoint("primary-endpoints-real"),
            None
        );

        inject_pairing(&panel, "linked-fixture", cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_reveal("linked-fixture".to_owned(), true, cx)
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| {
            panel.read(cx).reveal.as_ref().is_some_and(|reveal| {
                reveal.is_url && reveal.value == "http://100.84.12.7:3773/pair#token=FIXTURE-CODE"
            })
        }));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment("primary".to_owned(), cx)
            });
        });
        let (primary_stream, call, _) = next_action(&primary_calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        prime_config(&panel, &primary_calls, cx, primary_stream, primary_config);
        inject_pairing(&panel, "primary-fixture", cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_reveal("primary-fixture".to_owned(), true, cx)
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| {
            panel.read(cx).reveal.as_ref().is_some_and(|reveal| {
                reveal.is_url && reveal.value == "http://10.0.0.2:3773/pair#token=FIXTURE-CODE"
            })
        }));
        environment_prefs::set_default_advertised_endpoint(linked, None);
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn share_selector_keeps_ipv4_and_ipv6_loopback_code_only(cx: &mut gpui::TestAppContext) {
        for base in ["http://127.0.0.1:3773", "http://[::1]:3773"] {
            let mut primary = environment("primary", true, full_permission());
            primary.display_url = base.to_owned();
            let (panel, _scope, calls, ref mut visual) = open_panel(cx, scope_data(vec![primary]));
            let (stream, call, _) = next_action(&calls);
            assert_eq!(call, Call::SubscribeAuthAccess);
            let mut config = config_payload(false, true, true, false);
            config["directEndpoints"] = json!([
                {"kind": "lan", "httpBaseUrl": "http://192.168.1.42:3773/"}
            ]);
            prime_config(&panel, &calls, visual, stream, config);
            inject_pairing(&panel, "fixture", visual);
            visual.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.open_reveal("fixture".to_owned(), true, cx)
                });
            });
            draw(visual);
            assert!(visual.update(|_, cx| {
                panel.read(cx).reveal.as_ref().is_some_and(|reveal| {
                    reveal.is_url
                        && reveal.value == "http://192.168.1.42:3773/pair#token=FIXTURE-CODE"
                })
            }));

            visual.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.select_reveal_endpoint("fixture", "desktop-loopback:3773".to_owned(), cx)
                });
            });
            draw(visual);
            assert!(visual.update(|_, cx| {
                panel
                    .read(cx)
                    .reveal
                    .as_ref()
                    .is_some_and(|reveal| !reveal.is_url && reveal.value == "FIXTURE-CODE")
            }));
            assert!(visual.debug_bounds("settings-access-copy-link").is_none());
            assert!(visual.debug_bounds("settings-access-copy-code").is_some());

            visual.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.select_reveal_endpoint(
                        "fixture",
                        "server-direct-lan:http://192.168.1.42:3773/".to_owned(),
                        cx,
                    )
                });
            });
            draw(visual);
            assert!(visual.update(|_, cx| {
                panel.read(cx).reveal.as_ref().is_some_and(|reveal| {
                    reveal.is_url
                        && reveal.value == "http://192.168.1.42:3773/pair#token=FIXTURE-CODE"
                })
            }));
        }
    }

    #[gpui::test]
    fn advertised_endpoints_show_offline_and_read_only_states(cx: &mut gpui::TestAppContext) {
        let (panel, scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment("offline", false, PermissionState::Unknown),
            ]),
        );
        let _ = next_action(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment("offline".to_owned(), cx)
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-endpoints-offline")
                .is_some()
        );

        let mut primary = environment("primary", true, read_only_permission());
        primary.display_url = "http://127.0.0.1:3773".to_owned();
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_data(scope_data(vec![primary]), cx)
            });
        });
        let (stream, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            stream,
            config_payload(false, true, true, false),
        );
        assert!(
            cx.debug_bounds("settings-access-endpoints-readonly")
                .is_some()
        );
        assert!(cx.debug_bounds("settings-access-create-link").is_none());
    }

    fn permission_with(scopes: &[&str]) -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        ))
    }

    fn set_cloud_signed_in(
        panel: &Entity<AccessPanel>,
        cx: &mut gpui::VisualTestContext,
        signed_in: bool,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.cloud.signed_in = signed_in;
                panel.cloud.signing_in = false;
                cx.notify();
            });
        });
    }

    fn load_cloud(
        panel: &Entity<AccessPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        value: serde_json::Value,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Done(value), cx);
            });
        });
        draw(cx);
    }

    #[gpui::test]
    fn publish_activity_and_hold_webhooks_write_preferences(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        set_cloud_signed_in(&panel, cx, true);
        load_cloud(
            &panel,
            cx,
            cloud_token,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": true,
                "holdWebhooksWhileOffline": true,
                "linkableHere": true,
            }),
        );
        assert!(
            cx.debug_bounds("settings-access-publish-agent-activity")
                .is_some()
        );
        assert!(cx.debug_bounds("settings-access-hold-webhooks").is_some());
        assert_eq!(
            cx.update(|_, cx| {
                let panel = panel.read(cx);
                let facts = panel.cloud_link_facts()?;
                Some((
                    facts.publish_agent_activity,
                    facts.hold_webhooks_while_offline,
                ))
            }),
            Some((true, true))
        );

        click(cx, "settings-access-publish-agent-activity-switch");
        let (token, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudLinkPreferences);
        assert_eq!(payload, json!({"publishAgentActivity": false}));
        assert!(cx.update(|_, cx| panel.read(cx).cloud_preferences_pending.is_some()));
        // The switch waits for the server instead of flipping optimistically.
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .cloud_link_facts()
                    .map(|facts| facts.publish_agent_activity)
            }),
            Some(true)
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Done(json!({
                        "linked": true,
                        "managedTunnelActive": true,
                        "publishAgentActivity": false,
                        "holdWebhooksWhileOffline": true,
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| {
                let panel = panel.read(cx);
                panel.cloud_link_facts().map(|facts| {
                    (
                        facts.publish_agent_activity,
                        facts.hold_webhooks_while_offline,
                    )
                })
            }),
            Some((false, true))
        );
        assert!(cx.update(|_, cx| panel.read(cx).cloud_preferences_pending.is_none()));

        click(cx, "settings-access-hold-webhooks-switch");
        let (token, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudLinkPreferences);
        assert_eq!(
            payload,
            json!({
                "publishAgentActivity": false,
                "holdWebhooksWhileOffline": false,
            })
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Done(json!({
                        "linked": true,
                        "managedTunnelActive": true,
                        "publishAgentActivity": false,
                        "holdWebhooksWhileOffline": false,
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .cloud_link_facts()
                    .map(|facts| facts.hold_webhooks_while_offline)
            }),
            Some(false)
        );
    }

    #[gpui::test]
    fn cloud_preference_failure_keeps_state_and_refreshes(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        set_cloud_signed_in(&panel, cx, true);
        load_cloud(
            &panel,
            cx,
            cloud_token,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": true,
                "holdWebhooksWhileOffline": true,
            }),
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        let (token, _, _) = next_action(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Failed("denied".to_owned()),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).cloud_preferences_pending.is_none()));
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .cloud_link_facts()
                    .map(|facts| facts.publish_agent_activity)
            }),
            Some(true)
        );
        let (refresh, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        load_cloud(
            &panel,
            cx,
            refresh,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": true,
                "holdWebhooksWhileOffline": true,
            }),
        );
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .cloud_link_facts()
                    .map(|facts| facts.publish_agent_activity)
            }),
            Some(true)
        );
    }

    #[gpui::test]
    fn cloud_preferences_write_uses_the_selected_environment_sender(cx: &mut gpui::TestAppContext) {
        let linked = "linked-cloud-preferences";
        let (sender, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(sender));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let (primary_cloud, call, _) = next_rpc(&primary_calls);
        assert_eq!(call, Call::CloudLinkState);
        let _ = next_action(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (linked_cloud, call, _) = next_rpc(&linked_calls);
        assert_eq!(call, Call::CloudLinkState);
        let (stream, call, _) = next_action(&linked_calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        prime_config(
            &panel,
            &linked_calls,
            cx,
            stream,
            config_payload(false, true, true, false),
        );
        set_cloud_signed_in(&panel, cx, true);
        load_cloud(
            &panel,
            cx,
            linked_cloud,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": true,
            }),
        );
        load_cloud(
            &panel,
            cx,
            primary_cloud,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": true,
            }),
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        let (_, call, payload) = next_action(&linked_calls);
        assert_eq!(call, Call::CloudLinkPreferences);
        assert_eq!(payload, json!({"publishAgentActivity": false}));
        while let Ok(action) = primary_calls.try_recv() {
            assert!(!matches!(
                action,
                Action::Call {
                    call: Call::CloudLinkPreferences,
                    ..
                }
            ));
        }
        crate::environments::set_sender_for_test(linked, None);
    }

    fn open_signed_in_publish(
        cx: &mut gpui::TestAppContext,
        state: serde_json::Value,
    ) -> (
        Entity<AccessPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        let (panel, _scope, calls, mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            &mut cx,
            token,
            config_payload(false, true, true, false),
        );
        set_cloud_signed_in(&panel, &mut cx, true);
        load_cloud(&panel, &mut cx, cloud_token, state);
        (panel, calls, cx)
    }

    fn assert_no_cloud_write(calls: &async_channel::Receiver<Action>) {
        while let Ok(action) = calls.try_recv() {
            if let Action::Call { call, .. } = action {
                assert!(!matches!(
                    call,
                    Call::CloudLinkPreferences
                        | Call::CloudEnvironmentLink
                        | Call::CloudEnvironmentUnlink
                ));
            }
        }
    }

    #[gpui::test]
    fn disabling_publish_on_a_publish_only_link_unlinks_and_refreshes(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": true,
                "managedTunnelActive": false,
                "publishAgentActivity": true,
                "linkableHere": true,
            }),
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        let (token, call, payload) = next_rpc(&calls);
        assert_eq!(call, Call::CloudEnvironmentUnlink);
        assert_eq!(payload, json!({}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Done(json!({})), cx);
            });
        });
        let (refresh, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        load_cloud(
            &panel,
            cx,
            refresh,
            json!({"linked": false, "managedTunnelActive": false, "publishAgentActivity": false}),
        );
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .cloud_link_facts()
                .is_some_and(|facts| !facts.publish_agent_activity)
        }));
        assert_no_cloud_write(&calls);
    }

    #[gpui::test]
    fn publish_activity_links_before_enabling_and_keeps_tunnel_intent(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": false,
                "managedTunnelActive": false,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        let (token, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudEnvironmentLink);
        assert_eq!(payload, json!({"managedTunnelsEnabled": false}));
        assert!(cx.update(|_, cx| panel.read(cx).cloud_environment_link_pending.is_some()));
        click(cx, "settings-access-publish-agent-activity-switch");
        assert!(calls.try_recv().is_err());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Failed("denied".to_owned()),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).cloud_environment_link_pending.is_none()));
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .cloud_link_facts()
                    .map(|facts| facts.publish_agent_activity)
            }),
            Some(false)
        );
        let (_, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        assert_no_cloud_write(&calls);

        let (panel, calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": false,
                "managedTunnelActive": false,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        let (token, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudEnvironmentLink);
        assert_eq!(payload, json!({"managedTunnelsEnabled": false}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Done(json!({"ok": true})),
                    cx,
                );
            });
        });
        let (token, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudLinkPreferences);
        assert_eq!(payload, json!({"publishAgentActivity": true}));
        assert!(cx.update(|_, cx| panel.read(cx).cloud_environment_link_pending.is_none()));
        assert!(cx.update(|_, cx| panel.read(cx).cloud_preferences_pending.is_some()));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Done(json!({
                        "linked": true,
                        "managedTunnelActive": false,
                        "publishAgentActivity": true,
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .cloud_link_facts()
                    .map(|facts| facts.publish_agent_activity)
            }),
            Some(true)
        );

        let (_panel, calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": false,
                "managedTunnelActive": true,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        let (_, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudEnvironmentLink);
        assert_eq!(payload, json!({"managedTunnelsEnabled": true}));

        let (_panel, calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": true,
                "linkRevoked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        let (_, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudEnvironmentLink);
        assert_eq!(payload, json!({"managedTunnelsEnabled": false}));
    }

    #[gpui::test]
    fn publish_activity_link_uses_the_selected_environment_sender(cx: &mut gpui::TestAppContext) {
        let linked = "linked-publish-activity";
        let (sender, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(sender));
        let (panel, _scope, primary_calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let (primary_cloud, call, _) = next_rpc(&primary_calls);
        assert_eq!(call, Call::CloudLinkState);
        let _ = next_action(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (linked_cloud, call, _) = next_rpc(&linked_calls);
        assert_eq!(call, Call::CloudLinkState);
        let (stream, call, _) = next_action(&linked_calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        prime_config(
            &panel,
            &linked_calls,
            cx,
            stream,
            config_payload(false, true, true, false),
        );
        set_cloud_signed_in(&panel, cx, true);
        load_cloud(
            &panel,
            cx,
            linked_cloud,
            json!({
                "linked": false,
                "managedTunnelActive": true,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        load_cloud(
            &panel,
            cx,
            primary_cloud,
            json!({
                "linked": false,
                "managedTunnelActive": false,
                "publishAgentActivity": false,
            }),
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        let (token, call, payload) = next_action(&linked_calls);
        assert_eq!(call, Call::CloudEnvironmentLink);
        assert_eq!(payload, json!({"managedTunnelsEnabled": true}));
        assert_no_cloud_write(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment("primary".to_owned(), cx)
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Done(json!({"ok": true})),
                    cx,
                );
            });
        });
        draw(cx);
        assert_no_cloud_write(&linked_calls);
        assert_no_cloud_write(&primary_calls);
        assert!(cx.update(|_, cx| {
            panel.read(cx).cloud_environment_link_pending.is_none()
                && panel.read(cx).cloud_preferences_pending.is_none()
        }));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn cloud_preference_rows_follow_permission_managed_policy_and_signin(
        cx: &mut gpui::TestAppContext,
    ) {
        let read_write = permission_with(&[
            ScopeRequirement::AccessRead.as_str(),
            ScopeRequirement::OrchestrationRead.as_str(),
            ScopeRequirement::RelayRead.as_str(),
            ScopeRequirement::RelayWrite.as_str(),
        ]);
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, read_write)]),
        );
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        set_cloud_signed_in(&panel, cx, true);
        load_cloud(
            &panel,
            cx,
            cloud_token,
            json!({
                "linked": false,
                "managedTunnelActive": false,
                "publishAgentActivity": false,
            }),
        );
        // Without relay:configure, linking to publish needs the configure permission.
        assert!(
            cx.debug_bounds("settings-access-publish-agent-activity")
                .is_some()
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        assert!(calls.try_recv().is_err());

        let read_only = permission_with(&[
            ScopeRequirement::AccessRead.as_str(),
            ScopeRequirement::OrchestrationRead.as_str(),
            ScopeRequirement::RelayRead.as_str(),
        ]);
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, read_only)]),
        );
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        set_cloud_signed_in(&panel, cx, true);
        load_cloud(
            &panel,
            cx,
            cloud_token,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": true,
                "holdWebhooksWhileOffline": true,
            }),
        );
        assert!(
            cx.debug_bounds("settings-access-publish-agent-activity")
                .is_some()
        );
        assert!(cx.debug_bounds("settings-access-hold-webhooks").is_some());
        click(cx, "settings-access-publish-agent-activity-switch");
        assert!(calls.try_recv().is_err());

        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        let mut config = config_payload(false, true, true, false);
        config["managedPolicy"] = json!({
            "organization": "Example Org",
            "lockedSettings": [],
            "limits": {"connect": false},
        });
        prime_config(&panel, &calls, cx, token, config);
        set_cloud_signed_in(&panel, cx, true);
        load_cloud(
            &panel,
            cx,
            cloud_token,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": true,
                "holdWebhooksWhileOffline": true,
            }),
        );
        assert!(
            cx.debug_bounds("settings-access-publish-agent-activity")
                .is_some()
        );
        click(cx, "settings-access-publish-agent-activity-switch");
        assert!(calls.try_recv().is_err());

        // Signed out, a host-managed environment hides both rows; a publish-only host keeps
        // the publish row with a sign-in control.
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        let (token, _, _) = next_action(&calls);
        prime_config(
            &panel,
            &calls,
            cx,
            token,
            config_payload(false, true, true, false),
        );
        set_cloud_signed_in(&panel, cx, false);
        load_cloud(
            &panel,
            cx,
            cloud_token,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": true,
            }),
        );
        assert!(
            cx.debug_bounds("settings-access-publish-agent-activity")
                .is_none()
        );
        assert!(cx.debug_bounds("settings-access-hold-webhooks").is_none());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let environment = panel.selected_environment(cx);
                panel.cloud_link = CloudLink::Idle;
                panel.sync_cloud_link(environment.as_ref());
            });
        });
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        load_cloud(
            &panel,
            cx,
            cloud_token,
            json!({
                "linked": false,
                "managedTunnelActive": false,
                "publishAgentActivity": false,
                "linkableHere": false,
            }),
        );
        assert!(
            cx.debug_bounds("settings-access-publish-agent-activity")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-publish-agent-activity-sign-in")
                .is_some()
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let environment = panel.selected_environment(cx);
                panel.cloud_link = CloudLink::Idle;
                panel.sync_cloud_link(environment.as_ref());
            });
        });
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        load_cloud(
            &panel,
            cx,
            cloud_token,
            json!({
                "linked": false,
                "managedTunnelActive": false,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        assert!(
            cx.debug_bounds("settings-access-publish-agent-activity")
                .is_none()
        );
    }

    #[gpui::test]
    fn version_row_updates_the_selected_environment_and_retries(cx: &mut gpui::TestAppContext) {
        let id = "access-version-maint";
        let (sender, calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(id, Some(sender));
        server_maintenance::upsert_descriptor(
            id,
            "Linked",
            true,
            server_maintenance::Descriptor {
                server_version: Some("0.0.1".into()),
                self_update: Some(server_maintenance::SelfUpdateCapability::BootService),
                self_update_progress: true,
                ..Default::default()
            },
        );
        server_maintenance::set_maintain(id, true);
        let mut linked = environment(
            id,
            true,
            PermissionState::granted(ScopeRequirement::EnvironmentMaintain),
        );
        linked.display_url = "http://linked.example:3773".to_owned();
        let (panel, _scope, _calls, ref mut cx) = open_panel(cx, scope_data(vec![linked]));
        draw(cx);
        assert!(cx.debug_bounds("settings-access-version").is_some());
        click(cx, "settings-access-version-update");
        let (token, call, payload) = next_action(&calls);
        assert_eq!(call, Call::UpdateServerWithProgress);
        assert_eq!(
            payload["targetVersion"],
            server_maintenance::client_server_version()
        );

        server_maintenance::on_call(
            token,
            crate::status::CallEvent::Failed("Server update failed: disk full".into()),
        );
        panel.update(cx, |_, cx| cx.notify());
        draw(cx);
        assert!(matches!(
            server_maintenance::get(id).unwrap().update,
            UpdateState::Failed { .. }
        ));
        click(cx, "settings-access-version-update");
        let (_, retry, _) = next_action(&calls);
        assert_eq!(retry, Call::UpdateServerWithProgress);
        crate::environments::set_sender_for_test(id, None);
    }

    #[gpui::test]
    fn desktop_managed_version_row_updates_and_retries(cx: &mut gpui::TestAppContext) {
        let id = "access-version-desktop";
        let (sender, calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(id, Some(sender));
        server_maintenance::upsert_descriptor(
            id,
            "Desktop",
            true,
            server_maintenance::Descriptor {
                server_version: Some("0.0.1".into()),
                self_update: Some(server_maintenance::SelfUpdateCapability::DesktopManaged),
                self_update_progress: true,
                desktop_app_update: true,
                ..Default::default()
            },
        );
        server_maintenance::set_maintain(id, true);
        let linked = environment(
            id,
            true,
            PermissionState::granted(ScopeRequirement::EnvironmentMaintain),
        );
        let (panel, _scope, _calls, ref mut cx) = open_panel(cx, scope_data(vec![linked]));
        draw(cx);
        assert!(cx.debug_bounds("settings-access-version").is_some());
        click(cx, "settings-access-version-update");
        let (token, call, payload) = next_action(&calls);
        assert_eq!(call, Call::UpdateServerWithProgress);
        assert_eq!(
            payload["targetVersion"],
            server_maintenance::client_server_version()
        );

        server_maintenance::on_call(
            token,
            crate::status::CallEvent::Failed("Desktop app update failed.".into()),
        );
        panel.update(cx, |_, cx| cx.notify());
        draw(cx);
        assert!(matches!(
            server_maintenance::get(id).unwrap().update,
            UpdateState::Failed { .. }
        ));
        click(cx, "settings-access-version-update");
        let (_, retry, _) = next_action(&calls);
        assert_eq!(retry, Call::UpdateServerWithProgress);
        crate::environments::set_sender_for_test(id, None);
    }

    #[gpui::test]
    fn desktop_managed_version_row_needs_the_desktop_control(cx: &mut gpui::TestAppContext) {
        let id = "access-version-desktop-manual";
        server_maintenance::upsert_descriptor(
            id,
            "Desktop",
            true,
            server_maintenance::Descriptor {
                server_version: Some("0.0.1".into()),
                self_update: Some(server_maintenance::SelfUpdateCapability::DesktopManaged),
                desktop_app_update: false,
                ..Default::default()
            },
        );
        server_maintenance::set_maintain(id, true);
        let linked = environment(
            id,
            true,
            PermissionState::granted(ScopeRequirement::EnvironmentMaintain),
        );
        let (_panel, _scope, _calls, ref mut cx) = open_panel(cx, scope_data(vec![linked]));
        draw(cx);
        assert!(cx.debug_bounds("settings-access-version").is_some());
        assert!(cx.debug_bounds("settings-access-version-update").is_none());
    }

    #[gpui::test]
    fn version_row_is_hidden_without_maintain_permission(cx: &mut gpui::TestAppContext) {
        let id = "access-version-readonly";
        server_maintenance::upsert_descriptor(
            id,
            "Read only",
            true,
            server_maintenance::Descriptor {
                server_version: Some("0.0.1".into()),
                self_update: Some(server_maintenance::SelfUpdateCapability::BootService),
                ..Default::default()
            },
        );
        let (_panel, _scope, _calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment(id, true, PermissionState::denied())]),
        );
        draw(cx);
        assert!(cx.debug_bounds("settings-access-version").is_none());
    }
    fn mcp_config(managed: bool) -> serde_json::Value {
        let mut config = config_payload(false, true, true, false);
        config["environment"]["capabilities"]["mcpApprovalCodes"] = json!(true);
        if managed {
            config["managedPolicy"] = json!({
                "organization": "Example Org",
                "lockedSettings": [],
                "limits": {"clients": ["desktop", "local-browser"]}
            });
        }
        config
    }

    fn open_mcp(panel: &Entity<AccessPanel>, cx: &mut gpui::VisualTestContext) {
        draw(cx);
        click(cx, "settings-access-use-mcp");
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).mcp_wizard.is_some()));
    }

    #[gpui::test]
    fn mcp_wizard_uses_the_selected_environment_route_and_scoped_approval(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-mcp";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let mut primary = environment("primary", true, full_permission());
        primary.display_url = "https://primary.example".to_owned();
        let mut linked_environment = environment(linked, true, full_permission());
        linked_environment.display_url = "https://linked.example".to_owned();
        let (panel, _scope, primary_calls, ref mut cx) =
            open_panel(cx, scope_data(vec![primary, linked_environment]));
        let _ = next_action(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            })
        });
        let (stream, _, _) = next_action(&linked_calls);
        prime_config(&panel, &linked_calls, cx, stream, mcp_config(false));
        open_mcp(&panel, cx);

        click(cx, "settings-mcp-target-claude");
        click(cx, "settings-mcp-next");
        draw(cx);
        assert!(cx.debug_bounds("settings-mcp-access-auto").is_some());
        click(cx, "settings-mcp-next");
        draw(cx);
        assert!(cx.debug_bounds("settings-mcp-url").is_some());
        click(cx, "settings-mcp-copy-url");
        let copied = cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        });
        assert_eq!(copied.as_deref(), Some("https://linked.example/mcp"));

        click(cx, "settings-mcp-get-code");
        let (token, mutation) = next_mutation(&linked_calls);
        assert_eq!(
            mutation,
            AccessMutation::CreateMcpApproval {
                access: PeerLinkAccess::Auto
            }
        );
        let credential = PairingCredential {
            id: "mcp-fixture".to_owned(),
            credential: "AUTO-FIXTURE-CODE".to_owned(),
            label: Some("App sign-in".to_owned()),
            expires_at: "2099-01-01T00:00:00.000Z".to_owned(),
            access: Some(PeerLinkAccess::Auto),
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::McpApprovalCreated(credential)),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "settings-mcp-copy-code");
        let copied = cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        });
        assert_eq!(copied.as_deref(), Some("AUTO-FIXTURE-CODE"));
        assert!(!has_mutation(&primary_calls));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn mcp_wizard_uses_the_selected_environment_tunnel_route(cx: &mut gpui::TestAppContext) {
        let mut primary = environment("primary", true, full_permission());
        primary.display_url = "http://127.0.0.1:3773".to_owned();
        let (panel, _scope, calls, ref mut cx) = open_panel(cx, scope_data(vec![primary]));
        let (cloud_token, call, _) = next_rpc(&calls);
        assert_eq!(call, Call::CloudLinkState);
        let (stream, _, _) = next_action(&calls);
        prime_config(&panel, &calls, cx, stream, mcp_config(false));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    cloud_token,
                    crate::status::CallEvent::Done(json!({
                        "linked": true,
                        "managedTunnelActive": true,
                        "tunnelHostname": "tunnel.example.test",
                        "reachability": {"status": "reachable"}
                    })),
                    cx,
                );
            });
        });
        open_mcp(&panel, cx);
        click(cx, "settings-mcp-target-claude");
        click(cx, "settings-mcp-next");
        click(cx, "settings-mcp-next");
        draw(cx);
        click(cx, "settings-mcp-copy-url");
        let copied = cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        });
        assert_eq!(copied.as_deref(), Some("https://tunnel.example.test/mcp"));
    }

    #[gpui::test]
    fn mcp_wizard_shows_missing_route_for_plain_http_lan(cx: &mut gpui::TestAppContext) {
        let mut plain_http = environment("primary", true, full_permission());
        plain_http.display_url = "http://192.168.1.42:3773".to_owned();
        let (panel, _scope, calls, ref mut cx) = open_panel(cx, scope_data(vec![plain_http]));
        let (stream, _, _) = next_action(&calls);
        prime_config(&panel, &calls, cx, stream, mcp_config(false));
        open_mcp(&panel, cx);
        assert!(cx.debug_bounds("settings-mcp-missing-route").is_some());
    }

    #[gpui::test]
    fn mcp_wizard_read_only_cannot_grant_access(cx: &mut gpui::TestAppContext) {
        let mut read_only = environment("primary", true, read_only_permission());
        read_only.display_url = "https://linked.example".to_owned();
        let (panel, _scope, calls, ref mut cx) = open_panel(cx, scope_data(vec![read_only]));
        let (stream, _, _) = next_action(&calls);
        prime_config(&panel, &calls, cx, stream, mcp_config(false));
        open_mcp(&panel, cx);
        click(cx, "settings-mcp-target-claude");
        click(cx, "settings-mcp-next");
        draw(cx);
        assert!(cx.debug_bounds("settings-mcp-access-read-only").is_some());
        click(cx, "settings-mcp-next");
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .mcp_wizard
                .as_ref()
                .is_some_and(|wizard| wizard.step == McpStep::Access)
        }));
    }

    #[gpui::test]
    fn mcp_wizard_preserves_managed_policy_denial(cx: &mut gpui::TestAppContext) {
        let mut managed = environment("primary", true, full_permission());
        managed.display_url = "https://linked.example".to_owned();
        let (panel, _scope, calls, ref mut cx) = open_panel(cx, scope_data(vec![managed]));
        let (stream, _, _) = next_action(&calls);
        prime_config(&panel, &calls, cx, stream, mcp_config(true));
        open_mcp(&panel, cx);
        assert!(cx.debug_bounds("settings-mcp-managed").is_some());
    }

    #[gpui::test]
    fn mcp_wizard_opens_for_a_disconnected_environment(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, _calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment("offline", false, PermissionState::Unknown),
            ]),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment("offline".to_owned(), cx)
            })
        });
        open_mcp(&panel, cx);
        assert!(cx.debug_bounds("settings-mcp-disconnected").is_some());
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum McpSeen {
        Copy(String),
        Open(String),
    }

    #[derive(Clone)]
    struct RecordingMcpEffects {
        seen: std::rc::Rc<std::cell::RefCell<Vec<McpSeen>>>,
    }

    impl McpWizardEffects for RecordingMcpEffects {
        fn copy(&mut self, value: &str, _: &mut App) {
            self.seen.borrow_mut().push(McpSeen::Copy(value.to_owned()));
        }

        fn open(&mut self, url: &str, _: &mut App) {
            self.seen.borrow_mut().push(McpSeen::Open(url.to_owned()));
        }
    }

    #[gpui::test]
    fn mcp_commands_copy_and_open_handoffs_use_only_the_selected_route(
        cx: &mut gpui::TestAppContext,
    ) {
        environment_prefs::set_default_advertised_endpoint("primary", None);
        let mut primary = environment("primary", true, full_permission());
        primary.display_url = "http://127.0.0.1:3773".to_owned();
        let (panel, scope, calls, ref mut cx) = open_panel(cx, scope_data(vec![primary]));
        let (stream, _, _) = next_action(&calls);
        prime_config(&panel, &calls, cx, stream, mcp_config(false));
        open_mcp(&panel, cx);
        click(cx, "settings-mcp-target-openclaw");
        click(cx, "settings-mcp-next");
        click(cx, "settings-mcp-next");
        draw(cx);
        assert!(cx.debug_bounds("settings-mcp-copy-command-1").is_some());
        click(cx, "settings-mcp-copy-command-1");
        let copied = cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        });
        assert_eq!(
            copied.as_deref(),
            Some(
                "openclaw mcp add t3code --url http://127.0.0.1:3773/mcp --transport streamable-http --auth oauth"
            )
        );
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.mcp_wizard = None));

        let mut https = environment("primary", true, full_permission());
        https.display_url = "https://primary.example".to_owned();
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| scope.set_data(scope_data(vec![https]), cx))
        });
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.mcp_effects = Box::new(RecordingMcpEffects { seen: seen.clone() });
                panel.mcp_wizard = Some(McpWizard {
                    environment: "primary".to_owned(),
                    step: McpStep::Connect,
                    choice: Some(McpChoice::App("claude")),
                    access: Some(PeerLinkAccess::Auto),
                    route_id: None,
                    another_way: false,
                    minting: false,
                    approval: None,
                    error: None,
                });
            });
        });
        draw(cx);
        click(cx, "settings-mcp-open-target");
        assert!(matches!(
            seen.borrow().as_slice(),
            [McpSeen::Open(url)] if url.starts_with("https://claude.ai/")
        ));
    }

    fn managed_network_panel(
        cx: &mut gpui::TestAppContext,
        config: serde_json::Value,
    ) -> (
        Entity<AccessPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        let (panel, _scope, calls, mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (token, call, _) = next_action(&calls);
        assert_eq!(call, Call::SubscribeAuthAccess);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.desktop_managed = true;
                panel.desktop_settings_path = None;
                panel.exposure = ExposureState::new(DesktopSettings::default());
                panel.restart_backend = Arc::new(|_| Ok(()));
                cx.notify();
            });
        });
        prime_config(&panel, &calls, &mut cx, token, config);
        (panel, calls, cx)
    }

    fn inject_tailscale_status(
        panel: &Entity<AccessPanel>,
        cx: &mut gpui::VisualTestContext,
        result: Result<settings_access::TailscaleStatus, String>,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.local_tailscale_reader = Arc::new(move || result.clone());
            });
        });
    }

    fn local_tailscale_status(host: &str) -> settings_access::TailscaleStatus {
        settings_access::TailscaleStatus {
            running: Some(true),
            magic_dns_name: Some(host.to_owned()),
        }
    }

    #[gpui::test]
    fn managed_policy_blocks_local_network_exposure(cx: &mut gpui::TestAppContext) {
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, mcp_config(true));
        click(cx, "settings-access-network-access-switch");
        assert!(cx.update(|_, cx| panel.read(cx).confirm.is_none()));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.save_exposure(
                    DesktopSettings {
                        tailscale_serve_enabled: true,
                        ..DesktopSettings::default()
                    },
                    cx,
                );
                assert!(!panel.exposure.desired.tailscale_serve_enabled);
                assert!(panel.exposure.error.is_some());
            });
        });
    }

    #[gpui::test]
    fn network_access_switch_confirms_and_saves_the_desired_mode(cx: &mut gpui::TestAppContext) {
        let mut config = config_payload(false, true, true, false);
        config["auth"] = json!({"policy": "loopback-browser"});
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        assert!(cx.debug_bounds("settings-access-network-access").is_some());
        click(cx, "settings-access-network-access-switch");
        assert!(cx.update(|_, cx| {
            matches!(
                panel.read(cx).confirm,
                Some(AccessConfirm::NetworkAccess(
                    ServerExposureMode::NetworkAccessible
                ))
            )
        }));
        draw(cx);
        click(cx, "network-access-confirm-confirm");
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.exposure.desired.server_exposure_mode == ServerExposureMode::NetworkAccessible
                && !panel.exposure.restart_required()
                && panel.exposure.error.is_none()
        }));
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-network-access-restarting")
                .is_none()
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.exposure.simulated_restart();
                cx.notify();
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-network-access-restart")
                .is_none()
        );
    }

    #[gpui::test]
    fn attached_server_shows_the_read_only_network_access_row(cx: &mut gpui::TestAppContext) {
        let mut config = config_payload(false, true, true, false);
        config["auth"] = json!({"policy": "loopback-browser"});
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.desktop_managed = false;
                cx.notify();
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-network-access-readonly")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-network-access-readonly-switch")
                .is_some()
        );
        assert!(cx.debug_bounds("settings-access-network-access").is_none());
    }

    #[gpui::test]
    fn tailscale_setup_validates_the_port_previews_the_endpoint_and_saves(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut config = config_payload(false, true, true, false);
        config["auth"] = json!({"policy": "loopback-browser"});
        config["remoteOpenTargets"] = json!([
            {"kind": "tailscale", "host": "host.tailnet.ts.net"}
        ]);
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.exposure.active.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.exposure.desired.server_exposure_mode = ServerExposureMode::NetworkAccessible;
            });
        });
        draw(cx);
        click(cx, "settings-access-tailscale-https-switch");
        assert!(cx.update(|_, cx| panel.read(cx).tailscale_setup.is_some()));
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .tailscale_setup
                .as_ref()
                .and_then(|dialog| dialog.endpoint_url.clone())
                == Some("https://host.tailnet.ts.net/".to_owned())
        }));
        draw(cx);
        assert!(cx.debug_bounds("settings-access-tailscale-setup").is_some());
        cx.simulate_keystrokes("cmd-a 0");
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-tailscale-setup-enable")
                .is_some()
        );
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            let dialog = panel.tailscale_setup.as_ref().expect("dialog");
            settings_access::parse_port(&dialog.port.read(cx).value().to_string()).is_none()
        }));
        cx.simulate_keystrokes("cmd-a 8 4 4 3");
        draw(cx);
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            let dialog = panel.tailscale_setup.as_ref().expect("dialog");
            settings_access::parse_port(&dialog.port.read(cx).value().to_string()) == Some(8443)
        }));
        click(cx, "settings-access-tailscale-setup-enable");
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.tailscale_setup.is_none()
                && panel.exposure.desired.tailscale_serve_enabled
                && panel.exposure.desired.tailscale_serve_port == 8443
                && !panel.exposure.restart_required()
        }));
    }

    #[gpui::test]
    fn tailscale_setup_previews_the_local_magicdns_host_without_ssh(cx: &mut gpui::TestAppContext) {
        let config = config_payload(false, true, true, false);
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        inject_tailscale_status(
            &panel,
            cx,
            Ok(local_tailscale_status("host.tailnet.ts.net.")),
        );

        click(cx, "settings-access-network-access-switch");
        draw(cx);
        click(cx, "network-access-confirm-confirm");
        draw(cx);

        assert_eq!(
            cx.update(|_, cx| panel.read(cx).local_tailscale_result.clone()),
            Some(Ok(Some("host.tailnet.ts.net".to_owned())))
        );
        click(cx, "settings-access-tailscale-https-switch");
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .tailscale_setup
                    .as_ref()
                    .and_then(|dialog| dialog.endpoint_url.clone())
            }),
            Some("https://host.tailnet.ts.net/".to_owned())
        );
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-tailscale-setup-preview")
                .is_some()
        );
    }

    #[gpui::test]
    fn tailscale_setup_keeps_the_pending_preview_when_local_status_is_unavailable(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut config = config_payload(false, true, true, false);
        config["directEndpoints"] = json!([
            {"kind": "tailnet", "httpBaseUrl": "http://100.84.12.7:3773/"}
        ]);
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        inject_tailscale_status(
            &panel,
            cx,
            Err("Tailscale is not available or access was denied.".to_owned()),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.exposure.active.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.exposure.desired.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.sync_local_tailscale(cx);
            });
        });
        draw(cx);

        assert!(matches!(
            cx.update(|_, cx| panel.read(cx).local_tailscale_result.clone()),
            Some(Err(()))
        ));
        click(cx, "settings-access-tailscale-https-switch");
        assert_eq!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .tailscale_setup
                    .as_ref()
                    .and_then(|dialog| dialog.endpoint_url.clone())
            }),
            None
        );
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-tailscale-setup-preview")
                .is_some()
        );
    }

    #[gpui::test]
    fn local_tailscale_host_does_not_bypass_managed_policy(cx: &mut gpui::TestAppContext) {
        let mut config = mcp_config(true);
        config["directEndpoints"] = json!([
            {"kind": "tailnet", "httpBaseUrl": "http://100.84.12.7:3773/"}
        ]);
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        inject_tailscale_status(
            &panel,
            cx,
            Ok(local_tailscale_status("host.tailnet.ts.net.")),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.exposure.active.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.exposure.desired.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.sync_local_tailscale(cx);
            });
        });
        draw(cx);

        assert!(
            cx.debug_bounds("settings-access-tailscale-managed")
                .is_some()
        );
        click(cx, "settings-access-tailscale-https-switch");
        assert!(cx.update(|_, cx| panel.read(cx).tailscale_setup.is_none()));
    }

    #[gpui::test]
    fn local_tailscale_is_not_read_for_a_disconnected_environment(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, _calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", false, full_permission())]),
        );
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let reader_reads = reads.clone();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.desktop_managed = true;
                panel.exposure.active.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.exposure.desired.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.local_tailscale_reader = Arc::new(move || {
                    reader_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(local_tailscale_status("host.tailnet.ts.net."))
                });
                panel.sync_local_tailscale(cx);
            });
        });
        draw(cx);

        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(cx.update(|_, cx| panel.read(cx).local_tailscale_result.is_none()));
        assert!(cx.debug_bounds("settings-access-tailscale-https").is_none());
    }

    #[gpui::test]
    fn local_tailscale_host_does_not_leak_into_a_linked_environment(cx: &mut gpui::TestAppContext) {
        let linked = "linked-local-tailscale";
        let (panel, _scope, _calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.desktop_managed = true;
                panel.exposure.active.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.exposure.desired.server_exposure_mode = ServerExposureMode::NetworkAccessible;
                panel.local_tailscale_reader =
                    Arc::new(|| Ok(local_tailscale_status("primary.tailnet.ts.net.")));
                panel.sync_local_tailscale(cx);
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).local_tailscale_result.clone()),
            Some(Ok(Some("primary.tailnet.ts.net".to_owned())))
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).local_tailscale_result.is_none()));
    }

    #[gpui::test]
    fn tailscale_endpoint_rows_show_setup_required_and_disable(cx: &mut gpui::TestAppContext) {
        let mut config = config_payload(false, true, true, false);
        config["auth"] = json!({"policy": "loopback-browser"});
        config["directEndpoints"] = json!([
            {"kind": "tailnet", "httpBaseUrl": "http://100.84.12.7:3773/"}
        ]);
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.endpoints_expanded = true;
                cx.notify();
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-endpoint-setup-required-1")
                .is_some()
        );
        click(cx, "settings-access-endpoint-setup-1");
        assert!(cx.update(|_, cx| panel.read(cx).tailscale_setup.is_some()));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| panel.tailscale_setup = None);
        });

        let mut config = config_payload(false, true, true, false);
        config["auth"] = json!({"policy": "loopback-browser"});
        config["directEndpoints"] = json!([
            {"kind": "tailnet", "httpBaseUrl": "https://host.tailnet.ts.net/"}
        ]);
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.exposure.active.tailscale_serve_enabled = true;
                panel.exposure.active.tailscale_serve_port = 443;
                panel.endpoints_expanded = true;
                cx.notify();
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-endpoint-disable-0")
                .is_some()
        );
        click(cx, "settings-access-endpoint-disable-0");
        draw(cx);
        click(cx, "tailscale-disable-confirm-confirm");
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            !panel.exposure.desired.tailscale_serve_enabled && !panel.exposure.restart_required()
        }));
    }

    #[gpui::test]
    fn a_failed_restart_keeps_the_saved_exposure_and_reports_it(cx: &mut gpui::TestAppContext) {
        let mut config = config_payload(false, true, true, false);
        config["auth"] = json!({"policy": "loopback-browser"});
        let (panel, _calls, ref mut cx) = managed_network_panel(cx, config);
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.restart_backend = Arc::new(|_| Err("synthetic restart failure".into()));
            });
        });
        click(cx, "settings-access-network-access-switch");
        draw(cx);
        click(cx, "network-access-confirm-confirm");
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.exposure.desired.server_exposure_mode == ServerExposureMode::NetworkAccessible
                && panel.exposure.active.server_exposure_mode == ServerExposureMode::LocalOnly
                && panel.exposure.restart_required()
                && !panel.exposure.updating
                && panel
                    .exposure
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("synthetic restart failure"))
        }));
    }

    #[gpui::test]
    fn exposure_writes_need_managed_primary_and_maintain_permission(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment(
                "primary",
                true,
                permission_with(&[ScopeRequirement::AccessRead.as_str()]),
            )]),
        );
        let _ = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.desktop_managed = true;
                panel.exposure = ExposureState::new(DesktopSettings::default());
                panel.restart_backend = Arc::new(|_| Ok(()));
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.confirm_network_access(ServerExposureMode::NetworkAccessible, cx)
            });
        });
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.exposure.desired.server_exposure_mode == ServerExposureMode::LocalOnly
                && !panel.exposure.restart_required()
                && panel
                    .exposure
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("permission"))
        }));
    }

    #[gpui::test]
    fn t3_connect_row_shows_reachability_links_and_scope_notices(cx: &mut gpui::TestAppContext) {
        let (_panel, calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": false,
                "tunnelHostname": "env.example.com",
                "reachability": {
                    "status": "reachable",
                    "readyConnections": 2,
                    "protocol": "quic"
                },
                "linkableHere": true,
            }),
        );
        draw(cx);
        assert!(cx.debug_bounds("settings-access-t3-connect").is_some());
        assert!(
            cx.debug_bounds("settings-access-t3-connect-switch")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-t3-connect-status")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-t3-connect-get-more-tunnels")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-t3-connect-manage-tunnels")
                .is_some()
        );
        click(cx, "settings-access-t3-connect-switch");
        let (_, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudEnvironmentUnlink);
        assert_eq!(payload, json!({}));

        let mut unreachable = json!({
            "linked": true,
            "managedTunnelActive": true,
            "publishAgentActivity": false,
            "reachability": {
                "status": "unreachable",
                "cause": "timeout",
                "reason": "The tunnel did not answer.",
                "hint": "Check the host network.",
                "fix": "Restart the host."
            },
            "linkableHere": true,
        });
        unreachable["tunnelHostname"] = json!("env.example.com");
        let (_panel, _calls, ref mut cx) = open_signed_in_publish(cx, unreachable);
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-t3-connect-reachability")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-t3-connect-more-info")
                .is_some()
        );

        let relay_write_only = permission_with(&[
            ScopeRequirement::AccessRead.as_str(),
            ScopeRequirement::OrchestrationRead.as_str(),
            ScopeRequirement::RelayWrite.as_str(),
        ]);
        let (panel, _scope, calls, ref mut cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, relay_write_only)]),
        );
        let _ = next_call(&calls);
        draw(cx);
        assert!(cx.debug_bounds("settings-access-t3-connect").is_some());
        assert!(
            cx.debug_bounds("settings-access-t3-connect-switch")
                .is_none()
        );
        let _ = panel;

        let (panel, _calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": false,
                "managedTunnelActive": false,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        set_cloud_signed_in(&panel, cx, false);
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-t3-connect-sign-in")
                .is_some()
        );

        let (panel, calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": false,
                "managedTunnelActive": false,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        click(cx, "settings-access-t3-connect-switch");
        let (_, call, payload) = next_action(&calls);
        assert_eq!(call, Call::CloudEnvironmentLink);
        assert_eq!(payload, json!({"managedTunnelsEnabled": true}));
        let _ = panel;

        let (panel, _calls, ref mut cx) = open_signed_in_publish(
            cx,
            json!({
                "linked": true,
                "managedTunnelActive": true,
                "publishAgentActivity": false,
                "linkableHere": true,
            }),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.tunnel_usage = Some(TunnelUsage {
                    used: 2,
                    limit: 3,
                    upgrade: Some(crate::relay::TunnelUpgrade::Pro),
                });
                panel.tunnel_usage_requested = true;
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-t3-connect-usage")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-t3-connect-upgrade")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-t3-connect-get-more-tunnels")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-t3-connect-manage-tunnels")
                .is_none()
        );
    }
}
