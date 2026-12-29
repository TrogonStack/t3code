//! The Sandboxes tab. Each environment's `server.getConfig` capability gates a real
//! `server.getSandboxInventory` read; the panel only displays the returned inventory.

use super::broker_sandboxes_panel::{BrokerSandboxesEvent, BrokerSandboxesPanel};
use super::components::{
    card, group, note_row, row, row_with_status, row_with_status_preview, section,
    section_with_action,
};
use super::devices_panel::widgets::{Variant, spinner, xs_button};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_broker_sandboxes::EnvironmentSummary as BrokerEnvironmentSummary;
use crate::settings_labs::Environment;
use crate::settings_sandboxes::{
    self as sandboxes, ConfigurationStatus, Execution, GuestState, InventoryState,
    InventorySummary, SandboxInventory, WorkspaceReservation,
};
use crate::status::CallEvent;
use crate::usage_data::{Zone, format_date_time_medium};
use gpui::{
    AnyElement, ElementId, InteractiveElement, IntoElement, ParentElement, Render, ScrollAnchor,
    ScrollHandle, Styled, Subscription, div,
};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Support {
    #[default]
    Unknown,
    Checking,
    Supported,
    Refreshing,
    Unsupported,
    Denied,
    Failed(String),
}

#[derive(Default)]
struct Load {
    config_request: Option<u64>,
    inventory_request: Option<u64>,
    support: Support,
    inventory: InventoryState,
    permission: PermissionState,
}

impl Load {
    fn pending(&self) -> bool {
        self.config_request.is_some() || self.inventory_request.is_some()
    }
}

enum View<'a> {
    Offline,
    CheckingAccess,
    PermissionRequired,
    Unsupported,
    Loading,
    Error(&'a str),
    Ready(&'a SandboxInventory),
}

pub struct SandboxesPanel {
    actions: ActionSender,
    broker: Entity<BrokerSandboxesPanel>,
    scope: Entity<ScopeBar>,
    active: bool,
    wide: bool,
    zone: Zone,
    loads: std::collections::HashMap<String, Load>,
    thread_titles: HashMap<String, crate::projects::ThreadTitles>,
    pools_open: HashSet<String>,
    details_open: HashSet<(String, String)>,
    focused_environment: Option<String>,
    scroll_anchor: ScrollAnchor,
    scroll_pending: bool,
    _broker_events: Subscription,
    _scope_subscription: Subscription,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SandboxesEvent {
    OpenEnvironments,
    OpenThread {
        environment: String,
        thread_id: String,
    },
}

impl gpui::EventEmitter<SandboxesEvent> for SandboxesPanel {}

impl SandboxesPanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&scope, |this, _, cx| this.sync_environments(cx));
        let broker = cx.new(|cx| BrokerSandboxesPanel::new(actions.clone(), cx));
        let broker_events =
            cx.subscribe(
                &broker,
                |_, _, event: &BrokerSandboxesEvent, cx| match event {
                    BrokerSandboxesEvent::OpenThread {
                        environment,
                        thread_id,
                    } => cx.emit(SandboxesEvent::OpenThread {
                        environment: environment.clone(),
                        thread_id: thread_id.clone(),
                    }),
                },
            );
        Self {
            actions,
            broker,
            scope,
            active: false,
            wide: true,
            zone: Zone::detect(),
            loads: std::collections::HashMap::new(),
            thread_titles: HashMap::new(),
            pools_open: HashSet::new(),
            details_open: HashSet::new(),
            focused_environment: None,
            scroll_anchor: ScrollAnchor::for_handle(ScrollHandle::new()),
            scroll_pending: false,
            _broker_events: broker_events,
            _scope_subscription: subscription,
        }
    }

    pub(super) fn set_scroll_handle(&mut self, scroll: ScrollHandle) {
        self.scroll_anchor = ScrollAnchor::for_handle(scroll);
    }

    /// Like Archive, the tab starts reading only while it is on screen.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.broker
            .update(cx, |broker, cx| broker.set_active(active, cx));
        self.loads.clear();
        self.pools_open.clear();
        self.details_open.clear();
        self.focused_environment = None;
        self.scroll_pending = false;
        if active {
            self.sync_environments(cx);
        } else {
            cx.notify();
        }
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub(super) fn sender_for(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    /// The scope bar's current environments, for sibling settings surfaces.
    pub(super) fn scope_data(&self, cx: &App) -> crate::settings_labs::ScopeData {
        self.scope.read(cx).data().clone()
    }

    fn sync_environments(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let environments = self.scope.read(cx).data().environments.clone();
        let ids: HashSet<&str> = environments
            .iter()
            .map(|environment| environment.id.as_str())
            .collect();
        self.loads.retain(|id, _| ids.contains(id.as_str()));
        for environment in &environments {
            if !environment.connected {
                self.loads.insert(environment.id.clone(), Load::default());
                continue;
            }
            let mut check_capability = false;
            {
                let load = self.loads.entry(environment.id.clone()).or_default();
                if load.permission != environment.permission {
                    *load = Load {
                        permission: environment.permission.clone(),
                        ..Load::default()
                    };
                }
                match &environment.permission {
                    PermissionState::Unknown => {}
                    PermissionState::Known(grants) => {
                        if grants.grants(ScopeRequirement::OrchestrationRead) {
                            check_capability = true;
                        } else {
                            load.support = Support::Denied;
                        }
                    }
                }
            }
            if check_capability {
                self.ensure_config(environment);
            }
        }
        let senders = environments
            .iter()
            .filter_map(|environment| {
                self.sender_for(&environment.id)
                    .map(|sender| (environment.id.clone(), sender))
            })
            .collect();
        self.broker.update(cx, |broker, cx| {
            broker.sync_environments(&environments, senders, cx);
        });
        cx.notify();
    }

    pub(super) fn environment_summary(
        &self,
        environment: &str,
        cx: &App,
    ) -> Option<InventorySummary> {
        let environment = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)?;
        self.environment_summary_for(environment)
    }

    fn environment_summary_for(&self, environment: &Environment) -> Option<InventorySummary> {
        if !environment.connected
            || !environment
                .permission
                .grants(ScopeRequirement::OrchestrationRead)
        {
            return None;
        }
        let load = self.loads.get(&environment.id)?;
        match self.view(environment, Some(load)) {
            View::Ready(inventory) if !inventory.summary_hidden() => Some(inventory.summary()),
            View::Error(_) => Some(InventorySummary::Unavailable),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn set_inventory_for_test(
        &mut self,
        environment: &str,
        inventory: SandboxInventory,
    ) {
        let load = self.loads.entry(environment.to_owned()).or_default();
        load.support = Support::Supported;
        load.inventory = InventoryState::Ready(inventory);
    }

    #[cfg(test)]
    pub(super) fn seed_environment_for_test(
        &mut self,
        environment: &str,
        permission: PermissionState,
        inventory: SandboxInventory,
    ) {
        let load = self.loads.entry(environment.to_owned()).or_default();
        load.permission = permission;
        load.support = Support::Supported;
        load.inventory = InventoryState::Ready(inventory);
    }

    #[cfg(test)]
    pub(super) fn focused_environment(&self) -> Option<&str> {
        self.focused_environment.as_deref()
    }

    #[cfg(test)]
    pub(super) fn set_broker_for_test(
        &mut self,
        environment: &str,
        list: crate::settings_broker_sandboxes::BrokerSandboxList,
        cx: &mut Context<Self>,
    ) {
        self.broker.update(cx, |broker, cx| {
            broker.set_inventory_for_test(environment, list, cx);
        });
    }

    pub(super) fn reveal_environment(&mut self, environment: &str, cx: &mut Context<Self>) {
        self.focused_environment = Some(environment.to_owned());
        self.scroll_pending = true;
        cx.notify();
    }

    pub(super) fn set_thread_titles(
        &mut self,
        titles: HashMap<String, crate::projects::ThreadTitles>,
        cx: &mut Context<Self>,
    ) {
        if self.thread_titles != titles {
            self.thread_titles = titles;
            cx.notify();
        }
    }

    pub(super) fn broker_environment_summary(
        &self,
        environment: &str,
        cx: &App,
    ) -> Option<BrokerEnvironmentSummary> {
        let environment = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        self.broker
            .read(cx)
            .environment_summary(environment, now, cx)
    }

    fn ensure_config(&mut self, environment: &Environment) {
        if !environment
            .permission
            .grants(ScopeRequirement::OrchestrationRead)
        {
            return;
        }
        if self.loads.get(&environment.id).is_some_and(|load| {
            load.config_request.is_some()
                || !matches!(load.support, Support::Unknown | Support::Refreshing)
        }) {
            return;
        }
        let Some(sender) = self.sender_for(&environment.id) else {
            self.loads.insert(
                environment.id.clone(),
                Load {
                    support: Support::Failed(tr("The environment is not connected.")),
                    permission: environment.permission.clone(),
                    ..Load::default()
                },
            );
            return;
        };
        let token = sandboxes::next_token();
        let action = Action::Call {
            token,
            call: Call::GetConfig,
            payload: serde_json::json!({}),
        };
        let load = self.loads.entry(environment.id.clone()).or_default();
        if sender.try_send(action).is_ok() {
            load.config_request = Some(token);
            if load.support != Support::Refreshing {
                load.support = Support::Checking;
            }
        } else {
            load.support = Support::Failed(tr("The environment is not connected."));
        }
    }

    fn request_inventory(&mut self, environment: &str, cx: &App) {
        let allowed = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .is_some_and(|candidate| {
                candidate
                    .permission
                    .grants(ScopeRequirement::OrchestrationRead)
            });
        let Some(load) = self.loads.get(environment) else {
            return;
        };
        if load.inventory_request.is_some() {
            return;
        }
        if !allowed {
            let load = self
                .loads
                .get_mut(environment)
                .expect("the inventory load was checked above");
            load.support = Support::Denied;
            load.inventory = InventoryState::Idle;
            return;
        }
        let sender = self.sender_for(environment);
        let load = self
            .loads
            .get_mut(environment)
            .expect("the inventory load was checked above");
        if !matches!(load.inventory, InventoryState::Ready(_)) {
            load.inventory = InventoryState::Loading;
        }
        let Some(sender) = sender else {
            load.inventory
                .settle(Err(tr("The environment is not connected.")));
            return;
        };
        let token = sandboxes::next_token();
        let action = Action::Call {
            token,
            call: Call::GetSandboxInventory,
            payload: serde_json::json!({}),
        };
        if sender.try_send(action).is_ok() {
            load.inventory_request = Some(token);
        } else {
            load.inventory
                .settle(Err(tr("The environment is not connected.")));
        }
    }

    fn refresh(&mut self, environment: &str, cx: &mut Context<Self>) {
        let Some(permission) = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| (candidate.connected, candidate.permission.clone()))
        else {
            return;
        };
        if !self.active || !permission.0 {
            return;
        }
        if !permission.1.grants(ScopeRequirement::OrchestrationRead) {
            self.sync_environments(cx);
            return;
        }
        if let Some(load) = self.loads.get_mut(environment) {
            let keep_inventory = matches!(load.inventory, InventoryState::Ready(_));
            load.config_request = None;
            load.inventory_request = None;
            load.support = if keep_inventory
                || matches!(load.support, Support::Supported | Support::Refreshing)
            {
                Support::Refreshing
            } else {
                Support::Unknown
            };
            if !keep_inventory {
                load.inventory = InventoryState::Idle;
            }
        }
        self.sync_environments(cx);
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if self
            .broker
            .update(cx, |broker, cx| broker.on_call(token, event.clone(), cx))
        {
            return;
        }
        if let Some(environment) = self
            .loads
            .iter()
            .find(|(_, load)| load.config_request == Some(token))
            .map(|(environment, _)| environment.clone())
        {
            self.settle_config(&environment, token, event, cx);
            return;
        }
        if let Some(environment) = self
            .loads
            .iter()
            .find(|(_, load)| load.inventory_request == Some(token))
            .map(|(environment, _)| environment.clone())
        {
            self.settle_inventory(&environment, token, event, cx);
        }
    }

    fn settle_config(
        &mut self,
        environment: &str,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) {
        let broker_capability = match &event {
            CallEvent::Done(config) => Some(
                crate::settings_broker_sandboxes::supports_broker_sandboxes(config),
            ),
            _ => None,
        };
        if matches!(event, CallEvent::Progress(_)) {
            if let Some(load) = self.loads.get_mut(environment) {
                load.config_request = Some(token);
            }
            return;
        }
        let mut read_inventory = false;
        if let Some(load) = self.loads.get_mut(environment) {
            load.config_request = None;
            match event {
                CallEvent::Done(config) => {
                    if sandboxes::supports_inventory(&config) {
                        load.support = Support::Supported;
                        read_inventory = true;
                    } else {
                        load.support = Support::Unsupported;
                        load.inventory = InventoryState::Idle;
                        load.inventory_request = None;
                    }
                }
                CallEvent::Failed(message) => {
                    let denied = sandboxes::permission_denied(&message);
                    load.support = if denied {
                        Support::Denied
                    } else {
                        Support::Failed(message)
                    };
                    if denied || !matches!(load.inventory, InventoryState::Ready(_)) {
                        load.inventory = InventoryState::Idle;
                    }
                    load.inventory_request = None;
                }
                CallEvent::Progress(_) => {}
            }
        }
        if read_inventory {
            self.request_inventory(environment, cx);
        }
        if let Some(supported) = broker_capability {
            let environment = self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .find(|candidate| candidate.id == environment)
                .cloned();
            if let Some(environment) = environment {
                self.broker.update(cx, |broker, cx| {
                    broker.set_supported(&environment, supported, cx);
                });
            }
        }
        cx.notify();
    }

    fn settle_inventory(
        &mut self,
        environment: &str,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, CallEvent::Progress(_)) {
            if let Some(load) = self.loads.get_mut(environment) {
                load.inventory_request = Some(token);
            }
            return;
        }
        let Some(load) = self.loads.get_mut(environment) else {
            return;
        };
        load.inventory_request = None;
        match event {
            CallEvent::Done(value) => {
                load.inventory.settle(SandboxInventory::decode(value));
            }
            CallEvent::Failed(message) => {
                if sandboxes::permission_denied(&message) {
                    load.support = Support::Denied;
                    load.inventory = InventoryState::Idle;
                } else {
                    load.inventory.settle(Err(message));
                }
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn view<'a>(&self, environment: &Environment, load: Option<&'a Load>) -> View<'a> {
        if !environment.connected {
            return View::Offline;
        }
        let Some(load) = load else {
            return View::CheckingAccess;
        };
        match &load.support {
            Support::Denied => View::PermissionRequired,
            Support::Unsupported => View::Unsupported,
            Support::Unknown | Support::Checking => View::CheckingAccess,
            Support::Failed(message) => View::Error(message),
            Support::Supported | Support::Refreshing => match &load.inventory {
                InventoryState::Ready(inventory) => View::Ready(inventory),
                InventoryState::Failed(message) => View::Error(message),
                InventoryState::Idle | InventoryState::Loading => View::Loading,
            },
        }
    }

    fn refresh_control(
        &self,
        environment: &Environment,
        load: Option<&Load>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !environment.connected
            || !environment
                .permission
                .grants(ScopeRequirement::OrchestrationRead)
        {
            return None;
        }
        if load.is_some_and(|load| {
            matches!(
                load.support,
                Support::Unknown | Support::Checking | Support::Unsupported | Support::Denied
            )
        }) {
            return None;
        }
        let pending = load.is_some_and(Load::pending);
        let id = environment.id.clone();
        let view = cx.entity();
        let selector = format!("sandbox-refresh-{}", environment.id);
        Some(
            xs_button(
                format!("sandbox-refresh-{}", environment.id),
                Variant::GhostMuted,
                !pending,
                cx,
            )
            .child(if pending {
                spinner(12., Tokens::of(cx).muted_foreground)
            } else {
                Icon::new(Icons::RefreshCw).size_3p5().into_any_element()
            })
            .child(tr("Refresh"))
            .debug_selector(move || selector.clone())
            .when(!pending, |button| {
                button.on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.refresh(&id, cx));
                })
            })
            .into_any_element(),
        )
    }

    fn render_environment(
        &self,
        environment: &Environment,
        zone: &Zone,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let load = self.loads.get(&environment.id);
        let view = self.view(environment, load);
        let actions = self.refresh_control(environment, load, cx).map(|refresh| {
            h_flex()
                .gap_1()
                .child(
                    xs_button(
                        format!("sandbox-environments-{}", environment.id),
                        Variant::GhostMuted,
                        true,
                        cx,
                    )
                    .child(tr("Environments"))
                    .child(Icon::new(Icons::ArrowUpRight).size_3p5())
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(SandboxesEvent::OpenEnvironments);
                    })),
                )
                .child(refresh)
                .into_any_element()
        });
        let mut rows = Vec::new();
        match view {
            View::Offline => {
                let selector = format!("sandbox-offline-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            tr("Environment offline"),
                            tr("Connect this environment to view its sandbox inventory."),
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::CheckingAccess => {
                let selector = format!("sandbox-checking-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            tr("Checking access…"),
                            tr("Reading this environment's sandbox capability."),
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::PermissionRequired => {
                let selector = format!("sandbox-permission-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            tr("Permission required"),
                            tr("Pair this connection with permission to view threads to see its sandboxes."),
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::Unsupported => {
                let selector = format!("sandbox-unsupported-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            tr("Sandbox inventory unavailable"),
                            tr("Update T3 Code on this environment to view its sandboxes."),
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::Loading => {
                let selector = format!("sandbox-loading-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            tr("Loading sandboxes…"),
                            tr("Reading workspace pools and reservations."),
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::Error(message) => {
                let selector = format!("sandbox-inventory-error-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            tr("Could not load sandbox inventory"),
                            message.to_owned(),
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::Ready(inventory) => {
                if inventory.configuration_status == ConfigurationStatus::Error {
                    let selector = format!("sandbox-configuration-error-{}", environment.id);
                    rows.push(
                        div()
                            .debug_selector(move || selector.clone())
                            .child(row(
                                tr("Configuration needs attention"),
                                tr("The environment could not read its workspace pool configuration. Existing workspace reservations are shown below."),
                                None,
                                div().into_any_element(),
                                self.wide,
                                cx,
                            ))
                            .into_any_element(),
                    );
                }
                if inventory.workspaces.is_empty() {
                    let description = if inventory.configuration_status
                        == ConfigurationStatus::NotConfigured
                    {
                        "Configure workspace pools on this environment to run threads in managed workspaces and sandboxes."
                    } else {
                        "Reserved workspaces appear here when a thread uses a workspace pool."
                    };
                    let selector = format!("sandbox-no-reservations-{}", environment.id);
                    rows.push(
                        div()
                            .debug_selector(move || selector.clone())
                            .child(row(
                                tr("No workspace reservations."),
                                description,
                                None,
                                div().into_any_element(),
                                self.wide,
                                cx,
                            ))
                            .into_any_element(),
                    );
                } else {
                    rows.extend(
                        inventory
                            .workspaces
                            .iter()
                            .map(|workspace| self.workspace_row(environment, workspace, zone, cx)),
                    );
                }
                rows.push(
                    note_row(
                        tr("The sandbox service has not reported an execution host. States reflect recorded lease operations; refresh does not check worker health."),
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        let mut sections = self.broker.update(cx, |broker, cx| {
            broker.render_environment(environment, self.wide, cx)
        });
        sections.push(
            section_with_action(
                format!("Managed by {}", environment.label),
                actions,
                group(rows, cx),
            )
            .into_any_element(),
        );
        if let View::Ready(inventory) = view {
            sections.push(self.pools_section(environment, inventory, cx));
        }
        sections
    }

    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.broker
            .update(cx, |broker, cx| broker.overlay(window, cx))
    }

    pub fn close_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        self.broker
            .update(cx, |broker, cx| broker.close_overlay(cx))
    }

    fn pools_section(
        &self,
        environment: &Environment,
        inventory: &SandboxInventory,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let open = self.pools_open.contains(&environment.id);
        let host_selector = format!("sandbox-pool-host-{}", environment.id);
        let mut rows = vec![
            div()
                .debug_selector(move || host_selector.clone())
                .child(row(
                    tr("Host-managed configuration"),
                    tr("Pool configuration is managed on the host. Restart the environment after changing it."),
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                ))
                .into_any_element(),
        ];
        if inventory.configuration_status == ConfigurationStatus::Unsupported {
            let selector = format!("sandbox-pool-unsupported-{}", environment.id);
            rows.push(
                div()
                    .debug_selector(move || selector.clone())
                    .child(note_row(
                        tr("Managed workspaces are unavailable on this host"),
                        false,
                        cx,
                    ))
                    .into_any_element(),
            );
        } else if inventory.projects.is_empty() {
            let selector = format!("sandbox-pool-empty-{}", environment.id);
            rows.push(
                div()
                    .debug_selector(move || selector.clone())
                    .child(note_row(tr("No workspace pools configured"), false, cx))
                    .into_any_element(),
            );
        } else {
            for project in &inventory.projects {
                let mut details = vec![
                    format!("Project: {}", project.project_root),
                    format!("Pool: {}", project.pool_root),
                ];
                if let Some(profile) = &project.profile {
                    details.push(format!("Sandbox connection profile: {profile}"));
                }
                let selector = format!("sandbox-pool-row-{}-{}", environment.id, rows.len());
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row_with_status(
                            project.repository.clone(),
                            format!(
                                "{} · {} slot{}",
                                project.execution.label(),
                                project.slot_count,
                                if project.slot_count == 1 { "" } else { "s" }
                            ),
                            Some(details.join(" · ").into()),
                            div().into_any_element(),
                            self.wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
        }
        let count = inventory.pool_count();
        let id = environment.id.clone();
        let toggle = cx.listener(move |this, _, _, cx| this.toggle_pool(&id, cx));
        let chevron = Icon::new(Icons::ChevronRight)
            .size(px(16.))
            .text_color(theme.muted_foreground);
        let chevron = if open {
            chevron.rotate(gpui::turns(0.25))
        } else {
            chevron
        };
        let selector = format!("sandbox-pools-toggle-{}", environment.id);
        let header = h_flex()
            .id(ElementId::Name(
                format!("sandbox-pools-{}", environment.id).into(),
            ))
            .min_h(px(44.))
            .items_center()
            .gap_2()
            .px_3()
            .cursor_pointer()
            .on_click(toggle)
            .debug_selector(move || selector.clone())
            .child(chevron)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("Workspace pools managed by {}", environment.label)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{count} pool{}", if count == 1 { "" } else { "s" })),
            );
        let divider = theme.border.opacity(0.5);
        let mut body = v_flex().border_t_1().border_color(divider);
        for (index, row) in rows.into_iter().enumerate() {
            if index > 0 {
                body = body.child(div().h(px(1.)).w_full().bg(divider));
            }
            body = body.child(row);
        }
        card(cx)
            .child(header)
            .when(open, |card| card.child(body))
            .into_any_element()
    }

    fn toggle_pool(&mut self, environment: &str, cx: &mut Context<Self>) {
        if !self.pools_open.remove(environment) {
            self.pools_open.insert(environment.to_owned());
        }
        cx.notify();
    }

    fn toggle_reservation_details(
        &mut self,
        environment: &str,
        thread: &str,
        cx: &mut Context<Self>,
    ) {
        let key = (environment.to_owned(), thread.to_owned());
        if !self.details_open.remove(&key) {
            self.details_open.insert(key);
        }
        cx.notify();
    }

    fn workspace_row(
        &self,
        environment: &Environment,
        workspace: &WorkspaceReservation,
        zone: &Zone,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self.workspace_title(&environment.id, workspace);
        let mut state = match workspace.guest_state {
            None => tr("Reserved"),
            Some(GuestState::Planned) => tr("Planned"),
            Some(GuestState::Creating) => tr("Creating"),
            Some(GuestState::Ready) => tr("Ready (recorded)"),
            Some(GuestState::Stopping) => tr("Stopping"),
            Some(GuestState::Stopped) => tr("Stopped"),
        };
        if workspace.expired {
            state.push_str(" · Lease expired");
        }
        state.push_str(" · Execution host: Not reported");
        let key = (environment.id.clone(), workspace.thread_id.clone());
        let open = self.details_open.contains(&key);
        let deadline = workspace.deadline_ms.map(|deadline| {
            i64::try_from(deadline).map_or_else(
                |_| deadline.to_string(),
                |deadline| format_date_time_medium(deadline, zone),
            )
        });
        let theme = Tokens::of(cx);
        let id = environment.id.clone();
        let thread = workspace.thread_id.clone();
        let toggle =
            cx.listener(move |this, _, _, cx| this.toggle_reservation_details(&id, &thread, cx));
        let chevron = Icon::new(Icons::ChevronRight).size(px(12.));
        let chevron = if open {
            chevron.rotate(gpui::turns(0.25))
        } else {
            chevron
        };
        let selector = format!(
            "sandbox-reservation-details-{}-{}",
            environment.id, workspace.thread_id
        );
        let details_button = xs_button(
            format!(
                "sandbox-reservation-details-{}-{}",
                environment.id, workspace.thread_id
            ),
            Variant::GhostMuted,
            true,
            cx,
        )
        .child(chevron)
        .child(tr("Details"))
        .debug_selector(move || selector.clone())
        .on_click(toggle);
        let mut content = v_flex().child(
            h_flex()
                .min_h(px(32.))
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .children(deadline.map(|deadline| format!("Lease deadline: {deadline}"))),
                )
                .child(details_button),
        );
        if open {
            let mut details = vec![
                ("Managing environment", environment.label.clone(), false),
                ("Repository", workspace.repository.clone(), false),
                ("Project", workspace.project_root.clone(), true),
            ];
            if let Some(path) = &workspace.path {
                details.push(("Workspace", path.clone(), true));
            }
            let selector = format!(
                "sandbox-reservation-details-open-{}-{}",
                environment.id, workspace.thread_id
            );
            content = content.child(
                v_flex()
                    .debug_selector(move || selector.clone())
                    .gap_2()
                    .pb_3()
                    .text_xs()
                    .children(details.into_iter().map(|(label, value, mono)| {
                        h_flex()
                            .items_start()
                            .gap_4()
                            .child(
                                div()
                                    .w(px(152.))
                                    .flex_shrink_0()
                                    .text_color(theme.muted_foreground)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .when(mono, |value| value.font_family("monospace"))
                                    .child(value),
                            )
                    })),
            );
        }
        let open_thread = {
            let environment_id = environment.id.clone();
            let thread_id = workspace.thread_id.clone();
            let selector = format!(
                "sandbox-open-thread-{}-{}",
                environment.id, workspace.thread_id
            );
            xs_button(
                format!(
                    "sandbox-open-thread-{}-{}",
                    environment.id, workspace.thread_id
                ),
                Variant::Outline,
                true,
                cx,
            )
            .child(tr("Open thread"))
            .child(Icon::new(Icons::ArrowUpRight).size_3p5())
            .debug_selector(move || selector.clone())
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(SandboxesEvent::OpenThread {
                    environment: environment_id.clone(),
                    thread_id: thread_id.clone(),
                });
            }))
            .into_any_element()
        };
        row_with_status_preview(
            title,
            format!(
                "{} · {} · {}",
                workspace.repository,
                workspace.branch,
                workspace.execution.label()
            ),
            Some(state.into()),
            open_thread,
            content.into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }

    fn workspace_title(&self, environment: &str, workspace: &WorkspaceReservation) -> String {
        self.thread_titles
            .get(environment)
            .and_then(|threads| threads.get(&workspace.thread_id))
            .map(|title| title.trim())
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                match workspace.execution {
                    Execution::DarwinVm => "Sandbox workspace",
                    Execution::Host => "Managed workspace",
                }
                .to_owned()
            })
    }
}

impl Render for SandboxesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = self.scope.read(cx).data().clone();
        let environments = data.environments;
        let mut content = vec![
            note_row(
                tr("Each T3 environment manages its own workspace pools and thread sandboxes. Connecting to a remote environment shows the sandboxes it manages."),
                true,
                cx,
            )
            .into_any_element(),
        ];
        if !data.ready {
            content.push(
                div()
                    .debug_selector(|| "sandbox-environments-loading".to_owned())
                    .child(section(
                        tr("Environments"),
                        group(
                            vec![
                                row(
                                    tr("Loading environments…"),
                                    "",
                                    None,
                                    div().into_any_element(),
                                    self.wide,
                                    cx,
                                )
                                .into_any_element(),
                            ],
                            cx,
                        ),
                    ))
                    .into_any_element(),
            );
        } else if environments.is_empty() {
            let open = xs_button("sandboxes-open-environments", Variant::Outline, true, cx)
                .child(tr("Environments"))
                .debug_selector(|| "sandboxes-open-environments".to_owned())
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(SandboxesEvent::OpenEnvironments);
                }));
            content.push(
                div()
                    .debug_selector(|| "sandbox-environments-empty".to_owned())
                    .child(section(
                        tr("No environments connected"),
                        group(
                            vec![
                                row(
                                    tr("Connect an environment to see its sandboxes"),
                                    "",
                                    None,
                                    open.into_any_element(),
                                    self.wide,
                                    cx,
                                )
                                .into_any_element(),
                            ],
                            cx,
                        ),
                    ))
                    .into_any_element(),
            );
        } else {
            for environment in &environments {
                let section_selector = format!("sandbox-environment-{}", environment.id);
                let mut section = v_flex()
                    .id(ElementId::Name(
                        format!("sandbox-environment-{}", environment.id).into(),
                    ))
                    .debug_selector(move || section_selector.clone())
                    .gap_8()
                    .children(self.render_environment(environment, &self.zone, cx));
                if self.focused_environment.as_deref() == Some(environment.id.as_str()) {
                    section = section
                        .rounded(px(12.))
                        .bg(Tokens::of(cx).accent.opacity(0.35))
                        .p_2();
                    if self.scroll_pending {
                        section = section.anchor_scroll(Some(self.scroll_anchor.clone()));
                        self.scroll_anchor.scroll_to(window, cx);
                        self.scroll_pending = false;
                    }
                }
                content.push(section.into_any_element());
            }
        }
        v_flex().w_full().gap_8().children(content)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, draw};
    use super::*;
    use crate::projects::MachineKind;
    use crate::settings_labs::ScopeData;

    fn scope(connected: bool, permission: PermissionState) -> ScopeData {
        ScopeData {
            ready: true,
            environments: vec![Environment {
                id: "primary".to_owned(),
                label: "Primary".to_owned(),
                address: String::new(),
                display_url: String::new(),
                machine: MachineKind::Desktop,
                connected,
                writable: true,
                permission,
            }],
            projects: Vec::new(),
        }
    }

    fn panel(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        gpui::Entity<SandboxesPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar
            });
            SandboxesPanel::new(actions.clone(), scope, cx)
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_active(true, cx));
        });
        (panel, calls, cx)
    }

    fn config(supported: bool) -> serde_json::Value {
        serde_json::json!({
            "environment": {"capabilities": {"sandboxInventory": supported}}
        })
    }

    fn config_with_broker(broker_sandboxes: bool) -> serde_json::Value {
        serde_json::json!({
            "environment": {"capabilities": {
                "sandboxInventory": true,
                "brokerSandboxes": broker_sandboxes
            }}
        })
    }

    fn broker_list_value() -> serde_json::Value {
        serde_json::json!({
            "configured": true,
            "conversationConfigured": true,
            "resources": [{
                "id": "resource-1",
                "name": "review-sandbox",
                "provider": "e2b",
                "leaseId": "lease-1",
                "state": "running",
                "deadlineMs": null,
                "createdAtMs": 1_000,
                "observedAtMs": 1_500,
                "conversationCount": 0
            }]
        })
    }

    fn inventory_value(thread: &str, repository: &str) -> serde_json::Value {
        serde_json::json!({
            "configured": true,
            "configurationStatus": "ready",
            "projects": [{
                "projectRoot": "/work/app",
                "repository": repository,
                "poolRoot": "/pools/app",
                "slotCount": 3,
                "execution": "darwin_vm",
                "profile": "sandbox",
                "providerInstanceId": "codex-1"
            }],
            "workspaces": [{
                "threadId": thread,
                "projectRoot": "/work/app",
                "repository": repository,
                "branch": "feature/sandboxes",
                "path": "/pools/app/slot-1",
                "execution": "darwin_vm",
                "guestState": "ready",
                "leaseId": "lease-1",
                "deadlineMs": 1_700_000_000_000u64,
                "expired": false
            }]
        })
    }

    fn inventory(thread: &str, repository: &str) -> SandboxInventory {
        SandboxInventory::decode(inventory_value(thread, repository)).expect("inventory")
    }

    fn expect_config(calls: &async_channel::Receiver<Action>) -> u64 {
        match calls.try_recv().expect("config call") {
            Action::Call {
                token,
                call: Call::GetConfig,
                ..
            } => token,
            other => panic!("expected server.getConfig, got {other:?}"),
        }
    }

    fn expect_inventory(calls: &async_channel::Receiver<Action>) -> u64 {
        match calls.try_recv().expect("inventory call") {
            Action::Call {
                token,
                call: Call::GetSandboxInventory,
                ..
            } => token,
            other => panic!("expected server.getSandboxInventory, got {other:?}"),
        }
    }

    fn expect_broker_list(calls: &async_channel::Receiver<Action>) -> u64 {
        match calls.try_recv().expect("sandboxes.list call") {
            Action::Call {
                token,
                call: Call::SandboxesList,
                payload,
            } => {
                assert_eq!(payload, serde_json::json!({}));
                token
            }
            other => panic!("expected sandboxes.list, got {other:?}"),
        }
    }

    fn settle(
        panel: &gpui::Entity<SandboxesPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        event: CallEvent,
    ) {
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.on_call(token, event, cx)));
    }

    fn seed(
        panel: &gpui::Entity<SandboxesPanel>,
        cx: &mut gpui::VisualTestContext,
        support: Support,
        inventory: InventoryState,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let load = panel.loads.get_mut("primary").expect("primary load");
                load.support = support;
                load.inventory = inventory;
                cx.notify();
            });
        });
    }

    #[gpui::test]
    fn inventory_queries_start_with_known_read_scope(cx: &mut gpui::TestAppContext) {
        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (panel, calls, ref mut cx) = panel(cx, data);

        assert!(matches!(
            calls.try_recv(),
            Ok(Action::Call {
                call: Call::GetConfig,
                ..
            })
        ));
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).loads["primary"].support.clone()),
            Support::Checking
        );
    }

    #[gpui::test]
    fn inventory_waits_while_read_scope_is_unknown(cx: &mut gpui::TestAppContext) {
        let data = scope(true, PermissionState::Unknown);
        let environment = data.environments[0].clone();
        let (panel, calls, ref mut cx) = panel(cx, data);

        assert!(calls.try_recv().is_err());
        let support = cx.update(|_, cx| panel.read(cx).loads["primary"].support.clone());
        assert_eq!(support, Support::Unknown);
        let view = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let load = panel.loads.get("primary");
            match panel.view(&environment, load) {
                View::CheckingAccess => "checking",
                _ => "other",
            }
        });
        assert_eq!(view, "checking");
    }

    #[gpui::test]
    fn inventory_shows_denial_only_for_a_known_missing_scope(cx: &mut gpui::TestAppContext) {
        let data = scope(true, PermissionState::denied());
        let environment = data.environments[0].clone();
        let (panel, calls, ref mut cx) = panel(cx, data);

        assert!(calls.try_recv().is_err());
        let support = cx.update(|_, cx| panel.read(cx).loads["primary"].support.clone());
        assert_eq!(support, Support::Denied);
        let view = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let load = panel.loads.get("primary");
            match panel.view(&environment, load) {
                View::PermissionRequired => "denied",
                _ => "other",
            }
        });
        assert_eq!(view, "denied");
    }

    #[gpui::test]
    fn inventory_is_offline_before_permission_is_considered(cx: &mut gpui::TestAppContext) {
        let data = scope(
            false,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let environment = data.environments[0].clone();
        let (panel, calls, ref mut cx) = panel(cx, data);

        assert!(calls.try_recv().is_err());
        let view = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let load = panel.loads.get("primary");
            match panel.view(&environment, load) {
                View::Offline => "offline",
                _ => "other",
            }
        });
        assert_eq!(view, "offline");
    }

    #[gpui::test]
    fn summary_visibility_follows_support_configuration_and_errors(cx: &mut gpui::TestAppContext) {
        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (panel, _calls, ref mut cx) = panel(cx, data);

        seed(
            &panel,
            cx,
            Support::Supported,
            InventoryState::Ready(SandboxInventory {
                configured: false,
                configuration_status: ConfigurationStatus::NotConfigured,
                projects: Vec::new(),
                workspaces: Vec::new(),
            }),
        );
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).environment_summary("primary", cx)),
            None
        );

        seed(
            &panel,
            cx,
            Support::Supported,
            InventoryState::Ready(SandboxInventory {
                configured: true,
                configuration_status: ConfigurationStatus::Error,
                projects: Vec::new(),
                workspaces: Vec::new(),
            }),
        );
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).environment_summary("primary", cx)),
            Some(InventorySummary::ConfigurationError)
        );

        seed(
            &panel,
            cx,
            Support::Supported,
            InventoryState::Failed("Could not read sandbox workspace reservations.".to_owned()),
        );
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).environment_summary("primary", cx)),
            Some(InventorySummary::Unavailable)
        );
    }

    #[gpui::test]
    fn refresh_preserves_ready_rows_and_ignores_the_previous_request(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (panel, calls, ref mut cx) = panel(cx, data);
        let first_config = expect_config(&calls);
        settle(&panel, cx, first_config, CallEvent::Done(config(true)));
        let first_inventory = expect_inventory(&calls);
        settle(
            &panel,
            cx,
            first_inventory,
            CallEvent::Done(inventory_value("thread-before", "before")),
        );

        click(cx, "sandbox-refresh-primary");
        let second_config = expect_config(&calls);
        assert_ne!(first_config, second_config);
        assert!(matches!(
            cx.update(|_, cx| panel.read(cx).loads["primary"].inventory.clone()),
            InventoryState::Ready(_)
        ));

        settle(
            &panel,
            cx,
            first_inventory,
            CallEvent::Done(inventory_value("stale-thread", "stale")),
        );
        assert!(matches!(
            cx.update(|_, cx| panel.read(cx).loads["primary"].inventory.clone()),
            InventoryState::Ready(ref inventory) if inventory.workspaces[0].thread_id == "thread-before"
        ));

        settle(&panel, cx, second_config, CallEvent::Done(config(true)));
        let second_inventory = expect_inventory(&calls);
        assert_ne!(first_inventory, second_inventory);
        settle(
            &panel,
            cx,
            second_inventory,
            CallEvent::Done(inventory_value("thread-after", "after")),
        );
        assert!(matches!(
            cx.update(|_, cx| panel.read(cx).loads["primary"].inventory.clone()),
            InventoryState::Ready(ref inventory) if inventory.workspaces[0].thread_id == "thread-after"
        ));

        click(cx, "sandbox-refresh-primary");
        let third_config = expect_config(&calls);
        settle(
            &panel,
            cx,
            third_config,
            CallEvent::Failed("Could not refresh settings.".to_owned()),
        );
        draw(cx);
        assert!(cx.debug_bounds("sandbox-inventory-error-primary").is_some());
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).environment_summary("primary", cx)),
            Some(InventorySummary::Unavailable)
        );
    }

    #[gpui::test]
    fn folded_pools_and_reservation_details_toggle_from_native_clicks(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (panel, _calls, ref mut cx) = panel(cx, data);
        seed(
            &panel,
            cx,
            Support::Supported,
            InventoryState::Ready(inventory("thread-1", "example")),
        );

        draw(cx);
        assert!(cx.debug_bounds("sandbox-pools-toggle-primary").is_some());
        assert!(cx.debug_bounds("sandbox-pool-row-primary-1").is_none());
        click(cx, "sandbox-pools-toggle-primary");
        assert!(cx.update(|_, cx| panel.read(cx).pools_open.contains("primary")));
        assert!(cx.debug_bounds("sandbox-pool-row-primary-1").is_some());
        assert!(cx.debug_bounds("sandbox-pool-host-primary").is_some());
        click(cx, "sandbox-pools-toggle-primary");
        assert!(cx.debug_bounds("sandbox-pool-row-primary-1").is_none());

        assert!(cx.update(|_, cx| panel.read(cx).details_open.is_empty()));
        click(cx, "sandbox-reservation-details-primary-thread-1");
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .details_open
                .contains(&("primary".to_owned(), "thread-1".to_owned()))
        }));
        assert!(
            cx.debug_bounds("sandbox-reservation-details-open-primary-thread-1")
                .is_some()
        );
        click(cx, "sandbox-reservation-details-primary-thread-1");
        assert!(
            cx.debug_bounds("sandbox-reservation-details-open-primary-thread-1")
                .is_none()
        );
    }

    #[gpui::test]
    fn reservation_titles_and_open_thread_are_scoped_to_their_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let permission = PermissionState::granted(ScopeRequirement::OrchestrationRead);
        let environment = |id: &str, label: &str| Environment {
            id: id.to_owned(),
            label: label.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: false,
            permission: permission.clone(),
        };
        let data = ScopeData {
            ready: true,
            environments: vec![
                environment("primary", "Primary"),
                environment("linked", "Linked"),
            ],
            projects: Vec::new(),
        };
        let (panel, _calls, ref mut cx) = panel(cx, data);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .set_inventory_for_test("primary", inventory("thread-primary", "primary-repo"));
                panel.set_inventory_for_test("linked", inventory("thread-linked", "linked-repo"));
                for load in panel.loads.values_mut() {
                    load.permission = permission.clone();
                }
                cx.notify();
            });
        });
        let (events, received) = async_channel::unbounded();
        cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event: &SandboxesEvent, _| {
                let _ = events.try_send(event.clone());
            })
            .detach();
        });
        draw(cx);

        let primary = inventory("thread-primary", "primary-repo").workspaces[0].clone();
        let linked = inventory("thread-linked", "linked-repo").workspaces[0].clone();
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).workspace_title("primary", &primary)),
            "Sandbox workspace"
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_thread_titles(
                    HashMap::from([
                        (
                            "primary".to_owned(),
                            HashMap::from([(
                                "thread-primary".to_owned(),
                                "  Primary thread title  ".to_owned(),
                            )])
                            .into(),
                        ),
                        (
                            "linked".to_owned(),
                            HashMap::from([(
                                "thread-linked".to_owned(),
                                "Linked thread title".to_owned(),
                            )])
                            .into(),
                        ),
                    ]),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).workspace_title("primary", &primary)),
            "Primary thread title"
        );
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).workspace_title("linked", &linked)),
            "Linked thread title"
        );

        click(cx, "sandbox-open-thread-primary-thread-primary");
        assert_eq!(
            received.try_recv().expect("primary open thread event"),
            SandboxesEvent::OpenThread {
                environment: "primary".to_owned(),
                thread_id: "thread-primary".to_owned(),
            }
        );
        click(cx, "sandbox-open-thread-linked-thread-linked");
        assert_eq!(
            received.try_recv().expect("linked open thread event"),
            SandboxesEvent::OpenThread {
                environment: "linked".to_owned(),
                thread_id: "thread-linked".to_owned(),
            }
        );
    }

    #[gpui::test]
    fn unsupported_and_failed_inventory_have_their_own_rows_and_refresh_rules(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let environment = data.environments[0].clone();
        let (panel, calls, ref mut cx) = panel(cx, data);
        let token = expect_config(&calls);
        settle(&panel, cx, token, CallEvent::Done(config(false)));

        let (view, refresh) = cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let load = panel.loads.get("primary");
                let view = match panel.view(&environment, load) {
                    View::Unsupported => "unsupported",
                    _ => "other",
                };
                let refresh = panel.refresh_control(&environment, load, cx).is_some();
                (view, refresh)
            })
        });
        assert_eq!(view, "unsupported");
        assert!(!refresh);

        seed(
            &panel,
            cx,
            Support::Supported,
            InventoryState::Failed("Could not read sandbox workspace reservations.".to_owned()),
        );
        let (view, refresh) = cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let load = panel.loads.get("primary");
                let view = match panel.view(&environment, load) {
                    View::Error(_) => "error",
                    _ => "other",
                };
                let refresh = panel.refresh_control(&environment, load, cx).is_some();
                (view, refresh)
            })
        });
        assert_eq!(view, "error");
        assert!(refresh);
    }

    #[gpui::test]
    fn folded_pools_cover_empty_and_unsupported_configuration(cx: &mut gpui::TestAppContext) {
        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (panel, _calls, ref mut cx) = panel(cx, data);
        seed(
            &panel,
            cx,
            Support::Supported,
            InventoryState::Ready(SandboxInventory {
                configured: false,
                configuration_status: ConfigurationStatus::NotConfigured,
                projects: Vec::new(),
                workspaces: Vec::new(),
            }),
        );
        click(cx, "sandbox-pools-toggle-primary");
        assert!(cx.debug_bounds("sandbox-pool-empty-primary").is_some());
        assert!(cx.debug_bounds("sandbox-no-reservations-primary").is_some());

        seed(
            &panel,
            cx,
            Support::Supported,
            InventoryState::Ready(SandboxInventory {
                configured: true,
                configuration_status: ConfigurationStatus::Unsupported,
                projects: Vec::new(),
                workspaces: Vec::new(),
            }),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("sandbox-pool-unsupported-primary")
                .is_some()
        );
        assert!(cx.debug_bounds("sandbox-pool-empty-primary").is_none());
    }

    #[gpui::test]
    fn every_gating_and_empty_state_is_rendered(cx: &mut gpui::TestAppContext) {
        let data = scope(
            false,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (_panel_view, _calls, ref mut cx) = panel(cx, data);
        draw(cx);
        assert!(cx.debug_bounds("sandbox-offline-primary").is_some());

        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (panel_view, _calls, ref mut cx) = panel(cx, data);
        for (support, inventory, selector) in [
            (
                Support::Checking,
                InventoryState::Idle,
                "sandbox-checking-primary",
            ),
            (
                Support::Denied,
                InventoryState::Idle,
                "sandbox-permission-primary",
            ),
            (
                Support::Unsupported,
                InventoryState::Idle,
                "sandbox-unsupported-primary",
            ),
            (
                Support::Supported,
                InventoryState::Loading,
                "sandbox-loading-primary",
            ),
            (
                Support::Supported,
                InventoryState::Failed("no inventory".to_owned()),
                "sandbox-inventory-error-primary",
            ),
        ] {
            seed(&panel_view, cx, support, inventory);
            draw(cx);
            assert!(
                cx.debug_bounds(selector).is_some(),
                "{selector} should be painted"
            );
        }

        seed(
            &panel_view,
            cx,
            Support::Supported,
            InventoryState::Ready(SandboxInventory {
                configured: true,
                configuration_status: ConfigurationStatus::Error,
                projects: Vec::new(),
                workspaces: Vec::new(),
            }),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("sandbox-configuration-error-primary")
                .is_some()
        );
        assert!(cx.debug_bounds("sandbox-no-reservations-primary").is_some());

        let (_panel_view, _calls, ref mut cx) = panel(cx, ScopeData::default());
        draw(cx);
        assert!(cx.debug_bounds("sandbox-environments-loading").is_some());

        let (_panel_view, _calls, ref mut cx) = panel(
            cx,
            ScopeData {
                ready: true,
                environments: Vec::new(),
                projects: Vec::new(),
            },
        );
        draw(cx);
        assert!(cx.debug_bounds("sandbox-environments-empty").is_some());
    }

    #[gpui::test]
    fn broker_capability_starts_a_scoped_list_and_renders_the_e2b_section(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (panel, calls, ref mut cx) = panel(cx, data);
        let config_token = expect_config(&calls);
        settle(
            &panel,
            cx,
            config_token,
            CallEvent::Done(config_with_broker(true)),
        );
        let _native = expect_inventory(&calls);
        let broker = expect_broker_list(&calls);
        settle(&panel, cx, broker, CallEvent::Done(broker_list_value()));

        draw(cx);
        assert!(cx.debug_bounds("broker-summary-primary").is_some());
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).broker_environment_summary("primary", cx)),
            Some(
                crate::settings_broker_sandboxes::EnvironmentSummary::Available(
                    crate::settings_broker_sandboxes::BrokerSummary {
                        count: 1,
                        running: 1,
                        unknown: 0,
                    }
                )
            )
        );
    }
}
