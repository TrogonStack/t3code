//! Settings > Environments (`ConnectionsSettings.tsx`, `view="environments"`): this app's local
//! environment, every other environment with its routes, permissions and diagnosis, the folded
//! Load balancing and Pull request sharing cards, and the T3 Connect account.
//!
//! The state of each environment comes from `environment_state`, which `environments::follow`
//! writes; what this device remembers per environment lives in `environment_prefs`.

mod add;
mod links;
mod rename;

use super::components::{group, row as settings_row, section, section_with_action, switch};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{
    Variant, button, icon_button, menu_item, note, problem, xs_button,
};
use super::sandboxes_panel::SandboxesPanel;
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::tokens::Tokens;
use super::*;
use crate::client_storage::{self, StorageMode, StorageSettings};
use crate::cloud::{self, CloudState};
use crate::connection_diagnosis::{self as diagnosis, Diagnosis, HopResult, Input, Via};
use crate::environment_prefs::{self, Prefs, Sharing};
use crate::environment_presentation::{self as presentation, Tone};
use crate::environment_state::{self, EnvState, Phase};
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::projects::MachineKind;
use crate::server_maintenance::{self, PlannedUpdate, UpdateRequest, UpdateState};
use crate::settings_broker_sandboxes::EnvironmentSummary as BrokerEnvironmentSummary;
use crate::settings_links::LinkList;
use crate::settings_load_balancing::{LoadBalancing, Preference, summarize};
use crate::ui::add_to_machine::Notice;
use gpui::{Anchor, ClipboardItem, DragMoveEvent, ElementId};
use gpui_component::popover::Popover;
use std::collections::HashMap;
use std::time::Duration;

const ICON_SIZE: f32 = 16.;
const ROUTE_ROW_HEIGHT: f32 = 56.;

/// The panel's `server.updateSettings` calls live below OpenTelemetry export's range.
pub(crate) const TOKEN_BASE: u64 = 1 << 34;
pub(crate) const TOKEN_LIMIT: u64 = crate::settings_telemetry_export::TOKEN_BASE;

pub(crate) fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "connections token range exhausted");
    token
}

/// `EnvironmentMachineKind` choices of the Icon submenu, in the web's order.
pub(super) const MACHINES: [(MachineKind, &str); 7] = [
    (MachineKind::Server, "Server"),
    (MachineKind::Cloud, "Cloud VM"),
    (MachineKind::Linux, "Linux/WSL"),
    (MachineKind::Desktop, "Desktop"),
    (MachineKind::Laptop, "Laptop"),
    (MachineKind::MacMini, "Mini PC"),
    (MachineKind::MacStudio, "Workstation"),
];

pub(super) fn machine_icon(kind: MachineKind) -> Icons {
    match kind {
        MachineKind::Server => Icons::Server,
        MachineKind::Cloud => Icons::Cloud,
        MachineKind::Linux => Icons::Terminal,
        MachineKind::Desktop => Icons::Monitor,
        MachineKind::Laptop => Icons::Laptop,
        MachineKind::MacMini => Icons::HardDrive,
        MachineKind::MacStudio => Icons::Computer,
    }
}

/// Which of an environment's expandable areas are open.
#[derive(Clone, Copy, Default)]
struct Expanded {
    details: bool,
    routes: bool,
    permissions: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum Menu {
    Row(String),
    Preference(String),
    Sharing(String),
}

#[derive(Clone, PartialEq, Eq)]
enum Confirm {
    Local,
    Storage,
    Remove(String),
    ForgetLink {
        source: String,
        environment: String,
        label: String,
    },
    UpdateAll(Vec<PlannedUpdate>),
    RemoveRoute {
        environment: String,
        route: String,
        label: String,
        address: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RestartTarget {
    Local,
    Storage,
}

pub struct ConnectionsPanel {
    sandboxes: Entity<SandboxesPanel>,
    cloud: CloudState,
    wide: bool,
    envs: Vec<EnvState>,
    prefs: Prefs,
    balancing: LoadBalancing,
    expanded: HashMap<String, Expanded>,
    menu: Option<Menu>,
    icon_menu: bool,
    confirm: Option<Confirm>,
    removing: Option<String>,
    local_busy: bool,
    local_error: Option<String>,
    storage: StorageSettings,
    storage_busy: bool,
    storage_error: Option<String>,
    /// Tests point the two preferences at a temp home instead of the developer's.
    client_home: Option<std::path::PathBuf>,
    balancing_open: bool,
    sharing_open: bool,
    add: Option<add::AddDialog>,
    rename: Option<rename::RenameDialog>,
    link_dialog: Option<links::LinkDialog>,
    link_batch: Option<links::BatchDialog>,
    links: HashMap<String, LinkList>,
    link_generation: HashMap<String, u64>,
    forgetting: std::collections::HashSet<String>,
    primary_environment_id: Option<String>,
    primary_offers_peer_links: bool,
    primary_direct_endpoints: Vec<String>,
    pending: HashMap<u64, Pending>,
    route_drag: Option<RouteDragState>,
    pairing_route: Option<String>,
    map_view: bool,
    map_selection: Option<String>,
    _sandboxes_subscription: Subscription,
}

impl gpui::EventEmitter<Notice> for ConnectionsPanel {}
impl gpui::EventEmitter<ConnectionsEvent> for ConnectionsPanel {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ConnectionsEvent {
    OpenSandboxes(String),
}

#[derive(Clone)]
pub(super) enum Pending {
    Rename,
    PairDirect,
    Icon {
        environment: String,
        previous: MachineKind,
    },
    LinkList {
        source: String,
        generation: u64,
    },
    ForgetLink {
        source: String,
        environment: String,
        label: String,
    },
    LinkMint,
    LinkThrough,
    LinkCreate,
    LinkBackMint,
    LinkBackLink,
    BatchMint {
        machine: String,
    },
    BatchLink {
        machine: String,
    },
    BatchBackMint {
        machine: String,
    },
    BatchBackLink {
        machine: String,
    },
}

#[derive(Clone)]
struct RouteDrag {
    route: String,
}

struct RouteDragState {
    environment: String,
    route: String,
    last_y: Option<f32>,
}

impl Render for RouteDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.route.clone())
    }
}

impl ConnectionsPanel {
    pub fn new(sandboxes: Entity<SandboxesPanel>, cx: &mut Context<Self>) -> Self {
        let sandboxes_subscription = cx.observe(&sandboxes, |_, _, cx| cx.notify());
        let mut changes = cloud::service().subscribe();
        let state = changes.borrow_and_update().clone();
        if !cfg!(test) {
            cx.spawn(async move |this, cx| {
                while changes.changed().await.is_ok() {
                    let state = changes.borrow_and_update().clone();
                    if this
                        .update(cx, |panel, cx| {
                            panel.cloud = state;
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
        let mut envs = environment_state::subscribe();
        if !cfg!(test) {
            let mut discovery = crate::environments::subscribe_connect_discovery();
            let mut maintenance = server_maintenance::subscribe();
            cx.spawn(async move |this, cx| {
                while maintenance.changed().await.is_ok() {
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                while discovery.changed().await.is_ok() {
                    if this.update(cx, |panel, cx| panel.refresh(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                while envs.changed().await.is_ok() {
                    if this.update(cx, |panel, cx| panel.refresh(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            // The "retrying in Ns" clause counts down; nothing else here moves on its own.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let alive = this.update(cx, |panel, cx| {
                        if panel.envs.iter().any(|env| env.retry_at_ms.is_some()) {
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        Self {
            cloud: state,
            wide: true,
            envs: environment_state::snapshot(),
            prefs: environment_prefs::load(),
            balancing: LoadBalancing::load(),
            expanded: HashMap::new(),
            menu: None,
            icon_menu: false,
            confirm: None,
            removing: None,
            local_busy: false,
            local_error: None,
            storage: client_storage::storage_settings(),
            storage_busy: false,
            storage_error: None,
            client_home: None,
            balancing_open: false,
            sharing_open: false,
            add: None,
            rename: None,
            link_dialog: None,
            link_batch: None,
            links: HashMap::new(),
            link_generation: HashMap::new(),
            forgetting: std::collections::HashSet::new(),
            primary_environment_id: None,
            primary_offers_peer_links: false,
            primary_direct_endpoints: Vec::new(),
            pending: HashMap::new(),
            route_drag: None,
            pairing_route: None,
            map_view: false,
            map_selection: None,
            sandboxes,
            _sandboxes_subscription: sandboxes_subscription,
        }
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    /// The attached server's real environment id, so a link can name `primary`.
    pub fn set_primary_environment_id(&mut self, id: String, cx: &mut Context<Self>) {
        if self.primary_environment_id.as_deref() != Some(id.as_str()) {
            self.primary_environment_id = Some(id);
            self.set_primary_link_host(false, cx);
            cx.notify();
        }
    }

    pub fn set_primary_link_host(&mut self, offered: bool, cx: &mut Context<Self>) {
        if self.primary_offers_peer_links != offered {
            self.primary_offers_peer_links = offered;
            if !offered {
                self.links.remove("primary");
                self.link_generation.remove("primary");
                self.pending.retain(|_, pending| {
                    !matches!(pending, Pending::LinkList { source, .. } if source == "primary")
                });
            }
            cx.notify();
        }
    }

    /// The attached environment's advertised direct endpoints, for link-back and peer links.
    pub fn set_primary_link_endpoints(&mut self, endpoints: Vec<String>, cx: &mut Context<Self>) {
        if self.primary_direct_endpoints != endpoints {
            self.primary_direct_endpoints = endpoints;
            cx.notify();
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.envs = environment_state::snapshot();
        self.prefs = environment_prefs::load();
        self.storage = self.current_storage();
        cx.notify();
    }

    fn current_storage(&self) -> StorageSettings {
        self.client_home
            .as_deref()
            .map(client_storage::storage_settings_in)
            .unwrap_or_else(client_storage::storage_settings)
    }

    fn local_enabled(&self) -> bool {
        self.client_home
            .as_deref()
            .map(client_storage::local_environment_enabled_in)
            .unwrap_or_else(client_storage::local_environment_enabled)
    }

    fn write_local_enabled(&self, enabled: bool) -> Result<(), String> {
        match self.client_home.as_deref() {
            Some(home) => client_storage::write_local_environment_to(
                &home.join("client-settings.json"),
                enabled,
            ),
            None => client_storage::set_local_environment_enabled(enabled),
        }
    }

    fn write_storage_mode(&self, mode: StorageMode) -> Result<(), String> {
        match self.client_home.as_deref() {
            Some(home) => {
                client_storage::write_storage_mode_to(&home.join("client-storage.json"), mode)
            }
            None => client_storage::set_storage_mode(mode),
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

    fn start_environment_update(&mut self, environment_id: &str, cx: &mut Context<Self>) {
        let Some(env) = self
            .envs
            .iter()
            .find(|env| env.id == environment_id)
            .cloned()
        else {
            return;
        };
        if env.phase != Phase::Connected
            || !env.permission.grants(ScopeRequirement::EnvironmentMaintain)
        {
            return;
        }
        let Some(machine) = server_maintenance::get(environment_id) else {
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
        let Some(sender) = crate::environments::sender(environment_id) else {
            return;
        };
        let _ = server_maintenance::start_update(
            UpdateRequest {
                environment_id: environment_id.to_owned(),
                target_version: mismatch.client_version,
                channel: None,
                target_database_migration: None,
                allow_track_crossing: false,
            },
            sender,
        );
        cx.notify();
    }

    fn update_action(&self, env: &EnvState, view: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        if env.phase != Phase::Connected
            || !env.permission.grants(ScopeRequirement::EnvironmentMaintain)
        {
            return None;
        }
        let machine = server_maintenance::get(&env.id)?;
        let mismatch = server_maintenance::resolve_version_mismatch(
            machine.descriptor.server_version.as_deref(),
            server_maintenance::client_server_version(),
        )?;
        if machine.update.is_running()
            || !machine.descriptor.supports_client_update()
            || machine
                .descriptor
                .client_update_denial(&mismatch.client_version)
                .is_some()
            || server_maintenance::crosses_release_track(
                &mismatch.server_version,
                &mismatch.client_version,
            )
        {
            return None;
        }
        let label = if machine.update.is_failed() {
            "Retry update"
        } else {
            "Update"
        };
        let (view, id) = (view.clone(), env.id.clone());
        Some(
            xs_button(eid("env-update", &env.id), Variant::Outline, true, cx)
                .debug_selector({
                    let id = env.id.clone();
                    move || format!("env-update-{id}")
                })
                .child(label)
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.start_environment_update(&id, cx));
                })
                .into_any_element(),
        )
    }

    fn update_progress(state: &UpdateState, cx: &App) -> Option<AnyElement> {
        let theme = Tokens::of(cx);
        match state {
            UpdateState::Idle => None,
            UpdateState::Running { stage, .. } => Some(
                div()
                    .debug_selector(|| "env-update-progress".to_owned())
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.muted_foreground)
                    .child(stage.label())
                    .into_any_element(),
            ),
            UpdateState::Failed { message, .. } => Some(
                div()
                    .debug_selector(|| "env-update-failed".to_owned())
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.destructive)
                    .child(message.clone())
                    .into_any_element(),
            ),
        }
    }

    fn update_all_button(&self, view: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        let machines: Vec<_> = self
            .envs
            .iter()
            .filter_map(|env| server_maintenance::get(&env.id))
            .collect();
        let updates = server_maintenance::plan_updates(
            &machines,
            server_maintenance::client_server_version(),
        )
        .updates;
        if updates.is_empty() {
            return None;
        }
        let count = updates.len();
        let view = view.clone();
        Some(
            xs_button("update-all-environments", Variant::GhostMuted, true, cx)
                .child(
                    crate::localization::format_count(
                        "fde0b8ee0bfb8838",
                        "count",
                        count as u64,
                        &[],
                    )
                    .unwrap_or_else(|| tr("Update all")),
                )
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.confirm = Some(Confirm::UpdateAll(updates.clone()));
                        cx.notify();
                    });
                })
                .into_any_element(),
        )
    }

    fn execute_update_all(&mut self, updates: Vec<PlannedUpdate>, cx: &mut Context<Self>) {
        for update in updates {
            let Some(sender) = crate::environments::sender(&update.environment_id) else {
                continue;
            };
            let _ = server_maintenance::start_update(
                UpdateRequest {
                    environment_id: update.environment_id,
                    target_version: update.target_version,
                    channel: update.channel,
                    target_database_migration: update.target_database_migration,
                    allow_track_crossing: update.allow_track_crossing,
                },
                sender,
            );
        }
        self.confirm = None;
        cx.notify();
    }

    fn open_menu(&mut self, menu: Option<Menu>, cx: &mut Context<Self>) {
        self.menu = menu;
        self.icon_menu = false;
        cx.notify();
    }

    /// Escape: a menu, then the add dialog or a confirmation. Returns whether it closed one.
    pub fn close_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.take().is_some() {
            self.icon_menu = false;
            cx.notify();
            return true;
        }
        if self.add.is_some() {
            if !self.add.as_ref().is_some_and(|add| add.busy) {
                self.add = None;
                cx.notify();
            }
            return true;
        }
        if self.rename.is_some() {
            if !self.rename.as_ref().is_some_and(|rename| rename.busy) {
                self.rename = None;
                cx.notify();
            }
            return true;
        }
        if let Some(dialog) = &self.link_dialog {
            if !dialog.busy {
                self.link_dialog = None;
                cx.notify();
            }
            return true;
        }
        if let Some(dialog) = &self.link_batch {
            if !dialog.busy() {
                self.link_batch = None;
                cx.notify();
            }
            return true;
        }
        if self.confirm.is_some() && !self.local_busy && self.removing.is_none() {
            self.confirm = None;
            self.local_error = None;
            self.storage_error = None;
            cx.notify();
            return true;
        }
        false
    }

    fn toggle(&mut self, id: &str, edit: impl FnOnce(&mut Expanded), cx: &mut Context<Self>) {
        edit(self.expanded.entry(id.to_owned()).or_default());
        cx.notify();
    }

    fn set_enabled(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        environment_prefs::set_enabled(id, enabled);
        self.refresh(cx);
    }

    fn set_pinned(&mut self, id: &str, pinned: bool, cx: &mut Context<Self>) {
        environment_prefs::set_pinned(id, pinned);
        self.refresh(cx);
    }

    fn move_route(&mut self, environment: &str, route: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(env) = self.envs.iter().find(|env| env.id == environment) else {
            return;
        };
        let prefs = environment_prefs::load();
        let mut order: Vec<String> = presentation::routes_with_prefs(env, &prefs)
            .iter()
            .map(|route| route.id.to_owned())
            .collect();
        let Some(position) = order.iter().position(|id| id == route) else {
            return;
        };
        let target = (position as isize + delta).clamp(0, order.len() as isize - 1) as usize;
        if target == position {
            return;
        }
        order.swap(position, target);
        environment_prefs::set_route_order(environment, order);
        self.refresh(cx);
    }

    fn drag_route_to(&mut self, y: f32, cx: &mut Context<Self>) {
        let Some(state) = &self.route_drag else {
            return;
        };
        let (environment, route, last_y) =
            (state.environment.clone(), state.route.clone(), state.last_y);
        let Some(last_y) = last_y else {
            if let Some(state) = &mut self.route_drag {
                state.last_y = Some(y);
            }
            return;
        };
        let steps = ((y - last_y) / ROUTE_ROW_HEIGHT).trunc() as isize;
        if steps == 0 {
            return;
        }
        if let Some(state) = &mut self.route_drag {
            state.last_y = Some(last_y + steps as f32 * ROUTE_ROW_HEIGHT);
        }
        self.move_route(&environment, &route, steps, cx);
    }

    /// `EnvironmentIconMenu`'s write. `null` restores the detected machine.
    fn set_icon(&mut self, environment: &str, kind: MachineKind, cx: &mut Context<Self>) {
        let Some(env) = environment_state::get(environment) else {
            return;
        };
        if icon_block(&env).is_some() {
            return;
        }
        if self.pending.values().any(|pending| {
            matches!(pending, Pending::Icon { environment, .. } if environment == &env.id)
        }) {
            return;
        }
        let detected = env.detected_machine.unwrap_or(MachineKind::Server);
        let value = if kind == detected {
            serde_json::Value::Null
        } else {
            serde_json::json!(kind.wire())
        };
        let Some(sender) = crate::environments::sender(&env.id) else {
            self.notice(
                "Could not change the icon",
                Some(
                    crate::localization::settings_text(
                        "Connect to this environment to change its icon.",
                    )
                    .into(),
                ),
                true,
                cx,
            );
            return;
        };
        let token = next_token();
        let action = crate::connection::Action::Call {
            token,
            call: crate::connection::Call::UpdateSettings,
            payload: serde_json::json!({ "patch": { "environmentIcon": value } }),
        };
        if sender.try_send(action).is_err() {
            self.notice(
                "Could not change the icon",
                Some(
                    crate::localization::settings_text("This environment is not connected.").into(),
                ),
                true,
                cx,
            );
            return;
        }
        let previous = env.machine;
        environment_state::update(&env.id, |state| state.machine = kind);
        self.pending.insert(
            token,
            Pending::Icon {
                environment: env.id.clone(),
                previous,
            },
        );
        self.menu = None;
        self.icon_menu = false;
        self.refresh(cx);
    }

    /// Removes one route, leaving the other route entries and the live session alone.
    fn remove_route(&mut self, environment: &str, route: &str, cx: &mut Context<Self>) {
        let Some(env) = self.envs.iter().find(|env| env.id == environment).cloned() else {
            return;
        };
        let prefs = environment_prefs::load();
        let visible = presentation::routes_with_prefs(&env, &prefs);
        let signed_in = cloud::service().subscribe().borrow().signed_in;
        let Some(target) = visible.iter().find(|row| row.id == route) else {
            return;
        };
        if !can_remove_route(&env, &visible, &target.id, signed_in) {
            return;
        }
        environment_prefs::remove_route(environment, route);
        environment_state::update(environment, |state| {
            state.refused_route_ids.remove(route);
            if route == "direct" {
                state.direct_url = None;
                state.saved = false;
            }
        });
        if route == "direct" {
            if let Some((store, runtime)) = crate::environments::services() {
                let id = environment.to_owned();
                runtime.spawn(async move {
                    if crate::pairing::forget(&store, &id).await.is_ok() {
                        crate::credentials::mark_credential_changed(&id);
                        crate::environments::retry_now(&id);
                    }
                });
            }
        }
        self.refresh(cx);
    }

    /// `pairRouteDirectly`: the live T3 Connect session mints a code for this learned address,
    /// then the address is paired as this environment and saved as a direct route.
    fn pair_route_direct(
        &mut self,
        env: &EnvState,
        route: &presentation::RouteRow,
        cx: &mut Context<Self>,
    ) {
        if self.pairing_route.is_some() {
            return;
        }
        let Some(sender) = crate::environments::sender(&env.id) else {
            self.notice(
                crate::localization::settings_text("Could not pair directly"),
                Some("Connect to this environment through T3 Connect first.".into()),
                true,
                cx,
            );
            return;
        };
        let token = next_token();
        self.pairing_route = Some(route.id.clone());
        self.pending.insert(token, Pending::PairDirect);
        let action = crate::connection::Action::PairRouteDirect {
            token,
            route_id: route.id.clone(),
            url: route.address.clone(),
        };
        if sender.try_send(action).is_err() {
            self.pending.remove(&token);
            self.pairing_route = None;
            self.notice(
                crate::localization::settings_text("Could not pair directly"),
                Some("The environment's connection is unavailable.".into()),
                true,
                cx,
            );
        }
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: crate::status::CallEvent, cx: &mut Context<Self>) {
        if matches!(event, crate::status::CallEvent::Progress(_)) {
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        match (pending, event) {
            (Pending::Rename, crate::status::CallEvent::Done(_)) => {
                self.rename = None;
            }
            (Pending::Rename, crate::status::CallEvent::Failed(message)) => {
                if let Some(rename) = &mut self.rename {
                    rename.busy = false;
                    rename.error = Some(message.clone());
                }
                self.notice("Could not rename environment", Some(message), true, cx);
            }
            (
                Pending::Icon {
                    environment,
                    previous,
                },
                crate::status::CallEvent::Failed(message),
            ) => {
                environment_state::update(&environment, |state| state.machine = previous);
                self.notice("Could not change the icon", Some(message), true, cx);
            }
            (Pending::Icon { .. }, crate::status::CallEvent::Done(_)) => {}
            (Pending::PairDirect, crate::status::CallEvent::Done(_)) => {
                self.pairing_route = None;
                self.refresh(cx);
            }
            (Pending::PairDirect, crate::status::CallEvent::Failed(message)) => {
                self.pairing_route = None;
                self.notice(
                    crate::localization::settings_text("Could not pair directly"),
                    Some(message.clone()),
                    true,
                    cx,
                );
            }
            (_, crate::status::CallEvent::Progress(_)) => {}
            _ => {}
        }
        cx.notify();
    }

    fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        let Some((store, runtime)) = crate::environments::services() else {
            self.confirm = None;
            cx.notify();
            return;
        };
        self.removing = Some(id.clone());
        cx.notify();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let target = id.clone();
        runtime.spawn(async move {
            let _ = tx.send(crate::pairing::forget(&store, &target).await);
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err("Removal was interrupted.".into()));
            let _ = this.update(cx, |panel, cx| {
                panel.removing = None;
                panel.confirm = None;
                match result {
                    Ok(()) => crate::environments::detach(&id),
                    Err(message) => {
                        panel.notice("Could not remove environment", Some(message), true, cx)
                    }
                }
                panel.refresh(cx);
            });
        })
        .detach();
    }

    fn confirm_local(&mut self, cx: &mut Context<Self>) {
        let enabled = self.local_enabled();
        match self.write_local_enabled(!enabled) {
            Ok(()) => {
                self.local_busy = true;
                cx.notify();
                self.restart_after_change(RestartTarget::Local, cx);
            }
            Err(message) => {
                self.local_busy = false;
                self.local_error = Some(message);
                cx.notify();
            }
        }
    }

    fn confirm_storage(&mut self, cx: &mut Context<Self>) {
        let target = if self.storage.mode.memory_only() {
            StorageMode::Persistent
        } else {
            StorageMode::Memory
        };
        match self.write_storage_mode(target) {
            Ok(()) => {
                self.storage_busy = true;
                cx.notify();
                self.restart_after_change(RestartTarget::Storage, cx);
            }
            Err(message) => {
                self.storage_busy = false;
                self.storage_error = Some(message);
                cx.notify();
            }
        }
    }

    /// Both settings apply on the next launch. Tests observe the request through a hook so they
    /// never spawn another copy of the test binary.
    fn restart_after_change(&mut self, target: RestartTarget, cx: &mut Context<Self>) {
        if client_storage::restart_for_test() || cfg!(test) {
            match target {
                RestartTarget::Local => self.local_busy = false,
                RestartTarget::Storage => self.storage_busy = false,
            }
            self.storage = self.current_storage();
            self.confirm = None;
            cx.notify();
            return;
        }
        client_storage::request_relaunch();
        cx.quit();
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(text),
        );
    }

    /// `Popover` anchored under `trigger`, open while `menu` is the panel's open menu.
    fn popup(
        &self,
        id: impl Into<SharedString>,
        menu: Menu,
        anchor: Anchor,
        trigger: impl IntoElement,
        content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
        view: &Entity<Self>,
    ) -> AnyElement {
        let open = self.menu.as_ref() == Some(&menu);
        let (opened, target) = (view.clone(), menu);
        Popover::new(id.into())
            .anchor(anchor)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |next, _, cx| {
                let menu = target.clone();
                opened.update(cx, |this, cx| {
                    this.open_menu(next.then_some(menu), cx);
                })
            })
            .trigger(PopTrigger::new(trigger))
            .content(move |_, window, cx| content(window, cx))
            .into_any_element()
    }
}

fn eid(prefix: &str, id: &str) -> ElementId {
    ElementId::Name(format!("{prefix}-{id}").into())
}

fn section_label(label: &'static str, id: &'static str, cx: &App) -> AnyElement {
    let theme = Tokens::of(cx);
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .px_3()
        .py(px(6.))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .bg(theme.muted.opacity(0.35))
        .text_color(theme.muted_foreground)
        .child(label)
        .into_any_element()
}

/// A route this app could actually connect through. A relay route needs the account signed in;
/// the direct route needs its saved pairing.
fn route_usable(env: &EnvState, route: &presentation::RouteRow, signed_in: bool) -> bool {
    if route.relay { signed_in } else { env.saved }
}

/// A machine this app can ask to pair with: a direct address and no saved session.
/// A T3 Connect listing is the relay, not an address to pair, and a saved environment adds a route.
fn machine_prefill(env: &EnvState) -> Option<crate::add_environment::MachinePrefill> {
    if env.saved {
        return None;
    }
    if let Some(address) = env.url.strip_prefix("ssh://")
        && let Ok(target) = crate::add_environment::parse_ssh_target(address, "", "")
    {
        return Some(crate::add_environment::MachinePrefill {
            environment_id: env.id.clone(),
            label: env.label.clone(),
            host: None,
            source: crate::add_environment::PrefillSource::Ssh(target),
        });
    }
    let direct = env
        .direct_url
        .clone()
        .or_else(|| (!env.url.is_empty()).then(|| env.url.clone()));
    let relay = env.relay_url.clone().filter(|url| !url.is_empty());
    match (direct, relay) {
        (Some(url), Some(relay_url)) if url != relay_url => {
            Some(crate::add_environment::MachinePrefill {
                environment_id: env.id.clone(),
                label: env.label.clone(),
                host: Some(url),
                source: crate::add_environment::PrefillSource::Direct,
            })
        }
        (_, Some(relay_url)) => Some(crate::add_environment::MachinePrefill {
            environment_id: env.id.clone(),
            label: env.label.clone(),
            host: Some(relay_url),
            source: crate::add_environment::PrefillSource::Relay,
        }),
        (Some(url), None) => Some(crate::add_environment::MachinePrefill {
            environment_id: env.id.clone(),
            label: env.label.clone(),
            host: Some(url),
            source: crate::add_environment::PrefillSource::Direct,
        }),
        (None, None) => None,
    }
}

fn icon_block(env: &EnvState) -> Option<&'static str> {
    if env.phase != Phase::Connected {
        Some("Connect to this environment to change its icon.")
    } else if !env.environment_icon {
        Some("Update T3 Code on this environment to change its icon.")
    } else if !env.permission.grants(ScopeRequirement::SettingsWrite) {
        Some("Your session on this environment cannot change its settings.")
    } else {
        None
    }
}

/// `canRemoveRoute` for the routes GPUI can represent: removing one must leave a route this app
/// can still use.
fn can_remove_route(
    env: &EnvState,
    routes: &[presentation::RouteRow],
    route: &str,
    signed_in: bool,
) -> bool {
    routes
        .iter()
        .any(|other| other.id != route && route_usable(env, other, signed_in))
}

fn small_link(
    id: ElementId,
    label: impl Into<SharedString>,
    open: Option<bool>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = Tokens::of(cx);
    let (muted, foreground) = (theme.muted_foreground, theme.foreground);
    let chevron = open.map(|open| {
        let icon = Icon::new(Icons::ChevronRight).size(px(12.));
        if open {
            icon.rotate(gpui::turns(0.25))
        } else {
            icon
        }
    });
    h_flex()
        .id(id)
        .items_center()
        .gap(px(2.))
        .text_xs()
        .text_color(muted)
        .cursor_pointer()
        .hover(move |style| style.text_color(foreground))
        .child(label.into())
        .children(chevron)
}

impl Render for ConnectionsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let envs = self.envs.clone();
        let cloud = self.cloud.clone();
        let wide = self.wide;

        let local_enabled = self.local_enabled();
        let local = self.local_row(local_enabled, &view, window, cx);
        let storage = self.storage_row(&view, window, cx);
        let this_app = section(tr("This app"), group(vec![storage, local], cx));

        let mut rows: Vec<AnyElement> = Vec::new();
        let any_pinned = envs.iter().any(|env| self.prefs.pinned(&env.id));
        let (pinned, others): (Vec<_>, Vec<_>) =
            envs.iter().partition(|env| self.prefs.pinned(&env.id));
        if any_pinned {
            rows.push(section_label("Pinned", "pinned-environments", cx));
            for env in pinned {
                rows.push(self.env_row(env, &view, window, cx));
            }
            rows.push(section_label(
                "Other environments",
                "other-environments",
                cx,
            ));
        }
        for env in others {
            rows.push(self.env_row(env, &view, window, cx));
        }
        if rows.is_empty() {
            rows.push(self.empty_state(cloud.signed_in, cx));
        }
        let add_button = {
            let view = view.clone();
            xs_button("add-environment", Variant::GhostMuted, true, cx)
                .debug_selector(|| "add-environment".to_owned())
                .child(Icon::new(Icons::Plus).size(px(12.)))
                .child(tr("Add environment"))
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.open_add(None, window, cx))
                })
                .into_any_element()
        };
        let update_all = self.update_all_button(&view, cx);
        let map_toggle = {
            let view = view.clone();
            let (selector, label, next) = if self.map_view {
                ("environments-view-list", "List", false)
            } else {
                ("environments-view-map", "Map", true)
            };
            xs_button(selector, Variant::GhostMuted, true, cx)
                .debug_selector(move || selector.to_owned())
                .child(label)
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.map_view = next;
                        cx.notify();
                    })
                })
                .into_any_element()
        };
        let actions = h_flex()
            .gap_1()
            .child(map_toggle)
            .children(update_all)
            .child(add_button)
            .into_any_element();
        let environments = if self.map_view {
            self.map_section(&view, actions, cx)
        } else {
            section_with_action(tr("Environments"), Some(actions), group(rows, cx))
        };

        let linked = self.linked_sections(&view, window, cx);
        let balancing = self.balancing_card(&envs, &view, window, cx);
        let sharing = self.sharing_card(&envs, &view, window, cx);

        v_flex()
            .gap(px(24.))
            .child(this_app)
            .child(environments)
            .children(linked)
            .children(balancing)
            .children(sharing)
            .child(self.t3_connect(&cloud, wide, cx))
    }
}

impl ConnectionsPanel {
    /// `ClientStorageSetting`: desktop only, with the web's managed and memory-only wording.
    fn storage_row(
        &self,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let memory = self.storage.mode.memory_only();
        let description = if self.storage.managed {
            "Client storage is managed by this app's configuration."
        } else {
            "Keep chat caches and connection credentials in memory. Drafts save on your connected server. Requires restart and reconnecting."
        };
        let disabled = self.storage.managed || self.storage_busy;
        let toggle = {
            let view = view.clone();
            let control = switch(
                "client-storage",
                memory,
                Rc::new(move |_, cx| {
                    if !disabled {
                        view.update(cx, |this, cx| {
                            this.storage_error = None;
                            this.confirm = Some(Confirm::Storage);
                            cx.notify();
                        });
                    }
                }),
                window,
                cx,
            );
            if disabled {
                div().opacity(0.5).child(control).into_any_element()
            } else {
                control
            }
        };
        settings_row(
            tr("Memory-only client storage"),
            tr(description),
            None,
            div()
                .debug_selector(|| "client-storage-switch".to_owned())
                .child(toggle)
                .into_any_element(),
            self.wide,
            cx,
        )
        .debug_selector(|| "client-storage-row".to_owned())
        .into_any_element()
    }

    /// `LocalEnvironmentSetting`: a description and the switch.
    fn local_row(
        &self,
        enabled: bool,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let memory_only = self.storage.mode.memory_only();
        let description = if memory_only {
            "Memory-only client storage uses remote environments. Change client storage to enable a local server."
        } else if enabled {
            "Run agents on this computer. Turn off to use T3 Code only with remote environments."
        } else {
            "Turned off. Agents only run in remote environments."
        };
        let disabled = self.local_busy || memory_only;
        let toggle = {
            let view = view.clone();
            let control = switch(
                "local-environment",
                enabled,
                Rc::new(move |_, cx| {
                    if !disabled {
                        view.update(cx, |this, cx| {
                            this.local_error = None;
                            this.confirm = Some(Confirm::Local);
                            cx.notify();
                        });
                    }
                }),
                window,
                cx,
            );
            if disabled {
                div().opacity(0.5).child(control).into_any_element()
            } else {
                control
            }
        };
        let row = settings_row(
            tr("Local environment"),
            tr(description),
            None,
            div()
                .debug_selector(|| "local-environment-switch".to_owned())
                .child(toggle)
                .into_any_element(),
            self.wide,
            cx,
        )
        .debug_selector(|| "local-environment-row".to_owned());
        let summary = self.sandbox_summary("primary", cx);
        v_flex()
            .child(row)
            .children(summary.map(|summary| div().px_4().pb_3().child(summary)))
            .into_any_element()
    }

    fn map_linked(&self) -> Vec<crate::environment_map::LinkedMachine> {
        let mut linked = Vec::new();
        for (scope, list) in &self.links {
            let Some(links) = list.links() else {
                continue;
            };
            let from_label = self
                .envs
                .iter()
                .find(|env| env.id == *scope)
                .map(|env| env.label.clone())
                .unwrap_or_else(|| "This app".to_owned());
            for link in links {
                linked.push(crate::environment_map::LinkedMachine {
                    environment_id: link.environment_id.clone(),
                    label: link.label.clone(),
                    urls: link.urls.clone(),
                    from_label: from_label.clone(),
                });
            }
        }
        linked
    }

    fn primary_environment(&self) -> Option<EnvState> {
        let id = self.primary_environment_id.clone()?;
        if self.envs.iter().any(|env| env.id == id) {
            return None;
        }
        let label = server_maintenance::get(&id)
            .map(|machine| machine.label)
            .unwrap_or_else(|| "This device".to_owned());
        let mut env = EnvState::new(id, label);
        env.saved = true;
        env.phase = Phase::Connected;
        env.via = Some(Via::Direct);
        env.direct_url = self.primary_direct_endpoints.first().cloned();
        env.direct_endpoints = self.primary_direct_endpoints.clone();
        env.url = env.direct_url.clone().unwrap_or_default();
        env.machine = MachineKind::Desktop;
        Some(env)
    }

    fn map_environment(&self, id: &str) -> Option<EnvState> {
        if let Some(env) = self.envs.iter().find(|env| env.id == id) {
            return Some(env.clone());
        }
        self.primary_environment().filter(|env| env.id == id)
    }

    /// `EnvironmentsMap`: a client node, every known machine, and the selected machine's details.
    fn map_section(
        &self,
        view: &Entity<Self>,
        actions: AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let connect = crate::environments::connect_discovery_snapshot();
        let linked = self.map_linked();
        let mut map_envs = self.envs.clone();
        if let Some(primary) = self.primary_environment() {
            map_envs.push(primary);
        }
        let nodes = crate::environment_map::build(&map_envs, &self.prefs, &connect, &linked);
        let selected =
            crate::environment_map::selection(&nodes, self.map_selection.as_deref()).cloned();
        let mut list = v_flex().gap_2();
        for node in &nodes {
            let is_selected = selected
                .as_ref()
                .is_some_and(|selected| selected.id == node.id);
            list = list.child(self.map_node_card(node, is_selected, view, cx));
        }
        let body = v_flex()
            .gap_3()
            .p_3()
            .child(self.map_client(&nodes, cx))
            .child(
                v_flex()
                    .ml(px(12.))
                    .pl(px(16.))
                    .gap_2()
                    .border_l_1()
                    .border_color(Tokens::of(cx).border)
                    .child(list),
            )
            .children(
                selected
                    .as_ref()
                    .map(|node| self.map_details(node, view, cx)),
            );
        section_with_action(tr("Environments"), Some(actions), body)
    }

    fn map_client(&self, nodes: &[crate::environment_map::MapNode], cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let connected = nodes
            .iter()
            .filter(|node| {
                node.kind == crate::environment_map::NodeKind::Environment
                    && node.status == "Connected"
            })
            .count();
        h_flex()
            .items_center()
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.25))
            .child(Icon::new(Icons::Monitor).size(px(16.)))
            .child(
                v_flex()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("This device")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{connected} of {} environments connected",
                                nodes
                                    .iter()
                                    .filter(|node| {
                                        node.kind == crate::environment_map::NodeKind::Environment
                                    })
                                    .count()
                            )),
                    ),
            )
            .into_any_element()
    }

    fn map_node_card(
        &self,
        node: &crate::environment_map::MapNode,
        selected: bool,
        view: &Entity<Self>,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let icon = match node.kind {
            crate::environment_map::NodeKind::Environment => machine_icon(node.machine),
            crate::environment_map::NodeKind::Connect => Icons::Cloud,
            crate::environment_map::NodeKind::Linked => Icons::ChevronsLeftRightEllipsis,
        };
        let (view, id) = (view.clone(), node.id.clone());
        h_flex()
            .id(eid("map-node", &node.id))
            .debug_selector({
                let id = format!("map-node-{}", node.id);
                move || id.clone()
            })
            .items_center()
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .border_1()
            .cursor_pointer()
            .border_color(if selected {
                theme.primary
            } else {
                theme.border
            })
            .bg(if selected {
                theme.primary.opacity(0.06)
            } else {
                theme.muted.opacity(0.15)
            })
            .child(Icon::new(icon).size(px(16.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(node.label.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if node.tone == Tone::Error {
                                theme.destructive
                            } else {
                                theme.muted_foreground
                            })
                            .truncate()
                            .child(node.status.clone()),
                    ),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                match node.routes.len() {
                    0 => "No routes".to_owned(),
                    1 => "1 route".to_owned(),
                    count => format!("{count} routes"),
                },
            ))
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.map_selection = Some(id.clone());
                    cx.notify();
                })
            })
            .into_any_element()
    }

    fn map_details(
        &self,
        node: &crate::environment_map::MapNode,
        view: &Entity<Self>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let mut body = v_flex().gap_2();
        if !node.linked_from.is_empty() {
            body = body.child(note(
                format!("Linked from {}", node.linked_from.join(", ")),
                cx,
            ));
        }
        match node.kind {
            crate::environment_map::NodeKind::Environment => {
                if let Some(env) = self.map_environment(&node.id) {
                    body = body.child(self.routes_list(&env, &node.routes, view, cx));
                }
            }
            crate::environment_map::NodeKind::Connect
            | crate::environment_map::NodeKind::Linked => {
                if let Some(address) = &node.address {
                    body = body.child(note(address.clone(), cx));
                }
                let source = if node.kind == crate::environment_map::NodeKind::Connect {
                    crate::add_environment::PrefillSource::Relay
                } else {
                    crate::add_environment::PrefillSource::Direct
                };
                let prefill = crate::add_environment::MachinePrefill {
                    environment_id: node.id.clone(),
                    label: node.label.clone(),
                    host: node.address.clone(),
                    source,
                };
                let (view, prefill) = (view.clone(), prefill.clone());
                body = body.child(
                    xs_button("map-add-environment", Variant::Outline, true, cx)
                        .debug_selector(|| "map-add-environment".to_owned())
                        .child(tr("Add environment"))
                        .on_click(move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.open_connect(prefill.clone(), window, cx)
                            })
                        }),
                );
            }
        }
        div()
            .debug_selector(|| "map-details".to_owned())
            .p_3()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(node.label.clone()),
            )
            .child(body)
            .into_any_element()
    }

    fn empty_state(&self, cloud: bool, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let description = if cloud {
            "Click \u{201c}Add environment\u{201d} to pair another environment, or connect one from T3 Connect."
        } else {
            "Click \u{201c}Add environment\u{201d} to pair another environment."
        };
        v_flex()
            .items_center()
            .gap(px(8.))
            .px_4()
            .py(px(32.))
            .text_center()
            .child(
                div()
                    .size(px(40.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme.muted)
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(Icons::ChevronsLeftRightEllipsis).size(px(20.))),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("No saved remote environments")),
            )
            .child(note(description, cx))
            .into_any_element()
    }

    /// `SavedBackendListRow` over `EnvironmentRow`.
    fn env_row(
        &self,
        env: &EnvState,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let id = env.id.clone();
        let enabled_pref = self.prefs.enabled(&id);
        let unsupported = env.phase == Phase::Unsupported;
        let blocked = unsupported && !env.saved;
        let enabled = enabled_pref && !unsupported;
        let expanded = self.expanded.get(&id).copied().unwrap_or_default();
        let removing = self.removing.as_deref() == Some(id.as_str());
        let host = presentation::display_url(&env.url).unwrap_or_else(|| env.label.clone());
        let diag: Option<Diagnosis> = if enabled {
            diagnosis::present(&Input {
                host: host.clone(),
                offline: env.phase == Phase::Offline,
                failure: env.failure.clone(),
                attempt: env.attempt,
                retry_at_ms: env.retry_at_ms,
                via: env.via.unwrap_or(Via::Direct),
                client_version: Some(server_maintenance::client_server_version().to_owned()),
                server_version: env.server_version.clone(),
            })
        } else {
            None
        };
        let (status, tone) = presentation::status(env, enabled_pref);
        let routes = presentation::routes_with_prefs(env, &self.prefs);
        let subtitle = presentation::subtitle(env, enabled_pref, diag.is_some());
        let maintenance = server_maintenance::get(&env.id);
        let mismatch = maintenance.as_ref().and_then(|machine| {
            server_maintenance::resolve_version_mismatch(
                machine.descriptor.server_version.as_deref(),
                server_maintenance::client_server_version(),
            )
        });

        let title = h_flex().items_center().gap_2().min_w_0().child(
            div()
                .text_sm()
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .child(env.label.clone()),
        );

        let mut line = h_flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(4.))
            .text_xs()
            .line_height(px(16.))
            .text_color(if tone == Tone::Error && diag.is_none() {
                theme.destructive
            } else {
                theme.muted_foreground
            })
            .child(div().min_w_0().truncate().child(subtitle));
        if enabled && let Some(mismatch) = &mismatch {
            line = line
                .child("\u{b7}")
                .child(div().child(mismatch.server_version.clone()));
        }
        if !routes.is_empty() {
            let click = {
                let (view, id) = (view.clone(), id.clone());
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    view.update(cx, |this, cx| {
                        this.toggle(&id, |e| e.routes = !e.routes, cx)
                    })
                }
            };
            line = line.child("\u{b7}").child(
                small_link(
                    eid("routes", &id),
                    presentation::routes_button_label(routes.len()),
                    Some(expanded.routes),
                    cx,
                )
                .on_click(click)
                .debug_selector({
                    let id = id.clone();
                    move || format!("routes-{id}")
                }),
            );
        }
        let click = {
            let (view, id) = (view.clone(), id.clone());
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.toggle(&id, |e| e.permissions = !e.permissions, cx)
                })
            }
        };
        line = line.child("\u{b7}").child(
            small_link(
                eid("permissions", &id),
                "Permissions",
                Some(expanded.permissions),
                cx,
            )
            .on_click(click)
            .debug_selector({
                let id = id.clone();
                move || format!("permissions-{id}")
            }),
        );

        let summary = diag
            .as_ref()
            .map(|diag| self.diagnosis_summary(env, diag, expanded.details, view, cx));

        let mut detail = v_flex().gap_0();
        if let (true, Some(diag)) = (expanded.details, &diag) {
            detail = detail.child(self.diagnosis_panel(env, &host, diag, view, cx));
        }
        if expanded.routes && !routes.is_empty() {
            detail = detail.child(self.routes_list(env, &routes, view, cx));
        }
        if expanded.permissions {
            detail = detail.child(self.permissions(env, routes.len() > 1, cx));
        }

        let pin = {
            let (view, target) = (view.clone(), id.clone());
            let pinned = self.prefs.pinned(&id);
            icon_button(eid("env-pin", &id), Variant::GhostMuted, !removing, cx)
                .size(px(24.))
                .debug_selector({
                    let id = id.clone();
                    move || format!("env-pin-{id}")
                })
                .child(Icon::new(Icons::Pin).size(px(14.)).text_color(if pinned {
                    theme.foreground
                } else {
                    theme.muted_foreground.opacity(0.55)
                }))
                .when(!removing, |pin| {
                    pin.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.set_pinned(&target, !pinned, cx))
                    })
                })
        };

        let toggle = {
            let (view, target) = (view.clone(), id.clone());
            let on = enabled;
            let control = switch(
                eid("env-switch", &id),
                enabled,
                Rc::new(move |_, cx| {
                    if !blocked && !removing {
                        view.update(cx, |this, cx| this.set_enabled(&target, !on, cx))
                    }
                }),
                window,
                cx,
            );
            div()
                .debug_selector({
                    let id = id.clone();
                    move || format!("env-switch-{id}")
                })
                .when(blocked || removing, |control| control.opacity(0.5))
                .child(control)
        };

        let connect = machine_prefill(env).map(|prefill| {
            let view = view.clone();
            xs_button(eid("connect", &id), Variant::Outline, !removing, cx)
                .debug_selector({
                    let id = id.clone();
                    move || format!("connect-{id}")
                })
                .child(tr("Add environment"))
                .when(!removing, |button| {
                    button.on_click(move |_, window, cx| {
                        let prefill = prefill.clone();
                        view.update(cx, |this, cx| this.open_connect(prefill, window, cx))
                    })
                })
        });
        let menu_trigger = icon_button(eid("env-menu", &id), Variant::GhostMuted, !removing, cx)
            .size(px(24.))
            .debug_selector({
                let id = id.clone();
                move || format!("env-menu-{id}")
            })
            .child(Icon::new(Icons::Ellipsis).size(px(16.)));
        let menu = self.row_menu(env, menu_trigger, view);
        let update = self.update_action(env, view, cx);

        let top = h_flex()
            .items_start()
            .gap(px(12.))
            .child(
                div()
                    .mt(px(2.))
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .when(!enabled, |icon| icon.opacity(0.6))
                    .child(Icon::new(machine_icon(env.machine)).size(px(ICON_SIZE))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .child(line)
                    .children(summary),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .children(connect)
                    .children(update)
                    .child(pin)
                    .child(toggle)
                    .child(menu),
            );
        let summary = self.sandbox_summary(&id, cx);
        let _ = status;
        let update_progress = maintenance
            .as_ref()
            .and_then(|machine| Self::update_progress(&machine.update, cx));
        v_flex()
            .debug_selector({
                let id = id.clone();
                move || format!("environment-row-{id}")
            })
            .px_3()
            .py(px(10.))
            .child(top)
            .children(update_progress.map(|progress| div().ml(px(ICON_SIZE + 12.)).child(progress)))
            .children(summary)
            .when(
                expanded.details || expanded.routes || expanded.permissions,
                |row| row.child(div().ml(px(ICON_SIZE + 12.)).child(detail)),
            )
            .into_any_element()
    }

    /// `ConnectionDiagnosisSummary`.
    fn diagnosis_summary(
        &self,
        env: &EnvState,
        diag: &Diagnosis,
        open: bool,
        view: &Entity<Self>,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let retry = diagnosis::retry_text(env.retry_at_ms, crate::auth::now_ms());
        let click = {
            let (view, id) = (view.clone(), env.id.clone());
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.toggle(&id, |e| e.details = !e.details, cx)
                })
            }
        };
        let mut second = h_flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(4.))
            .text_xs()
            .line_height(px(16.))
            .text_color(theme.muted_foreground);
        if let Some(retry) = retry {
            second = second.child(retry).child("\u{b7}");
        }
        if env.attempt > 0 {
            second = second
                .child(format!("attempt {}", env.attempt))
                .child("\u{b7}");
        }
        second = second.child(
            small_link(eid("details", &env.id), "Details", Some(open), cx)
                .on_click(click)
                .debug_selector({
                    let id = env.id.clone();
                    move || format!("details-{id}")
                }),
        );
        v_flex()
            .child(
                div()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.destructive)
                    .child(diag.headline.clone()),
            )
            .child(second)
            .into_any_element()
    }

    /// The Details area: hops, what to try, the key/value facts and the buttons.
    fn diagnosis_panel(
        &self,
        env: &EnvState,
        host: &str,
        diag: &Diagnosis,
        view: &Entity<Self>,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let hops = diag.hops.iter().map(|hop| {
            let (mark, color, note_text) = match hop.result {
                HopResult::Ok => ("\u{2713}", theme.foreground, None),
                HopResult::Failed => ("\u{2715}", theme.destructive, Some("Failed")),
                HopResult::Unchecked => ("\u{2013}", theme.muted_foreground, Some("Not checked")),
            };
            h_flex()
                .items_start()
                .gap_2()
                .child(div().w(px(12.)).text_color(color).child(mark))
                .child(div().text_color(color).child(hop.label.clone()))
                .children(
                    note_text.map(|text| div().text_color(theme.muted_foreground).child(text)),
                )
        });
        let steps = v_flex()
            .gap(px(4.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("What to try")),
            )
            .children(diag.steps.iter().enumerate().map(|(index, step)| {
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .w(px(16.))
                            .text_color(theme.muted_foreground)
                            .child(format!("{}.", index + 1)),
                    )
                    .child(div().flex_1().child(step.clone()))
            }))
            .children(diag.more_info_url.clone().map(|url| {
                div()
                    .id(eid("more-info", &env.id))
                    .cursor_pointer()
                    .underline()
                    .child(tr("More info"))
                    .on_click(move |_, _, _| cloud::open_in_browser(&url))
            }));
        let facts = v_flex()
            .gap(px(2.))
            .font_family("monospace")
            .children(diag.facts.iter().map(|(key, value)| {
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .w(px(112.))
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground)
                            .child(key.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(theme.foreground)
                            .child(value.clone()),
                    )
            }));
        let copy = {
            let (view, text) = (view.clone(), diagnosis::text(host, diag));
            xs_button(eid("copy-diagnostics", &env.id), Variant::Outline, true, cx)
                .child(tr("Copy diagnostics"))
                .on_click(move |_, _, cx| {
                    let text = text.clone();
                    view.update(cx, |this, cx| this.copy(text, cx))
                })
        };
        let relay_only = env.via == Some(Via::Relay)
            && !presentation::routes(env).iter().any(|route| !route.relay);
        let add_direct = relay_only.then(|| {
            let (view, id, label) = (view.clone(), env.id.clone(), env.label.clone());
            xs_button(eid("add-direct", &env.id), Variant::Outline, true, cx)
                .child(tr("Add direct route"))
                .on_click(move |_, window, cx| {
                    let target = (id.clone(), label.clone());
                    view.update(cx, |this, cx| this.open_add(Some(target), window, cx))
                })
        });
        v_flex()
            .mt_2()
            .gap_3()
            .border_t_1()
            .border_color(theme.border.opacity(0.5))
            .pt_2()
            .text_xs()
            .line_height(px(16.))
            .child(v_flex().gap(px(4.)).children(hops))
            .child(steps)
            .child(facts)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child({
                        let id = env.id.clone();
                        xs_button(eid("retry-now", &env.id), Variant::Outline, true, cx)
                            .debug_selector({
                                let id = env.id.clone();
                                move || format!("retry-now-{id}")
                            })
                            .child(tr("Retry now"))
                            .on_click(move |_, _, _| crate::environments::retry_now(&id))
                    })
                    .child(copy)
                    .children(add_direct),
            )
            .into_any_element()
    }

    /// `EnvironmentRoutesList`.
    fn routes_list(
        &self,
        env: &EnvState,
        routes: &[presentation::RouteRow],
        view: &Entity<Self>,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let items = routes.iter().enumerate().map(|(index, route)| {
            let mut badges = Vec::new();
            if route.in_use {
                badges.push(
                    div()
                        .px(px(6.))
                        .rounded(px(4.))
                        .text_size(px(10.))
                        .line_height(px(16.))
                        .bg(gpui::Hsla::from(gpui::rgb(0x22c55e)).opacity(0.12))
                        .text_color(gpui::rgb(if theme.dark { 0x4ade80 } else { 0x15803d }))
                        .child(tr("In use")),
                );
            }
            if route.refused {
                badges.push(
                    div()
                        .debug_selector({
                            let id = format!("route-refused-{}-{}", env.id, route.id);
                            move || id.clone()
                        })
                        .px(px(6.))
                        .rounded(px(4.))
                        .text_size(px(10.))
                        .line_height(px(16.))
                        .bg(theme.destructive.opacity(0.08))
                        .text_color(theme.destructive)
                        .child(tr("Sign-in refused")),
                );
            }
            let signed_in = cloud::service().subscribe().borrow().signed_in;
            let removable = can_remove_route(env, routes, &route.id, signed_in);
            let remove = removable.then(|| {
                let (view, environment, route_id) = (view.clone(), env.id.clone(), route.id.clone());
                let (label, address) = (route.label.clone(), route.address.clone());
                icon_button(
                    eid("route-remove", &format!("{}-{route_id}", env.id)),
                    Variant::GhostMuted,
                    true,
                    cx,
                )
                .size(px(22.))
                .debug_selector({
                    let id = format!("route-remove-{}-{route_id}", env.id);
                    move || id.clone()
                })
                .child(Icon::new(Icons::X).size(px(12.)))
                .on_click(move |_, _, cx| {
                    let environment = environment.clone();
                    let route_id = route_id.to_owned();
                    view.update(cx, |this, cx| {
                        this.confirm = Some(Confirm::RemoveRoute {
                            environment,
                            route: route_id,
                            label: label.clone(),
                            address: address.clone(),
                        });
                        cx.notify();
                    })
                })
            });
            let move_button = |up: bool, enabled: bool| {
                let (view, environment) = (view.clone(), env.id.clone());
                let route_id = route.id.to_owned();
                icon_button(
                    eid(
                        if up { "route-up" } else { "route-down" },
                        &format!("{}-{}", env.id, route.id),
                    ),
                    Variant::GhostMuted,
                    enabled,
                    cx,
                )
                .size(px(20.))
                .debug_selector({
                    let id = format!(
                        "route-{}-{}-{}",
                        if up { "up" } else { "down" },
                        env.id,
                        route.id
                    );
                    move || id.clone()
                })
                .child(Icon::new(if up { Icons::ArrowUp } else { Icons::ArrowDown }).size(px(11.)))
                .when(enabled, |button| {
                    button.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.move_route(&environment, &route_id, if up { -1 } else { 1 }, cx)
                        });
                    })
                })
            };
            let grip = {
                let (view, environment, route_id) = (view.clone(), env.id.clone(), route.id.clone());
                let drag = RouteDrag {
                    route: route_id.to_owned(),
                };
                div()
                    .id(eid("route-grip", &format!("{}-{route_id}", env.id)))
                    .debug_selector({
                        let id = format!("route-grip-{}-{route_id}", env.id);
                        move || id.clone()
                    })
                    .cursor_pointer()
                    .on_drag(drag, {
                        let (view, environment, route_id) =
                            (view.clone(), environment.clone(), route_id.to_owned());
                        move |_, _, _, cx| {
                            let (environment, route_id) = (environment.clone(), route_id.clone());
                            let (state_environment, state_route) =
                                (environment.clone(), route_id.clone());
                            view.update(cx, |this, cx| {
                                this.route_drag = Some(RouteDragState {
                                    environment: state_environment,
                                    route: state_route,
                                    last_y: None,
                                });
                                cx.notify();
                            });
                            cx.stop_propagation();
                            cx.new(|_| RouteDrag {
                                route: route_id.clone(),
                            })
                        }
                    })
                    .on_drag_move({
                        let view = view.clone();
                        move |event: &DragMoveEvent<RouteDrag>, _, cx| {
                            let y = f32::from(event.event.position.y);
                            view.update(cx, |this, cx| this.drag_route_to(y, cx));
                        }
                    })
                    .text_color(theme.muted_foreground.opacity(0.4))
                    .child(Icon::new(Icons::GripVertical).size(px(14.)))
            };
            let pair_direct = route.relay_learned.then(|| {
                let busy = self.pairing_route.as_deref() == Some(route.id.as_str());
                let enabled = env.phase == Phase::Connected
                    && env.via == Some(Via::Relay)
                    && env.direct_pairing
                    && self.pairing_route.is_none();
                let (view, environment, route) = (view.clone(), env.clone(), route.clone());
                xs_button(
                    eid("route-pair-direct", &format!("{}-{}", env.id, route.id)),
                    Variant::GhostMuted,
                    enabled,
                    cx,
                )
                .debug_selector({
                    let id = format!("route-pair-direct-{}-{}", env.id, route.id);
                    move || id.clone()
                })
                .child(if busy { crate::localization::settings_text("Pairing…") } else { crate::localization::settings_text("Pair directly") })
                .when(enabled, |button| {
                    button.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.pair_route_direct(&environment, &route, cx)
                        })
                    })
                })
            });
            h_flex()
                .h(px(ROUTE_ROW_HEIGHT))
                .items_center()
                .gap_2()
                .py(px(4.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(route.label.clone()),
                                )
                                .children(badges),
                        )
                        .child(
                            div()
                                .debug_selector({
                                    let id = format!("route-address-{}-{}", env.id, route.id);
                                    move || id.clone()
                                })
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(match route.provenance_label() {
                                    Some(provenance) => {
                                        format!("{} \u{b7} {provenance}", route.address)
                                    }
                                    None => route.address.clone(),
                                }),
                        )
                        .children((route.refused && !route.address.is_empty()).then(|| {
                            div()
                                .debug_selector({
                                    let id = format!("route-refusal-help-{}-{}", env.id, route.id);
                                    move || id.clone()
                                })
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .text_color(theme.muted_foreground)
                                .child(
                                    tr("The host refused this device's sign-in. Pair this address again with Add route."),
                                )
                        })),
                )
                .children(pair_direct)
                .child(move_button(true, index > 0))
                .child(move_button(false, index + 1 < routes.len()))
                .child(grip)
                .children(remove)
                .id(("route", index))
        });
        let add_route = {
            let (view, id, label) = (view.clone(), env.id.clone(), env.label.clone());
            button(eid("add-route", &env.id), Variant::GhostMuted, true, cx)
                .debug_selector({
                    let id = env.id.clone();
                    move || format!("add-route-{id}")
                })
                .h(px(24.))
                .px(px(7.))
                .text_size(px(12.))
                .child(Icon::new(Icons::Plus).size(px(12.)))
                .child(tr("Add route"))
                .on_click(move |_, window, cx| {
                    let target = (id.clone(), label.clone());
                    view.update(cx, |this, cx| this.open_add(Some(target), window, cx))
                })
        };
        v_flex()
            .mt_2()
            .border_t_1()
            .border_color(theme.border.opacity(0.5))
            .py_2()
            .child(v_flex().children(items))
            .child(div().child(add_route))
            .into_any_element()
    }

    /// `SessionPermissions`.
    fn permissions(&self, env: &EnvState, route_context: bool, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let body = match (env.phase, &env.permission) {
            (Phase::Connected, PermissionState::Known(grants)) if grants.authenticated() => {
                let intro = if route_context {
                    "These permissions apply to your active route. Other routes may have different permissions."
                } else {
                    "These permissions apply to this client\u{2019}s current connection."
                };
                v_flex()
                    .gap_3()
                    .child(div().text_color(theme.muted_foreground).child(intro))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(24.))
                            .gap_y(px(8.))
                            .children(SCOPES.iter().map(|(title, scope)| {
                                let granted = grants.grants_named(scope);
                                h_flex()
                                    .w(px(260.))
                                    .items_start()
                                    .justify_between()
                                    .gap_3()
                                    .child(div().child(*title))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "permission-{}",
                                                scope.replace(':', "-")
                                            )))
                                            .debug_selector({
                                                let selector = format!(
                                                    "permission-{}-{}",
                                                    scope.replace(':', "-"),
                                                    if granted { "allowed" } else { "not-granted" }
                                                );
                                                move || selector.clone()
                                            })
                                            .flex_shrink_0()
                                            .text_color(theme.muted_foreground)
                                            .child(if granted {
                                                crate::localization::settings_text("Allowed")
                                            } else {
                                                crate::localization::settings_text("Not granted")
                                            }),
                                    )
                            })),
                    )
                    .into_any_element()
            }
            (Phase::Connected, PermissionState::Known(_)) => div()
                .text_color(theme.muted_foreground)
                .child(tr(
                    "This environment did not accept your session. Reconnect to try again.",
                ))
                .into_any_element(),
            (Phase::Connected, PermissionState::Unknown) => div()
                .text_color(theme.muted_foreground)
                .child(tr("Checking permissions\u{2026}"))
                .into_any_element(),
            _ => div()
                .text_color(theme.muted_foreground)
                .child(tr(
                    "Connect to this environment to view this session\u{2019}s permissions.",
                ))
                .into_any_element(),
        };
        div()
            .mt_2()
            .border_t_1()
            .border_color(theme.border.opacity(0.5))
            .py_3()
            .text_xs()
            .line_height(px(16.))
            .child(body)
            .into_any_element()
    }

    /// The row's "..." menu.
    fn row_menu(
        &self,
        env: &EnvState,
        trigger: impl IntoElement,
        view: &Entity<Self>,
    ) -> AnyElement {
        let env = env.clone();
        let menu = Menu::Row(env.id.clone());
        let icon_open = self.icon_menu;
        let expanded = self.expanded.get(&env.id).copied().unwrap_or_default();
        let routes = presentation::routes_with_prefs(&env, &self.prefs);
        let mcp = presentation::mcp_url(&env);
        let trace = env
            .failure
            .as_ref()
            .and_then(|failure| failure.trace_id.clone());
        let removable = env.saved;
        let icon_lock = icon_block(&env);
        let pinned = self.prefs.pinned(&env.id);
        let panel = view.clone();
        self.popup(
            eid("env-menu-popup", &env.id).to_string(),
            menu,
            Anchor::TopRight,
            trigger,
            move |_, cx| {
                let theme = Tokens::of(cx);
                let mut items = popup_shell(cx).w(px(224.)).p_1();
                let pin_label = if pinned { "Unpin" } else { "Pin" };
                let pin_item = {
                    let panel = panel.clone();
                    let id = env.id.clone();
                    menu_item(eid("menu-pin", &env.id), pin_label, false, cx)
                        .debug_selector({
                            let id = env.id.clone();
                            move || format!("menu-pin-{id}")
                        })
                        .child(
                            Icon::new(if pinned {
                                Icons::PinOff
                            } else {
                                Icons::Pin
                            })
                            .size(px(14.)),
                        )
                        .on_click(move |_, _, cx| {
                            panel.update(cx, |this, cx| {
                                this.set_pinned(&id, !pinned, cx);
                                this.open_menu(None, cx);
                            })
                        })
                };
                items = items.child(pin_item);
                let toggle_icon = {
                    let panel = panel.clone();
                    menu_item(eid("menu-icon", &env.id), "Icon", false, cx)
                        .debug_selector({
                            let id = env.id.clone();
                            move || format!("menu-icon-{id}")
                        })
                        .justify_between()
                        .child(Icon::new(Icons::ChevronRight).size(px(14.)))
                        .on_click(move |_, _, cx| {
                            panel.update(cx, |this, cx| {
                                this.icon_menu = !this.icon_menu;
                                cx.notify();
                            })
                        })
                };
                items = items.child(toggle_icon);
                if icon_open {
                    if let Some(lock) = icon_lock {
                        items = items
                            .child(div().px_2().py_1().text_xs().text_color(theme.muted_foreground).child(lock))
                            .child(div().h(px(1.)).my_1().bg(theme.border.opacity(0.5)));
                    }
                    let detected_kind = env.detected_machine.unwrap_or(MachineKind::Server);
                    for (kind, label) in MACHINES {
                        let detected = kind == detected_kind;
                        let selected = kind == env.machine;
                        let enabled = icon_lock.is_none();
                        let panel = panel.clone();
                        let environment = env.id.clone();
                        items = items.child(
                            h_flex()
                                .id((SharedString::from(format!("icon-{}-{}", env.id, kind.wire())), 0usize))
                                .debug_selector({
                                    let id = format!("icon-{}-{}", env.id, kind.wire());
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
                                    row.cursor_pointer().hover(|style| {
                                        style.bg(theme.accent)
                                    })
                                })
                                .when(!enabled, |row| row.opacity(0.64))
                                .child(Icon::new(machine_icon(kind)).size(px(14.)))
                                .child(label)
                                .when(detected, |row| {
                                    row.child(
                                        div().text_xs().text_color(theme.muted_foreground).child(
                                            if env.detected_machine.is_some() {
                                                "detected"
                                            } else {
                                                "default"
                                            },
                                        ),
                                    )
                                })
                                .when(enabled, |row| {
                                    row.on_click(move |_, _, cx| {
                                        panel.update(cx, |this, cx| {
                                            this.set_icon(&environment, kind, cx)
                                        })
                                    })
                                }),
                        );
                    }
                    items = items.child(div().h(px(1.)).my_1().bg(theme.border.opacity(0.5)));
                }
                items = items.child({
                    let panel = panel.clone();
                    let environment = env.clone();
                    menu_item(eid("menu-rename", &env.id), "Rename…", false, cx)
                        .debug_selector({
                            let id = env.id.clone();
                            move || format!("menu-rename-{id}")
                        })
                        .child(Icon::new(Icons::SquarePen).size(px(14.)))
                        .on_click(move |_, window, cx| {
                            panel.update(cx, |this, cx| {
                                this.open_rename(&environment, window, cx)
                            })
                        })
                });
                if !routes.is_empty() {
                    let panel = panel.clone();
                    let id = env.id.clone();
                    let label = if expanded.routes { "Hide routes" } else { "Routes" };
                    items = items.child(
                        menu_item(eid("menu-routes", &env.id), label, false, cx)
                            .child(Icon::new(Icons::Route).size(px(14.)))
                            .on_click(move |_, _, cx| {
                                panel.update(cx, |this, cx| {
                                    this.toggle(&id, |e| e.routes = !e.routes, cx);
                                    this.open_menu(None, cx);
                                })
                            }),
                    );
                }
                if let Some(url) = mcp.clone() {
                    let panel = panel.clone();
                    items = items.child(menu_item(eid("menu-mcp", &env.id), "Copy MCP URL", false, cx).on_click(
                        move |_, _, cx| {
                            let url = url.clone();
                            panel.update(cx, |this, cx| {
                                this.copy(url.clone(), cx);
                                this.notice(
                                    crate::localization::settings_text("MCP URL copied"),
                                    Some(format!("Add it to an agent, e.g. claude mcp add --transport http t3 {url}")),
                                    false,
                                    cx,
                                );
                                this.open_menu(None, cx);
                            })
                        },
                    ));
                }
                if let Some(trace) = trace.clone() {
                    let panel = panel.clone();
                    items = items.child(menu_item(eid("menu-trace", &env.id), "Copy trace ID", false, cx).on_click(
                        move |_, _, cx| {
                            let trace = trace.clone();
                            panel.update(cx, |this, cx| {
                                this.copy(trace, cx);
                                this.open_menu(None, cx);
                            })
                        },
                    ));
                }
                if removable {
                    let panel = panel.clone();
                    let id = env.id.clone();
                    items = items
                        .child(div().h(px(1.)).my_1().bg(theme.border.opacity(0.5)))
                        .child(
                            menu_item(eid("menu-remove", &env.id), "Remove from this device\u{2026}", true, cx)
                                .on_click(move |_, _, cx| {
                                    panel.update(cx, |this, cx| {
                                        this.confirm = Some(Confirm::Remove(id.clone()));
                                        this.open_menu(None, cx);
                                    })
                                }),
                        );
                }
                items.into_any_element()
            },
            view,
        )
    }

    /// `EnvironmentSandboxSummary`: the native and broker count lines below an environment,
    /// hidden until their capabilities are known and readable.
    fn sandbox_summary(&self, environment: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let native = self
            .sandboxes
            .read(cx)
            .environment_summary(environment, cx)
            .map(|summary| {
                let details = summary.pools_label().into_iter().collect();
                self.sandbox_summary_line(
                    environment,
                    "environment-sandbox-summary",
                    summary.label(),
                    details,
                    cx,
                )
            });
        let broker = self
            .sandboxes
            .read(cx)
            .broker_environment_summary(environment, cx)
            .map(|summary| {
                let details = match &summary {
                    BrokerEnvironmentSummary::Available(summary) => {
                        let mut details = vec![summary.running_label()];
                        if let Some(unknown) = summary.unknown_label() {
                            details.push(unknown);
                        }
                        details
                    }
                    BrokerEnvironmentSummary::Unavailable => Vec::new(),
                };
                self.sandbox_summary_line(
                    environment,
                    "environment-broker-summary",
                    summary.label(),
                    details,
                    cx,
                )
            });
        if native.is_none() && broker.is_none() {
            return None;
        }
        Some(
            v_flex()
                .gap_1()
                .children(native)
                .children(broker)
                .into_any_element(),
        )
    }

    fn sandbox_summary_line(
        &self,
        environment: &str,
        id: &str,
        label: String,
        details: Vec<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let target = environment.to_owned();
        let view = cx.entity();
        let selector = format!("{id}-{environment}");
        let link = small_link(eid(id, environment), label, None, cx)
            .debug_selector(move || selector.clone())
            .on_click(move |_, _, cx| {
                let target = target.clone();
                view.update(cx, |_, cx| {
                    cx.emit(ConnectionsEvent::OpenSandboxes(target));
                });
            });
        h_flex()
            .pt_1()
            .items_center()
            .gap(px(6.))
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(Icon::new(Icons::Box).size(px(12.)))
            .child(link)
            .children(
                details
                    .into_iter()
                    .map(|detail| div().child(format!("· {detail}"))),
            )
            .into_any_element()
    }

    /// `FoldedSettingsSection`: a closed-by-default card with a title, a summary and an optional
    /// control at the right of the header.
    #[allow(clippy::too_many_arguments)]
    fn folded(
        &self,
        id: &'static str,
        title: &'static str,
        summary: String,
        control: Option<AnyElement>,
        open: bool,
        on_toggle: impl Fn(&mut Window, &mut App) + 'static,
        rows: Vec<AnyElement>,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let divider = theme.border.opacity(0.5);
        let chevron = Icon::new(Icons::ChevronRight)
            .size(px(16.))
            .text_color(theme.muted_foreground);
        let chevron = if open {
            chevron.rotate(gpui::turns(0.25))
        } else {
            chevron
        };
        let trigger = h_flex()
            .id(id)
            .flex_1()
            .min_w_0()
            .min_h(px(44.))
            .items_center()
            .gap_2()
            .cursor_pointer()
            .on_click(move |_, window, cx| on_toggle(window, cx))
            .child(chevron)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(summary),
            );
        let header = h_flex()
            .flex_wrap()
            .items_center()
            .gap_x_4()
            .px_3()
            .child(trigger)
            .children(control.map(|control| div().py(px(6.)).child(control)));
        let mut panel = v_flex().border_t_1().border_color(divider);
        for (index, row) in rows.into_iter().enumerate() {
            if index > 0 {
                panel = panel.child(div().h(px(1.)).w_full().bg(divider));
            }
            panel = panel.child(row);
        }
        super::components::card(cx)
            .child(header)
            .when(open, |card| card.child(panel))
            .into_any_element()
    }

    /// An environment row inside a folded card: the kind icon, the label, the transport.
    fn card_row(&self, env: &EnvState, control: AnyElement, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        h_flex()
            .items_center()
            .gap(px(12.))
            .px_3()
            .py(px(10.))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(machine_icon(env.machine)).size(px(ICON_SIZE))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(env.label.clone()),
                    )
                    .child(note(presentation::transport_label(env), cx).truncate()),
            )
            .child(control)
            .into_any_element()
    }

    /// A `Select size="xs"` (`w-32`) of `labels`, the chosen one first.
    #[allow(clippy::too_many_arguments)]
    fn select(
        &self,
        id: SharedString,
        menu: Menu,
        current: &'static str,
        labels: Vec<&'static str>,
        enabled: bool,
        on_pick: impl Fn(&mut Self, usize, &mut Context<Self>) + Clone + 'static,
        view: &Entity<Self>,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let trigger = h_flex()
            .id(id.clone())
            .w(px(128.))
            .h(px(24.))
            .items_center()
            .gap(px(6.))
            .px(px(7.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.input)
            .bg(if theme.dark {
                theme.input.opacity(0.32)
            } else {
                theme.popover
            })
            .text_xs()
            .when(enabled, |trigger| trigger.cursor_pointer())
            .when(!enabled, |trigger| trigger.opacity(0.64))
            .child(div().flex_1().truncate().child(current))
            .child(
                div()
                    .opacity(0.7)
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(Icons::ChevronDown).size(px(14.))),
            );
        if !enabled {
            return trigger.into_any_element();
        }
        let panel = view.clone();
        self.popup(
            format!("{id}-popup"),
            menu,
            Anchor::TopRight,
            trigger,
            move |_, cx| {
                let theme = Tokens::of(cx);
                let accent = theme.accent;
                popup_shell(cx)
                    .w(px(128.))
                    .p_1()
                    .children(labels.iter().enumerate().map(|(index, label)| {
                        let (panel, on_pick) = (panel.clone(), on_pick.clone());
                        div()
                            .id((SharedString::from(format!("{id}-item")), index))
                            .min_h(px(28.))
                            .flex()
                            .items_center()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .text_sm()
                            .cursor_pointer()
                            .when(*label == current, |item| {
                                item.bg(theme.foreground.opacity(0.08))
                            })
                            .hover(move |style| style.bg(accent))
                            .child(*label)
                            .on_click(move |_, _, cx| {
                                let on_pick = on_pick.clone();
                                panel.update(cx, |this, cx| {
                                    on_pick(this, index, cx);
                                    this.open_menu(None, cx);
                                })
                            })
                    }))
                    .into_any_element()
            },
            view,
        )
    }

    /// `LoadBalancingSettings`: hidden with fewer than two environments.
    fn balancing_card(
        &self,
        envs: &[EnvState],
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let usable: Vec<&EnvState> = envs
            .iter()
            .filter(|env| self.prefs.enabled(&env.id) && env.phase != Phase::Unsupported)
            .collect();
        if usable.len() + 1 < 2 {
            return None;
        }
        let enabled = self.balancing.enabled;
        let named: Vec<(String, String)> = usable
            .iter()
            .map(|env| (env.id.clone(), env.label.clone()))
            .collect();
        let summary = if enabled {
            summarize(&self.balancing, &named).unwrap_or_default()
        } else {
            crate::localization::settings_text("Off")
        };
        let toggle = {
            let panel = view.clone();
            switch(
                "load-balancing-switch",
                enabled,
                Rc::new(move |_, cx| {
                    panel.update(cx, |this, cx| {
                        this.balancing.enabled = !this.balancing.enabled;
                        this.balancing.save();
                        cx.notify();
                    })
                }),
                window,
                cx,
            )
        };
        let mut rows: Vec<AnyElement> = vec![
            note(
                tr("New threads in shared projects start on the machine with the most free CPU and memory, weighted by each machine's preference."),
                cx,
            )
            .px_3()
            .py(px(10.))
            .into_any_element(),
        ];
        for env in usable {
            let current = self.balancing.preference(&env.id);
            let id = env.id.clone();
            let select = self.select(
                format!("lb-{}", env.id).into(),
                Menu::Preference(env.id.clone()),
                current.label(),
                Preference::ALL.iter().map(|p| p.label()).collect(),
                enabled,
                move |this, index, _| {
                    let preference = Preference::ALL[index];
                    this.balancing
                        .weights
                        .insert(id.clone(), preference.weight());
                    this.balancing.save();
                },
                view,
                cx,
            );
            rows.push(self.card_row(env, select, cx));
        }
        let panel = view.clone();
        Some(self.folded(
            "load-balancing",
            "Load balancing",
            summary,
            Some(toggle),
            self.balancing_open,
            move |_, cx| {
                panel.update(cx, |this, cx| {
                    this.balancing_open = !this.balancing_open;
                    cx.notify();
                })
            },
            rows,
            cx,
        ))
    }

    /// `PullRequestRoutingSettings`: hidden with fewer than two environments.
    fn sharing_card(
        &self,
        envs: &[EnvState],
        view: &Entity<Self>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let usable: Vec<&EnvState> = envs
            .iter()
            .filter(|env| self.prefs.enabled(&env.id) && env.phase != Phase::Unsupported)
            .collect();
        if usable.len() + 1 < 2 {
            return None;
        }
        let entries: Vec<(String, Sharing)> = usable
            .iter()
            .map(|env| (env.label.clone(), self.prefs.sharing_of(&env.id)))
            .collect();
        let summary = presentation::summarize_sharing(&entries)
            .unwrap_or_else(|| crate::localization::settings_text("Off").into());
        let mut rows: Vec<AnyElement> = vec![
            note(
                tr("Machines you trust here can read PR data through each other's source control access. Enable both machines. Read and act may use broader permissions than the machine that owns them. This applies only to this device."),
                cx,
            )
            .px_3()
            .py(px(10.))
            .into_any_element(),
        ];
        for env in usable {
            let id = env.id.clone();
            let select = self.select(
                format!("pr-{}", env.id).into(),
                Menu::Sharing(env.id.clone()),
                self.prefs.sharing_of(&env.id).label(),
                Sharing::ALL.iter().map(|s| s.label()).collect(),
                true,
                move |this, index, cx| {
                    environment_prefs::set_sharing(&id, Sharing::ALL[index]);
                    this.refresh(cx);
                },
                view,
                cx,
            );
            rows.push(self.card_row(env, select, cx));
        }
        let panel = view.clone();
        Some(self.folded(
            "pull-request-sharing",
            "Pull request sharing",
            summary,
            None,
            self.sharing_open,
            move |_, cx| {
                panel.update(cx, |this, cx| {
                    this.sharing_open = !this.sharing_open;
                    cx.notify();
                })
            },
            rows,
            cx,
        ))
    }

    /// The T3 Connect account: the GPUI app signs in through the system browser.
    fn t3_connect(&self, state: &CloudState, wide: bool, cx: &App) -> gpui::Div {
        let description = if state.signed_in {
            "Signed in. Environments on your account connect through T3 Connect when they are not reachable directly."
        } else if state.signing_in {
            "Finish signing in in your browser."
        } else {
            "Sign in to reach the environments on your T3 Connect account from this device."
        };
        let control = if state.signed_in {
            button("t3-connect-sign-out", Variant::Outline, true, cx)
                .child(tr("Sign out"))
                .on_click(|_, _, _| cloud::spawn_sign_out())
        } else {
            button(
                "t3-connect-sign-in",
                Variant::Primary,
                !state.signing_in,
                cx,
            )
            .child(if state.signing_in {
                crate::localization::settings_text("Waiting for browser")
            } else {
                crate::localization::settings_text("Sign in")
            })
            .when(!state.signing_in, |sign_in| {
                sign_in.on_click(|_, _, _| cloud::spawn_sign_in())
            })
        };
        section(
            tr("T3 Connect"),
            group(
                vec![
                    super::components::row(
                        tr("Account"),
                        description,
                        None,
                        control.into_any_element(),
                        wide,
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ),
        )
        .children(
            state
                .error
                .clone()
                .map(|message| div().px_4().child(problem(message, cx))),
        )
        .child(div().px_4().child(note(
            "Signing in opens your browser and returns here when it is done.",
            cx,
        )))
    }

    /// The add dialog or a confirmation, over a backdrop.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = cx.entity();
        if let Some(confirm) = self.confirm.clone() {
            return Some(match confirm {
                Confirm::Local => self.local_confirm(&view, window, cx),
                Confirm::Storage => self.storage_confirm(&view, window, cx),
                Confirm::UpdateAll(updates) => {
                    let count = updates.len();
                    let mut rows = v_flex().gap_1();
                    for update in &updates {
                        rows = rows.child(
                            h_flex()
                                .justify_between()
                                .gap_4()
                                .child(div().text_sm().child(update.label.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Tokens::of(cx).muted_foreground)
                                        .child(format!("update to {}", update.target_version)),
                                ),
                        );
                    }
                    let (accept, dismiss) = (view.clone(), view.clone());
                    confirm_dialog(
                        ConfirmSpec::titled(
                            "update-all-environments-confirm",
                            if count == 1 {
                                "Update 1 machine?".to_owned()
                            } else {
                                format!("Update {count} machines?")
                            },
                            "Each server restarts and reconnects. Running threads may be interrupted.",
                        )
                        .confirm_label(tr("Update"))
                        .extra(vec![rows.into_any_element()]),
                        move |_, cx| {
                            let updates = updates.clone();
                            accept.update(cx, |this, cx| {
                                this.execute_update_all(updates, cx)
                            });
                        },
                        move |_, cx| {
                            dismiss.update(cx, |this, cx| {
                                this.confirm = None;
                                cx.notify();
                            })
                        },
                        window,
                        cx,
                    )
                }
                Confirm::Remove(id) => {
                    let label = self
                        .envs
                        .iter()
                        .find(|env| env.id == id)
                        .map_or_else(|| id.clone(), |env| env.label.clone());
                    let busy = self.removing.is_some();
                    let (accept, dismiss) = (view.clone(), view.clone());
                    confirm_dialog(
                        ConfirmSpec::from_message(
                            "remove-environment",
                            &format!(
                                "Remove {label} from this device?\nThis forgets its pairing, credentials, and cached threads here. Switch it off instead to keep it saved."
                            ),
                        )
                        .destructive()
                        .confirm_label(tr("Confirm"))
                        .busy(busy),
                        move |_, cx| accept.update(cx, |this, cx| this.remove(id.clone(), cx)),
                        move |_, cx| {
                            dismiss.update(cx, |this, cx| {
                                this.confirm = None;
                                cx.notify();
                            })
                        },
                        window,
                        cx,
                    )
                }
                Confirm::RemoveRoute {
                    environment,
                    route,
                    label,
                    address,
                } => {
                    let message = if address.is_empty() {
                        format!("Remove {label} route?")
                    } else {
                        format!("Remove {label} route?\n{address}")
                    };
                    let (accept, dismiss) = (view.clone(), view.clone());
                    confirm_dialog(
                        ConfirmSpec::from_message("remove-route", &message)
                            .destructive()
                            .confirm_label(tr("Confirm")),
                        move |_, cx| {
                            accept.update(cx, |this, cx| {
                                this.remove_route(&environment, &route, cx);
                                this.confirm = None;
                                cx.notify();
                            })
                        },
                        move |_, cx| {
                            dismiss.update(cx, |this, cx| {
                                this.confirm = None;
                                cx.notify();
                            })
                        },
                        window,
                        cx,
                    )
                }
                Confirm::ForgetLink {
                    source,
                    environment,
                    label,
                } => {
                    let (accept, dismiss) = (view.clone(), view.clone());
                    confirm_dialog(
                        ConfirmSpec::from_message(
                            "forget-linked-environment",
                            &format!(
                                "Forget {label}? Agents here stop working there, and their session on {label} ends too if it answers."
                            ),
                        )
                        .destructive()
                        .confirm_label(tr("Forget"))
                        .busy(
                            self.forgetting.contains(&format!("{source}\u{1f}{environment}")),
                        ),
                        move |_, cx| {
                            accept.update(cx, |this, cx| {
                                this.forget_link(
                                    source.clone(),
                                    environment.clone(),
                                    label.clone(),
                                    cx,
                                );
                            })
                        },
                        move |_, cx| {
                            dismiss.update(cx, |this, cx| {
                                this.confirm = None;
                                cx.notify();
                            })
                        },
                        window,
                        cx,
                    )
                }
            });
        }
        if self.rename.is_some() {
            return Some(self.rename_view(&view, window, cx));
        }
        if self.link_batch.is_some() {
            return Some(self.batch_view(&view, window, cx));
        }
        if self.link_dialog.is_some() {
            return Some(self.link_dialog_view(&view, window, cx));
        }
        self.add.as_ref()?;
        Some(self.add_view(&view, window, cx))
    }

    fn local_confirm(
        &mut self,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = self.local_enabled();
        let busy = self.local_busy;
        let (title, body, label) = if enabled {
            (
                "Turn off local environment?",
                "T3 Code will restart without running a server on this computer. Any agents and terminals running here will stop, and other devices will no longer be able to connect to this computer. Your projects, history, and remote environments are unaffected.",
                if busy {
                    "Restarting\u{2026}"
                } else {
                    "Restart and turn off"
                },
            )
        } else {
            (
                "Turn on local environment?",
                "T3 Code will restart and start running a server on this computer again.",
                if busy {
                    "Restarting\u{2026}"
                } else {
                    "Restart and turn on"
                },
            )
        };
        let error = self.local_error.clone().map(|message| {
            div()
                .px_6()
                .pb_4()
                .text_sm()
                .text_color(Tokens::of(cx).destructive)
                .child(if message.is_empty() {
                    crate::localization::settings_text("Couldn't change this setting.")
                } else {
                    message
                })
                .into_any_element()
        });
        let mut spec = ConfirmSpec::titled("local-environment-confirm", title, body)
            .confirm_label(label)
            .busy(busy)
            .extra(error.into_iter().collect());
        if enabled {
            spec = spec.destructive();
        }
        let (accept, dismiss) = (view.clone(), view.clone());
        confirm_dialog(
            spec,
            move |_, cx| accept.update(cx, |this, cx| this.confirm_local(cx)),
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.confirm = None;
                    this.local_error = None;
                    cx.notify();
                })
            },
            window,
            cx,
        )
    }

    fn storage_confirm(
        &mut self,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let memory = self.storage.mode.memory_only();
        let busy = self.storage_busy;
        let (title, body) = if memory {
            (
                "Store client data on this computer?",
                "T3 Code will restart and save client data in this user account. Your previous local environment setting will apply again.",
            )
        } else {
            (
                "Use memory-only client storage?",
                "T3 Code will restart in client-only mode. Reconnect to your trusted server after restart. New chat caches and connection credentials stay in memory, and drafts save on the server. Existing local data is kept.",
            )
        };
        let error = self.storage_error.clone().map(|message| {
            div()
                .px_6()
                .pb_4()
                .text_sm()
                .text_color(Tokens::of(cx).destructive)
                .child(if message.is_empty() {
                    crate::localization::settings_text(
                        "Could not change client storage. Your current mode remains active.",
                    )
                } else {
                    message
                })
                .into_any_element()
        });
        let label = if busy {
            "Restarting\u{2026}"
        } else {
            "Restart and apply"
        };
        let (accept, dismiss) = (view.clone(), view.clone());
        confirm_dialog(
            ConfirmSpec::titled("client-storage-confirm", title, body)
                .confirm_label(label)
                .busy(busy)
                .extra(error.into_iter().collect()),
            move |_, cx| accept.update(cx, |this, cx| this.confirm_storage(cx)),
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.confirm = None;
                    this.storage_error = None;
                    cx.notify();
                })
            },
            window,
            cx,
        )
    }
}

/// `AUTH_SCOPE_OPTIONS` titles and scopes (packages/shared authScopeOptions).
const SCOPES: [(&str, &str); 17] = [
    ("View environment", "orchestration:read"),
    ("Operate tasks", "orchestration:operate"),
    ("Change environment settings", "settings:write"),
    ("Manage providers", "providers:manage"),
    ("Maintain environment", "environment:maintain"),
    ("Control previews", "preview:operate"),
    ("View diagnostics and usage", "diagnostics:read"),
    ("View terminals", "terminal:read"),
    ("Use terminals", "terminal:operate"),
    ("Change source control", "source-control:write"),
    ("Read files", "filesystem:read"),
    ("Write files", "filesystem:write"),
    ("View access", "access:read"),
    ("Manage access", "access:write"),
    ("View relay", "relay:read"),
    ("Manage relay", "relay:write"),
    ("Configure relay (admin)", "relay:configure"),
];

#[cfg(test)]
mod tests {
    use super::test_support::{click, draw, expect_call};
    use super::*;
    use crate::connection::Call;
    use crate::connection_diagnosis::{Failure, Reason};
    use crate::credentials::CredentialStore;
    use crate::permissions::ScopeRequirement;
    use crate::settings_broker_sandboxes::{
        BrokerSandboxList, BrokerSandboxResource, ResourceState,
    };
    use crate::settings_labs::ScopeData;
    use crate::settings_sandboxes::{ConfigurationStatus, SandboxInventory};

    fn inventory() -> SandboxInventory {
        SandboxInventory {
            configured: true,
            configuration_status: ConfigurationStatus::Ready,
            projects: Vec::new(),
            workspaces: Vec::new(),
        }
    }

    struct Harness {
        panel: Entity<ConnectionsPanel>,
    }

    impl Render for Harness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div().child(self.panel.clone()).children(overlay)
        }
    }

    fn remote(id: &str, label: &str) -> EnvState {
        let mut env = EnvState::new(id.to_owned(), label.to_owned());
        env.url = format!("http://{id}.example:3773");
        env.saved = true;
        env.phase = Phase::Connected;
        env.via = Some(Via::Direct);
        env.machine = MachineKind::Desktop;
        env.detected_machine = Some(MachineKind::Desktop);
        env.environment_name = true;
        env.environment_icon = true;
        env.permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        env
    }

    #[test]
    fn only_a_route_that_leaves_another_usable_route_can_be_removed() {
        let env = remote("can-remove", "Can Remove");
        let direct = presentation::RouteRow {
            id: "direct".into(),
            label: "LAN".into(),
            address: env.url.clone(),
            in_use: true,
            relay: false,
            refused: false,
            learned: false,
            relay_learned: false,
            paired_direct: false,
        };
        let relay = presentation::RouteRow {
            id: "relay".into(),
            label: "T3 Connect".into(),
            address: "https://relay.example/env".into(),
            in_use: false,
            relay: true,
            refused: false,
            learned: false,
            relay_learned: false,
            paired_direct: false,
        };
        let routes = vec![direct, relay];
        assert!(!can_remove_route(&env, &routes, "direct", false));
        assert!(can_remove_route(&env, &routes, "direct", true));
        assert!(can_remove_route(&env, &routes, "relay", false));
        assert!(!can_remove_route(&env, &routes[..1], "direct", false));
    }

    #[test]
    fn connection_replies_have_a_separate_token_range() {
        let token = next_token();
        assert!(owns(token));
        assert!(!crate::settings_resource_monitor::owns(token));
        assert!(!crate::settings_telemetry_export::owns(token));
        assert!(!crate::settings_access::owns(token));
    }

    fn open(
        cx: &mut gpui::TestAppContext,
        envs: Vec<EnvState>,
    ) -> (Entity<ConnectionsPanel>, gpui::VisualTestContext) {
        cx.update(gpui_component::init);
        let environment_ids = envs.iter().map(|env| env.id.clone()).collect::<Vec<_>>();
        for env in envs {
            environment_state::put(env);
        }
        let mut panel = None;
        let (_harness, mut cx) = cx.add_window_view(|window, cx| {
            let (actions, _calls) = async_channel::unbounded();
            let scope = cx.new(|cx| ScopeBar::new(window, cx));
            let sandboxes = cx.new(|cx| SandboxesPanel::new(actions, scope, cx));
            let entity = cx.new(|cx| {
                let mut panel = ConnectionsPanel::new(sandboxes, cx);
                panel.envs.retain(|env| environment_ids.contains(&env.id));
                panel
            });
            panel = Some(entity.clone());
            Harness { panel: entity }
        });
        draw(&mut cx);
        (panel.expect("panel"), cx)
    }

    #[gpui::test]
    fn pin_persists_and_orders_saved_environments_first(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) =
            open(cx, vec![remote("pin-b", "Pin B"), remote("pin-a", "Pin A")]);
        click(cx, "env-pin-pin-a");
        assert!(environment_prefs::load().pinned("pin-a"));
        draw(cx);
        let a = cx.debug_bounds("environment-row-pin-a").expect("a row");
        let b = cx.debug_bounds("environment-row-pin-b").expect("b row");
        assert!(a.origin.y < b.origin.y);
        click(cx, "env-pin-pin-a");
        assert!(!environment_prefs::load().pinned("pin-a"));
        let _ = panel;
        environment_state::remove("pin-a");
        environment_state::remove("pin-b");
    }

    #[gpui::test]
    fn enable_switch_persists_and_wakes_followers(cx: &mut gpui::TestAppContext) {
        let (_panel, ref mut cx) = open(cx, vec![remote("enable-c", "Enable C")]);
        let changes = environment_prefs::subscribe();
        click(cx, "env-switch-enable-c");
        assert!(!environment_prefs::load().enabled("enable-c"));
        assert!(changes.has_changed().is_ok_and(|changed| changed));
        click(cx, "env-switch-enable-c");
        assert!(environment_prefs::load().enabled("enable-c"));
        environment_state::remove("enable-c");
    }

    #[gpui::test]
    fn rename_dispatches_environment_name_and_closes_on_success(cx: &mut gpui::TestAppContext) {
        let env = remote("rename-d", "Rename D");
        let (actions, calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("rename-d", Some(actions));
        let (panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "env-menu-rename-d");
        click(cx, "menu-rename-rename-d");
        assert!(cx.debug_bounds("rename-environment-name").is_some());
        cx.simulate_keystrokes("cmd-a r e n a m e d");
        cx.run_until_parked();
        click(cx, "rename-environment-save");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            serde_json::json!({ "patch": { "environmentName": "renamed" } })
        );
        panel.update(cx, |panel, cx| {
            panel.on_call(
                token,
                crate::status::CallEvent::Done(serde_json::json!({})),
                cx,
            )
        });
        draw(cx);
        assert!(cx.debug_bounds("rename-environment-save").is_none());
        crate::environments::set_sender_for_test("rename-d", None);
        environment_state::remove("rename-d");
    }

    #[gpui::test]
    fn icon_choice_dispatches_and_rolls_back_on_failure(cx: &mut gpui::TestAppContext) {
        let env = remote("icon-e", "Icon E");
        let (actions, calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("icon-e", Some(actions));
        let (_panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "env-menu-icon-e");
        click(cx, "menu-icon-icon-e");
        click(cx, "icon-icon-e-laptop");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            serde_json::json!({ "patch": { "environmentIcon": "laptop" } })
        );
        assert_eq!(
            environment_state::get("icon-e").map(|env| env.machine),
            Some(MachineKind::Laptop)
        );
        _panel.update(cx, |panel, cx| {
            panel.on_call(token, crate::status::CallEvent::Failed("denied".into()), cx)
        });
        assert_eq!(
            environment_state::get("icon-e").map(|env| env.machine),
            Some(MachineKind::Desktop)
        );
        crate::environments::set_sender_for_test("icon-e", None);
        environment_state::remove("icon-e");
    }

    #[gpui::test]
    fn permissions_show_live_grants(cx: &mut gpui::TestAppContext) {
        let mut env = remote("perm-f", "Perm F");
        env.permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        let (_panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "permissions-perm-f");
        assert!(
            cx.debug_bounds("permission-settings-write-allowed")
                .is_some()
        );
        assert!(
            cx.debug_bounds("permission-orchestration-read-not-granted")
                .is_some()
        );
        environment_state::remove("perm-f");
    }

    #[gpui::test]
    fn retry_now_wakes_the_connection(cx: &mut gpui::TestAppContext) {
        let mut env = remote("retry-g", "Retry G");
        env.phase = Phase::Error;
        env.failure = Some(Failure::new(Reason::Network, "no answer"));
        let (_panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "details-retry-g");
        click(cx, "retry-now-retry-g");
        assert!(
            crate::connection::retry_requests_for_test()
                .iter()
                .any(|id| id == "retry-g")
        );
        environment_state::remove("retry-g");
    }

    #[gpui::test]
    fn route_order_and_removal_preserve_the_other_route(cx: &mut gpui::TestAppContext) {
        let mut env = remote("route-h", "Route H");
        env.relay_listed = true;
        env.relay_url = Some("https://relay.example/env".into());
        let (_panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "routes-route-h");
        assert!(cx.debug_bounds("route-remove-route-h-direct").is_none());
        assert!(cx.debug_bounds("route-remove-route-h-relay").is_some());
        click(cx, "route-down-route-h-direct");
        assert_eq!(
            environment_prefs::load().route_order("route-h"),
            vec!["relay".to_owned(), "direct".to_owned()]
        );
        click(cx, "route-remove-route-h-relay");
        click(cx, "remove-route-confirm");
        assert!(environment_prefs::load().route_visible("route-h", "direct"));
        assert!(!environment_prefs::load().route_visible("route-h", "relay"));
        assert!(cx.debug_bounds("route-remove-route-h-direct").is_none());
        environment_state::remove("route-h");
    }

    #[gpui::test]
    fn route_refusal_is_scoped_to_its_environment_and_route(cx: &mut gpui::TestAppContext) {
        for id in ["route-auth-a", "route-auth-b"] {
            environment_prefs::forget(id);
        }
        let mut refused = remote("route-auth-a", "Route Auth A");
        refused.direct_url = Some("http://192.168.1.20:13774".into());
        refused.relay_listed = true;
        refused.relay_url = Some("https://relay.example/a".into());
        refused.url = refused.relay_url.clone().expect("relay url");
        refused.via = Some(Via::Relay);
        refused.note_route_failure(
            "direct",
            &Failure::new(Reason::Authentication, "the saved pairing was rejected"),
        );

        let mut offline = remote("route-auth-b", "Route Auth B");
        offline.direct_url = Some("http://192.168.1.21:13774".into());
        offline.phase = Phase::Offline;
        let failure = Failure::new(Reason::Network, "offline");
        offline.note_route_failure("direct", &failure);
        offline.failure = Some(failure);

        let (_panel, ref mut cx) = open(cx, vec![refused, offline]);
        click(cx, "routes-route-auth-a");
        click(cx, "routes-route-auth-b");

        assert!(
            cx.debug_bounds("route-refused-route-auth-a-direct")
                .is_some()
        );
        assert!(
            cx.debug_bounds("route-refusal-help-route-auth-a-direct")
                .is_some()
        );
        assert!(
            cx.debug_bounds("route-refused-route-auth-a-relay")
                .is_none()
        );
        assert!(
            cx.debug_bounds("route-refused-route-auth-b-direct")
                .is_none()
        );
        assert!(
            cx.debug_bounds("route-refused-route-auth-b-relay")
                .is_none()
        );
        assert!(
            cx.debug_bounds("route-address-route-auth-a-direct")
                .is_some()
        );
        assert!(
            cx.debug_bounds("route-address-route-auth-b-direct")
                .is_some()
        );

        for id in ["route-auth-a", "route-auth-b"] {
            environment_prefs::forget(id);
            environment_state::remove(id);
        }
    }

    fn restarted_environment(id: &str, label: &str) -> EnvState {
        let mut env = EnvState::new(id.to_owned(), label.to_owned());
        env.restore_routes(&environment_prefs::load());
        env
    }

    #[gpui::test]
    fn a_refused_direct_route_survives_restart_without_crossing_environments(
        cx: &mut gpui::TestAppContext,
    ) {
        let a = "route-restart-a";
        let b = "route-restart-b";
        for id in [a, b] {
            environment_prefs::forget(id);
        }
        environment_prefs::remember_direct_route(a, "http://192.168.1.40:13774");
        environment_prefs::set_route_refused(a, "direct", true);
        // The same route id in another environment must not inherit A's refusal.
        environment_prefs::remember_direct_route(b, "http://192.168.1.41:13774");

        let env_a = restarted_environment(a, "Restart A");
        let env_b = restarted_environment(b, "Restart B");
        assert!(!env_a.saved);
        assert_eq!(
            env_a.direct_url.as_deref(),
            Some("http://192.168.1.40:13774")
        );
        assert!(env_a.refused_route_ids.contains("direct"));
        assert_eq!(env_a.phase, Phase::Error);
        assert!(!env_b.refused_route_ids.contains("direct"));

        let (_panel, ref mut cx) = open(cx, vec![env_a, env_b]);
        click(cx, "routes-route-restart-a");
        click(cx, "routes-route-restart-b");

        assert!(
            cx.debug_bounds("route-address-route-restart-a-direct")
                .is_some()
        );
        assert!(
            cx.debug_bounds("route-refused-route-restart-a-direct")
                .is_some()
        );
        assert!(
            cx.debug_bounds("route-refusal-help-route-restart-a-direct")
                .is_some()
        );
        assert!(
            cx.debug_bounds("route-address-route-restart-b-direct")
                .is_some()
        );
        assert!(
            cx.debug_bounds("route-refused-route-restart-b-direct")
                .is_none()
        );

        for id in [a, b] {
            environment_prefs::forget(id);
            environment_state::remove(id);
        }
    }

    #[gpui::test]
    fn pairing_again_clears_a_restored_refusal(cx: &mut gpui::TestAppContext) {
        let id = "route-repair-restart";
        environment_prefs::forget(id);
        environment_prefs::remember_direct_route(id, "http://192.168.1.42:13774");
        environment_prefs::set_route_refused(id, "direct", true);
        let env = restarted_environment(id, "Repair Restart");
        let (panel, ref mut cx) = open(cx, vec![env]);
        let (attempts_tx, attempts_rx) = std::sync::mpsc::channel();
        add::set_pair_hook(Some((
            attempts_tx,
            Ok(crate::credentials::StoredCredential {
                environment_id: id.to_owned(),
                label: "Repair Restart".into(),
                http_base: "https://repaired.example".into(),
                token: "fresh-session".into(),
                saved_at_ms: 2,
                expires_at_ms: None,
                dpop: None,
            }),
        )));

        click(cx, "routes-route-repair-restart");
        assert!(
            cx.debug_bounds("route-refused-route-repair-restart-direct")
                .is_some()
        );
        click(cx, "add-route-route-repair-restart");
        assert!(
            cx.debug_bounds("dialog-title:Add a route to Repair Restart")
                .is_some()
        );
        cx.simulate_keystrokes("r e p a i r e d . e x a m p l e");
        click(cx, "add-environment-code");
        cx.simulate_keystrokes("R E P A I R C O D E");
        click(cx, "add-submit:Add route");

        let attempt = attempts_rx.try_recv().expect("repair attempt");
        assert_eq!(attempt.host, "repaired.example");
        assert_eq!(attempt.expected.as_deref(), Some(id));
        draw(cx);
        let prefs = environment_prefs::load();
        assert_eq!(prefs.direct_url(id), Some("https://repaired.example"));
        assert!(!prefs.route_refused(id, "direct"));
        assert!(prefs.route_visible(id, "direct"));
        assert!(
            cx.debug_bounds("route-refused-route-repair-restart-direct")
                .is_none()
        );
        assert!(
            cx.debug_bounds("route-address-route-repair-restart-direct")
                .is_some()
        );
        let _ = panel;

        add::set_pair_hook(None);
        environment_prefs::forget(id);
        environment_state::remove(id);
    }

    #[gpui::test]
    fn removing_a_refused_direct_route_clears_its_saved_metadata(cx: &mut gpui::TestAppContext) {
        let id = "route-remove-refused";
        environment_prefs::forget(id);
        environment_prefs::remember_direct_route(id, "http://192.168.1.43:13774");
        environment_prefs::set_route_refused(id, "direct", true);
        environment_prefs::set_learned_routes(
            id,
            vec![environment_prefs::LearnedRoute {
                id: "learned:route-remove-refused:https://other.example".into(),
                url: "https://other.example/".into(),
                network: None,
                relay_learned: true,
            }],
        );
        let mut env = remote(id, "Remove Refused");
        env.direct_url = Some("http://192.168.1.43:13774".into());
        env.refused_route_ids.insert("direct".into());

        let (_panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "routes-route-remove-refused");
        assert!(
            cx.debug_bounds("route-refused-route-remove-refused-direct")
                .is_some()
        );
        click(cx, "route-remove-route-remove-refused-direct");
        click(cx, "remove-route-confirm");

        let prefs = environment_prefs::load();
        assert!(!prefs.route_refused(id, "direct"));
        assert_eq!(prefs.direct_url(id), None);
        assert!(!prefs.route_visible(id, "direct"));
        assert!(
            cx.debug_bounds("route-address-route-remove-refused-direct")
                .is_none()
        );

        environment_prefs::forget(id);
        environment_state::remove(id);
    }

    #[gpui::test]
    fn local_environment_and_client_storage_confirm_restart_and_restore(
        cx: &mut gpui::TestAppContext,
    ) {
        let home = std::env::temp_dir().join(format!(
            "t3-gpui-connections-storage-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("temp home");
        let (restarts_tx, restarts_rx) = std::sync::mpsc::channel();
        client_storage::set_restart_hook_for_test(Some(Box::new(move || {
            let _ = restarts_tx.send(());
        })));
        let (panel, ref mut cx) = open(cx, Vec::new());
        panel.update(cx, |panel, _| panel.client_home = Some(home.clone()));
        draw(cx);

        assert!(cx.debug_bounds("client-storage-row").is_some());
        assert!(cx.debug_bounds("local-environment-row").is_some());
        click(cx, "local-environment-switch");
        assert!(
            cx.debug_bounds("local-environment-confirm-confirm")
                .is_some()
        );
        click(cx, "local-environment-confirm-confirm");
        assert_eq!(restarts_rx.try_recv(), Ok(()));
        assert!(!client_storage::read_local_environment_from(
            &home.join("client-settings.json")
        ));
        draw(cx);

        click(cx, "local-environment-switch");
        click(cx, "local-environment-confirm-confirm");
        assert_eq!(restarts_rx.try_recv(), Ok(()));
        assert!(client_storage::read_local_environment_from(
            &home.join("client-settings.json")
        ));

        click(cx, "client-storage-switch");
        assert!(cx.debug_bounds("client-storage-confirm-confirm").is_some());
        click(cx, "client-storage-confirm-confirm");
        assert_eq!(restarts_rx.try_recv(), Ok(()));
        assert_eq!(
            client_storage::read_storage_mode_from(&home.join("client-storage.json")),
            StorageMode::Memory
        );
        draw(cx);
        // Memory-only has no local server, so the local switch cannot open its confirmation.
        click(cx, "local-environment-switch");
        assert!(
            cx.debug_bounds("local-environment-confirm-confirm")
                .is_none()
        );

        click(cx, "client-storage-switch");
        click(cx, "client-storage-confirm-confirm");
        assert_eq!(restarts_rx.try_recv(), Ok(()));
        assert_eq!(
            client_storage::read_storage_mode_from(&home.join("client-storage.json")),
            StorageMode::Persistent
        );
        draw(cx);
        click(cx, "local-environment-switch");
        assert!(
            cx.debug_bounds("local-environment-confirm-confirm")
                .is_some()
        );
        click(cx, "local-environment-confirm-cancel");

        client_storage::set_restart_hook_for_test(None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[gpui::test]
    fn map_shows_routes_and_prefills_t3_connect_machines(cx: &mut gpui::TestAppContext) {
        let mut env = remote("map-env", "Map Env");
        env.relay_listed = true;
        env.relay_url = Some("https://relay.example/map-env".into());
        let (panel, ref mut cx) = open(cx, vec![env]);
        crate::environments::set_connect_environment_for_test(crate::relay::RelayEnvironment {
            environment_id: "map-cloud".into(),
            label: "Cloud".into(),
            endpoint: crate::relay::ManagedEndpoint {
                http_base_url: "https://cloud.relay.example".into(),
                ws_base_url: "wss://cloud.relay.example".into(),
                provider_kind: None,
            },
        });

        click(cx, "environments-view-map");
        assert!(cx.debug_bounds("map-node-map-env").is_some());
        assert!(cx.debug_bounds("map-node-map-cloud").is_some());
        assert!(cx.debug_bounds("map-details").is_some());
        click(cx, "map-node-map-env");
        assert!(cx.debug_bounds("route-address-map-env-direct").is_some());

        click(cx, "map-node-map-cloud");
        click(cx, "map-add-environment");
        assert!(cx.debug_bounds("dialog-title:Connect to Cloud").is_some());
        let host = panel.update(cx, |panel, cx| {
            panel.add.as_ref().expect("connect").host(cx)
        });
        assert_eq!(host, "https://cloud.relay.example");

        crate::environments::remove_connect_environment_for_test("map-cloud");
        environment_state::remove("map-env");
    }

    #[gpui::test]
    fn an_ssh_prefill_opens_the_ssh_fields_for_that_machine(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = open(cx, Vec::new());
        let prefill = crate::add_environment::MachinePrefill {
            environment_id: "ssh-vm".into(),
            label: "vm".into(),
            host: None,
            source: crate::add_environment::PrefillSource::Ssh(crate::add_environment::SshTarget {
                alias: "devbox".into(),
                hostname: "10.0.0.5".into(),
                username: Some("root".into()),
                port: Some(2222),
            }),
        };
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.open_connect(prefill, window, cx))
        });
        draw(cx);
        assert!(cx.debug_bounds("dialog-title:Connect to vm").is_some());
        let (host, ssh_mode) = panel.update(cx, |panel, cx| {
            let add = panel.add.as_ref().expect("ssh prefill");
            (add.ssh_host(cx), add.ssh_mode())
        });
        assert_eq!(host, "devbox");
        assert!(ssh_mode);
    }

    #[gpui::test]
    fn a_relay_learned_route_can_be_paired_directly(cx: &mut gpui::TestAppContext) {
        let id = "route-pair-direct";
        let learned_id = "learned:route-pair-direct:https://box.example";
        environment_prefs::forget(id);
        let mut env = remote(id, "Pair Direct");
        env.relay_listed = true;
        env.relay_url = Some("https://relay.example/pair-direct".into());
        env.url = env.relay_url.clone().expect("relay");
        env.via = Some(Via::Relay);
        env.direct_pairing = true;
        environment_prefs::set_learned_routes(
            id,
            vec![environment_prefs::LearnedRoute {
                id: learned_id.into(),
                url: "https://box.example/".into(),
                network: None,
                relay_learned: true,
            }],
        );
        environment_prefs::set_route_hidden(id, "direct", true);
        let (sender, actions) = async_channel::unbounded();
        crate::environments::set_sender_for_test(id, Some(sender));
        let (panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "routes-route-pair-direct");
        let selector =
            "route-pair-direct-route-pair-direct-learned:route-pair-direct:https://box.example";
        assert!(cx.debug_bounds(selector).is_some());
        click(cx, selector);
        let action = actions.try_recv().expect("pair action");
        let token = match action {
            crate::connection::Action::PairRouteDirect {
                token,
                route_id,
                url,
            } => {
                assert_eq!(route_id, learned_id);
                assert_eq!(url, "https://box.example/");
                token
            }
            other => panic!("unexpected action: {other:?}"),
        };
        environment_prefs::record_direct_pairing(id, learned_id);
        panel.update(cx, |panel, cx| {
            panel.on_call(
                token,
                crate::status::CallEvent::Done(serde_json::json!({})),
                cx,
            )
        });
        draw(cx);
        let prefs = environment_prefs::load();
        assert!(prefs.paired_direct(id, "direct"));
        assert!(prefs.route_visible(id, "direct"));
        assert!(prefs.learned_routes(id).is_empty());
        assert!(
            cx.debug_bounds("route-pair-direct-route-pair-direct-direct")
                .is_none()
        );

        crate::environments::set_sender_for_test(id, None);
        environment_prefs::forget(id);
        environment_state::remove(id);
    }

    #[gpui::test]
    fn route_mode_adds_t3_connect_as_the_fallback_route(cx: &mut gpui::TestAppContext) {
        let id = "route-connect-fallback";
        environment_prefs::forget(id);
        let mut env = remote(id, "Fallback");
        env.relay_listed = true;
        env.relay_url = Some("https://relay.example/fallback".into());
        environment_prefs::set_route_hidden(id, "relay", true);
        let (_panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "routes-route-connect-fallback");
        click(cx, "add-route-route-connect-fallback");
        assert!(cx.debug_bounds("add-route-connect").is_some());
        click(cx, "add-route-connect");
        let prefs = environment_prefs::load();
        assert!(prefs.route_visible(id, "relay"));
        assert!(prefs.route_order(id).is_empty());
        assert!(cx.debug_bounds("add-route-connect").is_none());

        environment_prefs::forget(id);
        environment_state::remove(id);
    }

    #[gpui::test]
    fn dragging_a_route_updates_its_saved_order(cx: &mut gpui::TestAppContext) {
        let mut env = remote("route-drag", "Route Drag");
        env.relay_listed = true;
        env.relay_url = Some("https://relay.example/env".into());
        let (_panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "routes-route-drag");
        let grip = cx
            .debug_bounds("route-grip-route-drag-direct")
            .expect("direct route drag handle")
            .center();
        let button = gpui::MouseButton::Left;
        let modifiers = gpui::Modifiers::default();
        let drop_y = ROUTE_ROW_HEIGHT + 24.;
        cx.simulate_mouse_down(grip, button, modifiers);
        for offset in [8., 16., drop_y] {
            cx.simulate_mouse_move(grip + gpui::point(px(0.), px(offset)), button, modifiers);
            draw(cx);
        }
        cx.simulate_mouse_up(grip + gpui::point(px(0.), px(drop_y)), button, modifiers);
        assert_eq!(
            environment_prefs::load().route_order("route-drag"),
            ["relay", "direct"]
        );
        environment_prefs::forget("route-drag");
        environment_state::remove("route-drag");
    }

    #[gpui::test]
    fn environment_summary_is_rendered_and_opens_the_sandbox_section(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![crate::settings_labs::Environment {
                            id: "primary".to_owned(),
                            label: "Primary".to_owned(),
                            address: String::new(),
                            display_url: String::new(),
                            machine: MachineKind::Desktop,
                            connected: true,
                            writable: true,
                            permission: PermissionState::granted(
                                ScopeRequirement::OrchestrationRead,
                            ),
                        }],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            let sandboxes = cx.new(|cx| {
                let mut panel = SandboxesPanel::new(actions.clone(), scope, cx);
                panel.set_active(true, cx);
                panel.set_inventory_for_test("primary", inventory());
                panel
            });
            ConnectionsPanel::new(sandboxes, cx)
        });
        let (events, received) = async_channel::unbounded();
        cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event: &ConnectionsEvent, _| {
                let _ = events.try_send(event.clone());
            })
            .detach();
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("environment-sandbox-summary-primary")
                .is_some()
        );

        let point = cx
            .debug_bounds("environment-sandbox-summary-primary")
            .expect("summary link is painted")
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            received.try_recv().expect("sandbox navigation event"),
            ConnectionsEvent::OpenSandboxes("primary".to_owned())
        );
    }

    #[gpui::test]
    fn broker_summary_is_rendered_beside_the_native_environment_summary(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, _calls) = async_channel::unbounded();
        let (_panel, ref mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![crate::settings_labs::Environment {
                            id: "primary".to_owned(),
                            label: "Primary".to_owned(),
                            address: String::new(),
                            display_url: String::new(),
                            machine: MachineKind::Desktop,
                            connected: true,
                            writable: true,
                            permission: PermissionState::granted(
                                ScopeRequirement::OrchestrationRead,
                            ),
                        }],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            let sandboxes = cx.new(|cx| {
                let mut panel = SandboxesPanel::new(actions.clone(), scope, cx);
                panel.set_active(true, cx);
                panel.set_inventory_for_test("primary", inventory());
                panel.set_broker_for_test(
                    "primary",
                    BrokerSandboxList {
                        configured: true,
                        conversation_configured: Some(true),
                        resources: vec![BrokerSandboxResource {
                            id: "resource-1".to_owned(),
                            name: "review-sandbox".to_owned(),
                            provider: "e2b".to_owned(),
                            lease_id: Some("lease-1".to_owned()),
                            state: ResourceState::Running,
                            deadline_ms: Some(2_000),
                            created_at_ms: 1_000,
                            observed_at_ms: Some(1_500),
                            conversation_count: 0,
                        }],
                    },
                    cx,
                );
                panel
            });
            ConnectionsPanel::new(sandboxes, cx)
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("environment-sandbox-summary-primary")
                .is_some()
        );
        assert!(
            cx.debug_bounds("environment-broker-summary-primary")
                .is_some()
        );
    }

    #[test]
    fn prefill_names_direct_and_t3_connect_machines_without_a_saved_session() {
        let saved = remote("prefill-rule-saved", "Saved");
        assert!(machine_prefill(&saved).is_none());
        let mut relay = EnvState::new("prefill-rule-relay".into(), "Relay".into());
        relay.url = "https://relay.example/env".into();
        relay.relay_url = Some(relay.url.clone());
        relay.saved = false;
        let connect = machine_prefill(&relay).expect("connect prefill");
        assert_eq!(connect.host.as_deref(), Some("https://relay.example/env"));
        assert_eq!(connect.source, crate::add_environment::PrefillSource::Relay);
        let mut vm = EnvState::new("prefill-rule-vm".into(), "vm".into());
        vm.url = "https://vm.example.ts.net".into();
        vm.saved = false;
        let prefill = machine_prefill(&vm).expect("prefill");
        assert_eq!(prefill.environment_id, "prefill-rule-vm");
        assert_eq!(prefill.label, "vm");
        assert_eq!(prefill.host.as_deref(), Some("https://vm.example.ts.net"));
        assert_eq!(
            prefill.source,
            crate::add_environment::PrefillSource::Direct
        );
        assert!(!format!("{prefill:?}").contains("token"));

        let mut ssh = EnvState::new("prefill-rule-ssh".into(), "devbox".into());
        ssh.url = "ssh://devbox".into();
        let prefill = machine_prefill(&ssh).expect("ssh prefill");
        assert_eq!(prefill.host, None);
        assert_eq!(
            prefill.source,
            crate::add_environment::PrefillSource::Ssh(crate::add_environment::SshTarget {
                alias: "devbox".into(),
                hostname: "devbox".into(),
                username: None,
                port: None,
            })
        );
    }

    const SESSION_SECRET: &str = "existing-session-secret";

    fn close_add(panel: &Entity<ConnectionsPanel>, cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.close_menu(window, cx));
            });
        });
        draw(cx);
    }

    #[gpui::test]
    fn connect_prefill_checks_the_machine_and_keeps_the_saved_session(
        cx: &mut gpui::TestAppContext,
    ) {
        const VM: &str = "prefill-vm";
        const SAVED: &str = "prefill-saved";
        const RELAY: &str = "prefill-relay";
        let store = std::sync::Arc::new(crate::credentials::MemoryStore::default());
        store
            .save(&crate::credentials::StoredCredential {
                environment_id: VM.to_owned(),
                label: "vm".into(),
                http_base: "https://vm.example.ts.net".into(),
                token: SESSION_SECRET.to_owned(),
                saved_at_ms: 1,
                expires_at_ms: None,
                dpop: None,
            })
            .expect("seed");
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        crate::environments::set_services_for_test(Some((store.clone(), runtime.handle().clone())));
        let _guard = PrefillGuard {
            ids: &[VM, SAVED, RELAY],
            runtime: Some(runtime),
        };
        let mut relay = EnvState::new(RELAY.to_owned(), "Relay".into());
        relay.url = "https://relay.example/env".into();
        relay.relay_url = Some(relay.url.clone());
        relay.saved = false;
        relay.phase = Phase::Available;
        let mut vm = EnvState::new(VM.to_owned(), "vm".into());
        vm.url = "https://vm.example.ts.net".into();
        vm.saved = false;
        vm.phase = Phase::Available;
        let (panel, ref mut cx) = open(cx, vec![remote(SAVED, "Saved"), vm, relay]);
        cx.simulate_resize(gpui::size(px(1200.), px(1600.)));
        draw(cx);
        let (notes_tx, notes_rx) = async_channel::unbounded();
        cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event: &Notice, _| {
                let _ = notes_tx.try_send((event.title.clone(), event.description.clone()));
            })
            .detach();
        });
        let (attempts_tx, attempts_rx) = std::sync::mpsc::channel();
        let mismatch = crate::add_environment::different_machine("vm", "other", "other-box")
            .expect("mismatch");
        add::set_pair_hook(Some((attempts_tx.clone(), Err(mismatch.clone()))));

        assert!(cx.debug_bounds("connect-prefill-relay").is_some());
        assert!(cx.debug_bounds("connect-prefill-saved").is_none());
        click(cx, "add-environment");
        assert!(cx.debug_bounds("dialog-title:Add Environment").is_some());
        assert!(
            cx.debug_bounds("add-description:Pair another environment to this client.")
                .is_some()
        );
        assert!(cx.debug_bounds("add-submit:Add environment").is_some());
        let (host, code) = panel.update(cx, |panel, cx| {
            let add = panel.add.as_ref().expect("add");
            (add.host(cx), add.code(cx))
        });
        assert!(host.is_empty());
        assert!(code.is_empty());
        close_add(&panel, cx);

        click(cx, "routes-prefill-saved");
        click(cx, "add-route-prefill-saved");
        assert!(
            cx.debug_bounds("dialog-title:Add a route to Saved")
                .is_some()
        );
        assert!(cx.debug_bounds("add-submit:Add route").is_some());
        assert!(cx.debug_bounds("add-submit:Add environment").is_none());
        cx.simulate_keystrokes("b o x . e x a m p l e");
        click(cx, "add-environment-code");
        cx.simulate_keystrokes("R O U T E C O D E");
        click(cx, "add-submit:Add route");
        let route = attempts_rx.try_recv().expect("route attempt");
        assert_eq!(route.host, "box.example");
        assert_eq!(route.code, "ROUTECODE");
        assert_eq!(route.expected.as_deref(), Some(SAVED));
        assert!(!route.code.contains(SESSION_SECRET));
        close_add(&panel, cx);

        click(cx, "connect-prefill-vm");
        assert!(cx.debug_bounds("dialog-title:Connect to vm").is_some());
        assert!(cx.debug_bounds("add-submit:Add environment").is_some());
        assert!(cx.debug_bounds("add-submit:Add route").is_none());
        assert!(cx
            .debug_bounds(
                "add-description:Create a pairing code on vm, in its Settings → Sharing & access or with `t3 auth pairing create`, and enter it here.",
            )
            .is_some());
        let (host, code) = panel.update(cx, |panel, cx| {
            let add = panel.add.as_ref().expect("connect");
            (add.host(cx), add.code(cx))
        });
        assert_eq!(host, "https://vm.example.ts.net");
        assert!(code.is_empty());
        assert!(!host.contains(SESSION_SECRET));
        click(cx, "add-environment-code");
        cx.simulate_keystrokes("P A I R C O D E");
        click(cx, "add-submit:Add environment");
        let connect = attempts_rx.try_recv().expect("connect attempt");
        assert_eq!(connect.host, "https://vm.example.ts.net");
        assert_eq!(connect.code, "PAIRCODE");
        assert_eq!(connect.expected.as_deref(), Some(VM));
        assert!(!connect.code.contains(SESSION_SECRET));
        let error = panel.update(cx, |panel, _| {
            panel
                .add
                .as_ref()
                .expect("still open")
                .error()
                .unwrap()
                .to_owned()
        });
        assert_eq!(error, mismatch);
        assert!(!error.contains(SESSION_SECRET));
        assert!(!error.contains("PAIRCODE"));
        let kept = store.load(VM).expect("load").expect("vm");
        assert_eq!(kept.token, SESSION_SECRET);

        crate::environments::set_services_for_test(None);
        add::set_pair_hook(Some((
            attempts_tx,
            Ok(crate::credentials::StoredCredential {
                environment_id: VM.to_owned(),
                label: "vm".into(),
                http_base: "https://vm.example.ts.net".into(),
                token: "fresh-session".into(),
                saved_at_ms: 2,
                expires_at_ms: None,
                dpop: None,
            }),
        )));
        click(cx, "add-submit:Add environment");
        assert!(cx.debug_bounds("dialog-title:Connect to vm").is_none());
        let notes: Vec<_> = std::iter::from_fn(|| notes_rx.try_recv().ok()).collect();
        assert!(notes.iter().any(|(title, _)| title == "Backend added"));
        assert!(notes.iter().all(|(title, _)| title != "Route added"));
        assert!(notes.iter().all(|(_, description)| {
            description.as_deref().is_none_or(|text| {
                !text.contains(SESSION_SECRET) && !text.contains("fresh-session")
            })
        }));
        let kept = store.load(VM).expect("load").expect("vm");
        assert_eq!(kept.token, SESSION_SECRET);
    }

    struct PrefillGuard {
        ids: &'static [&'static str],
        runtime: Option<tokio::runtime::Runtime>,
    }

    impl Drop for PrefillGuard {
        fn drop(&mut self) {
            add::set_pair_hook(None);
            crate::environments::set_services_for_test(None);
            for id in self.ids {
                environment_state::remove(id);
            }
            self.runtime.take();
        }
    }

    #[gpui::test]
    fn server_update_button_routes_to_the_owning_environment(cx: &mut gpui::TestAppContext) {
        let mut env = remote("maint-env", "Maint Env");
        env.permission = PermissionState::granted(ScopeRequirement::EnvironmentMaintain);
        let (sender, calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("maint-env", Some(sender));
        server_maintenance::upsert_descriptor(
            "maint-env",
            "Maint Env",
            true,
            server_maintenance::Descriptor {
                server_version: Some("0.0.1".into()),
                self_update: Some(server_maintenance::SelfUpdateCapability::BootService),
                self_update_progress: true,
                ..Default::default()
            },
        );
        server_maintenance::set_maintain("maint-env", true);
        let (panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "env-update-maint-env");
        let (token, payload) = expect_call(&calls, Call::UpdateServerWithProgress);
        assert_eq!(
            payload["targetVersion"],
            server_maintenance::client_server_version()
        );

        server_maintenance::on_call(
            token,
            crate::status::CallEvent::Progress(
                serde_json::json!({"type": "progress", "stage": "installing"}),
            ),
        );
        panel.update(cx, |_, cx| cx.notify());
        draw(cx);
        assert!(cx.debug_bounds("env-update-progress").is_some());

        server_maintenance::on_call(
            token,
            crate::status::CallEvent::Failed("Server update failed: disk full".into()),
        );
        panel.update(cx, |_, cx| cx.notify());
        draw(cx);
        assert!(cx.debug_bounds("env-update-failed").is_some());
        assert!(cx.debug_bounds("env-update-maint-env").is_some());

        crate::environments::set_sender_for_test("maint-env", None);
        environment_state::remove("maint-env");
    }

    #[gpui::test]
    fn desktop_managed_update_uses_the_desktop_handoff(cx: &mut gpui::TestAppContext) {
        let id = "maint-desktop";
        let mut env = remote(id, "Desktop Env");
        env.permission = PermissionState::granted(ScopeRequirement::EnvironmentMaintain);
        let (sender, calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(id, Some(sender));
        server_maintenance::upsert_descriptor(
            id,
            "Desktop Env",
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
        let (panel, ref mut cx) = open(cx, vec![env]);
        click(cx, "env-update-maint-desktop");
        let (token, payload) = expect_call(&calls, Call::UpdateServerWithProgress);
        assert_eq!(
            payload["targetVersion"],
            server_maintenance::client_server_version()
        );

        let target = server_maintenance::client_server_version();
        let commit = server_maintenance::on_call(
            token,
            crate::status::CallEvent::Progress(serde_json::json!({
                "type": "complete",
                "result": {
                    "method": "desktop-app",
                    "targetVersion": target,
                    "desktopUpdateToken": "prepared-desktop"
                }
            })),
        );
        assert_eq!(commit.as_deref(), Some("prepared-desktop"));
        panel.update(cx, |_, cx| cx.notify());
        draw(cx);
        assert!(cx.debug_bounds("env-update-maint-desktop").is_none());
        assert!(cx.debug_bounds("env-update-progress").is_some());

        server_maintenance::on_transport_loss(id, "socket closed");
        server_maintenance::on_lifecycle_event(
            id,
            &serde_json::json!({"type": "ready", "payload": {
                "at": "after",
                "environment": {"serverVersion": target}
            }}),
        );
        assert_eq!(
            server_maintenance::get(id).unwrap().update,
            UpdateState::Idle
        );
        crate::environments::set_sender_for_test(id, None);
        environment_state::remove(id);
    }
}
