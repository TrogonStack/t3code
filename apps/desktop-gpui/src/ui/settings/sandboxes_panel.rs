//! The Sandboxes tab. Each environment's `server.getConfig` capability gates a real
//! `server.getSandboxInventory` read; the panel only displays the returned inventory.

use super::components::{group, note_row, row, row_with_status, section, section_with_action};
use super::devices_panel::widgets::{Variant, xs_button};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_labs::Environment;
use crate::settings_sandboxes::{
    self as sandboxes, ConfigurationStatus, Execution, GuestState, InventoryState,
    SandboxInventory, WorkspaceReservation,
};
use crate::status::CallEvent;
use crate::usage_data::{Zone, format_date_time_medium};
use gpui::{AnyElement, IntoElement, ParentElement, Render, Styled, Subscription, div};
use std::collections::HashSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Support {
    #[default]
    Unknown,
    Checking,
    Supported,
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
    scope: Entity<ScopeBar>,
    active: bool,
    wide: bool,
    zone: Zone,
    loads: std::collections::HashMap<String, Load>,
    _scope_subscription: Subscription,
}

impl SandboxesPanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&scope, |this, _, cx| this.sync_environments(cx));
        Self {
            actions,
            scope,
            active: false,
            wide: true,
            zone: Zone::detect(),
            loads: std::collections::HashMap::new(),
            _scope_subscription: subscription,
        }
    }

    /// Like Archive, the tab starts reading only while it is on screen.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.loads.clear();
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

    fn sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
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
        cx.notify();
    }

    fn ensure_config(&mut self, environment: &Environment) {
        if !environment
            .permission
            .grants(ScopeRequirement::OrchestrationRead)
        {
            return;
        }
        if self.loads.get(&environment.id).is_some_and(|load| {
            load.config_request.is_some() || !matches!(load.support, Support::Unknown)
        }) {
            return;
        }
        let Some(sender) = self.sender(&environment.id) else {
            self.loads.insert(
                environment.id.clone(),
                Load {
                    support: Support::Failed("The environment is not connected.".to_owned()),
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
            load.support = Support::Checking;
        } else {
            load.support = Support::Failed("The environment is not connected.".to_owned());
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
        let sender = self.sender(environment);
        let load = self
            .loads
            .get_mut(environment)
            .expect("the inventory load was checked above");
        if !matches!(load.inventory, InventoryState::Ready(_)) {
            load.inventory = InventoryState::Loading;
        }
        let Some(sender) = sender else {
            load.inventory
                .settle(Err("The environment is not connected.".to_owned()));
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
                .settle(Err("The environment is not connected.".to_owned()));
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
            load.config_request = None;
            load.inventory_request = None;
            load.support = Support::Unknown;
            load.inventory = InventoryState::Idle;
        }
        self.sync_environments(cx);
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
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
                    load.support = if sandboxes::permission_denied(&message) {
                        Support::Denied
                    } else {
                        Support::Failed(message)
                    };
                    load.inventory = InventoryState::Idle;
                    load.inventory_request = None;
                }
                CallEvent::Progress(_) => {}
            }
        }
        if read_inventory {
            self.request_inventory(environment, cx);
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
        if let InventoryState::Ready(inventory) = &load.inventory {
            return View::Ready(inventory);
        }
        match &load.support {
            Support::Denied => View::PermissionRequired,
            Support::Unsupported => View::Unsupported,
            Support::Failed(message) => View::Error(message),
            Support::Supported => match &load.inventory {
                InventoryState::Failed(message) => View::Error(message),
                InventoryState::Idle | InventoryState::Loading => View::Loading,
                InventoryState::Ready(_) => unreachable!("ready inventory returned above"),
            },
            Support::Unknown | Support::Checking => View::CheckingAccess,
        }
    }

    fn refresh_control(
        &self,
        environment: &Environment,
        load: Option<&Load>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !environment.connected {
            return None;
        }
        let pending = load.is_some_and(Load::pending);
        let enabled = environment
            .permission
            .grants(ScopeRequirement::OrchestrationRead)
            && !pending;
        let id = environment.id.clone();
        let view = cx.entity();
        Some(
            xs_button(
                format!("sandbox-refresh-{}", environment.id),
                Variant::GhostMuted,
                enabled,
                cx,
            )
            .child(Icon::new(Icons::RefreshCw).size_3p5())
            .child(if pending { "Refreshing" } else { "Refresh" })
            .when(enabled, |button| {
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
        let refresh = self.refresh_control(environment, load, cx);
        let mut rows = Vec::new();
        match view {
            View::Offline => rows.push(
                row(
                    "Environment offline",
                    "Connect this environment to view its sandbox inventory.",
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            ),
            View::CheckingAccess => rows.push(
                row(
                    "Checking access…",
                    "Reading this environment's sandbox capability.",
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            ),
            View::PermissionRequired => rows.push(
                row(
                    "Permission required",
                    "Pair this connection with permission to view threads to see its sandboxes.",
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            ),
            View::Unsupported => rows.push(
                row(
                    "Sandbox inventory unavailable",
                    "Update T3 Code on this environment to view its sandboxes.",
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            ),
            View::Loading => rows.push(
                row(
                    "Loading sandboxes…",
                    "Reading workspace pools and reservations.",
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            ),
            View::Error(message) => rows.push(
                row(
                    "Could not load sandbox inventory",
                    message.to_owned(),
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            ),
            View::Ready(inventory) => {
                rows.push(
                    row(
                        "Sandbox inventory",
                        inventory.summary(),
                        None,
                        div().into_any_element(),
                        self.wide,
                        cx,
                    )
                    .into_any_element(),
                );
                if inventory.configuration_status == ConfigurationStatus::Error {
                    rows.push(
                        row(
                            "Configuration needs attention",
                            "The environment could not read its workspace pool configuration. Existing workspace reservations are shown below.",
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        )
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
                    rows.push(
                        row(
                            "No workspace reservations.",
                            description,
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        )
                        .into_any_element(),
                    );
                } else {
                    rows.extend(
                        inventory
                            .workspaces
                            .iter()
                            .map(|workspace| self.workspace_row(workspace, zone, cx)),
                    );
                }
                rows.push(
                    note_row(
                        "The sandbox service has not reported an execution host. States reflect recorded lease operations; refresh does not check worker health.",
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        let mut sections = vec![
            section_with_action(
                format!("Managed by {}", environment.label),
                refresh,
                group(rows, cx),
            )
            .into_any_element(),
        ];
        if let View::Ready(inventory) = view {
            sections.push(self.pools_section(environment, inventory, cx));
        }
        sections
    }

    fn pools_section(
        &self,
        environment: &Environment,
        inventory: &SandboxInventory,
        cx: &App,
    ) -> AnyElement {
        let mut rows = vec![
            row(
                "Host-managed configuration",
                "Pool configuration is managed on the host. Restart the environment after changing it.",
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        if inventory.configuration_status == ConfigurationStatus::Unsupported {
            rows.push(
                note_row("Managed workspaces are unavailable on this host", false, cx)
                    .into_any_element(),
            );
        } else if inventory.projects.is_empty() {
            rows.push(note_row("No workspace pools configured", false, cx).into_any_element());
        } else {
            for project in &inventory.projects {
                let mut details = vec![
                    format!("Project: {}", project.project_root),
                    format!("Pool: {}", project.pool_root),
                ];
                if let Some(profile) = &project.profile {
                    details.push(format!("Sandbox connection profile: {profile}"));
                }
                if let Some(provider) = &project.provider_instance_id {
                    details.push(format!("Provider: {provider}"));
                }
                rows.push(
                    row_with_status(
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
                    )
                    .into_any_element(),
                );
            }
        }
        let count = inventory.pool_count();
        section_with_action(
            format!("Workspace pools managed by {}", environment.label),
            Some(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(format!("{count} pool{}", if count == 1 { "" } else { "s" }))
                    .into_any_element(),
            ),
            group(rows, cx),
        )
        .into_any_element()
    }

    fn workspace_row(&self, workspace: &WorkspaceReservation, zone: &Zone, cx: &App) -> AnyElement {
        let title = if workspace.repository.trim().is_empty() {
            match workspace.execution {
                Execution::DarwinVm => "Sandbox workspace",
                Execution::Host => "Managed workspace",
            }
            .to_owned()
        } else {
            workspace.repository.clone()
        };
        let mut state = match workspace.guest_state {
            None => "Reserved".to_owned(),
            Some(GuestState::Planned) => "Planned".to_owned(),
            Some(GuestState::Creating) => "Creating".to_owned(),
            Some(GuestState::Ready) => "Ready (recorded)".to_owned(),
            Some(GuestState::Stopping) => "Stopping".to_owned(),
            Some(GuestState::Stopped) => "Stopped".to_owned(),
        };
        if workspace.expired {
            state.push_str(" · Lease expired");
        }
        state.push_str(" · Execution host: Not reported");
        let mut details = vec![state, format!("Project: {}", workspace.project_root)];
        if let Some(path) = &workspace.path {
            details.push(format!("Path: {path}"));
        }
        if let Some(lease) = &workspace.lease_id {
            details.push(format!("Lease: {lease}"));
        }
        if let Some(deadline) = workspace.deadline_ms {
            let label = i64::try_from(deadline).map_or_else(
                |_| deadline.to_string(),
                |deadline| format_date_time_medium(deadline, zone),
            );
            details.push(format!("Lease deadline: {label}"));
        }
        row_with_status(
            title,
            format!(
                "{} · {} · thread {}",
                workspace.execution.label(),
                workspace.branch,
                workspace.thread_id
            ),
            Some(details.join(" · ").into()),
            div().into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }
}

impl Render for SandboxesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let environments = self.scope.read(cx).data().environments.clone();
        let mut content = vec![
            note_row(
                "Each T3 environment manages its own workspace pools and thread sandboxes. Connecting to a remote environment shows the sandboxes it manages.",
                true,
                cx,
            )
            .into_any_element(),
        ];
        if environments.is_empty() {
            content.push(
                section(
                    "Environments",
                    group(
                        vec![
                            row(
                                "No environments connected",
                                "Connect an environment to see its sandboxes.",
                                None,
                                div().into_any_element(),
                                self.wide,
                                cx,
                            )
                            .into_any_element(),
                        ],
                        cx,
                    ),
                )
                .into_any_element(),
            );
        } else {
            for environment in &environments {
                content.extend(self.render_environment(environment, &self.zone, cx));
            }
        }
        v_flex().w_full().gap_8().children(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::MachineKind;
    use crate::settings_labs::ScopeData;

    fn scope(connected: bool, permission: PermissionState) -> ScopeData {
        ScopeData {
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

    fn panel<'a>(
        cx: &'a mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        gpui::Entity<SandboxesPanel>,
        async_channel::Receiver<Action>,
        &'a mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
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

    #[gpui::test]
    fn inventory_queries_start_with_known_read_scope(cx: &mut gpui::TestAppContext) {
        let data = scope(
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let (panel, calls, cx) = panel(cx, data);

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
        let (panel, calls, cx) = panel(cx, data);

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
        let (panel, calls, cx) = panel(cx, data);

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
        let (panel, calls, cx) = panel(cx, data);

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
}
