//! Environment MCP servers and the servers discovered in agent configuration.

mod mutations;
mod sign_in;

use super::components::{
    Menu, group, note_row, popup_shell, row, section_with_action, select_menu,
};
use super::devices_panel::widgets::{Variant, button, spinner, warning};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::providers::ManagedPolicy;
use crate::settings_labs::{self as labs, Scope};
use crate::settings_tools::mcp_server_form::McpServerFormMode;
use crate::settings_tools::{
    self as tools, AgentMcpServer, AgentMcpServerSource, AgentMcpServers, EnvironmentToolsConfig,
    GatewayOffImpact, McpGatewayServer, McpGatewayServers, McpNoteTone, McpServerNote, ToolsConfig,
};
use crate::status::CallEvent;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui::{
    Anchor, AnyElement, Entity, EventEmitter, Image, ImageFormat, ImageSource, SharedString,
    Subscription,
};
use gpui_component::Disableable as _;
use gpui_component::button::Button as ComponentButton;
use gpui_component::popover::Popover;
use mutations::{Editor, Mutation, Removal};
use serde_json::{Value, json};
use sign_in::{SignInSession, SignInTarget};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

pub(super) struct ToolsPanel {
    scope: Entity<ScopeBar>,
    actions: ActionSender,
    /// Every connected authorized environment's Tools settings and managed policy.
    configs: HashMap<String, EnvironmentToolsConfig>,
    /// `server.getConfig` requests in flight, by token and environment.
    config_requests: HashMap<u64, String>,
    wide: bool,
    active: bool,
    scope_key: Option<ScopeKey>,
    mcp_request: Option<u64>,
    mcp: Option<Result<McpInventory, String>>,
    agents_request: Option<u64>,
    agents: Option<Result<AgentInventory, String>>,
    /// `None` is All agents.
    agent_filter: Option<String>,
    agent_menu_open: bool,
    server_menu: Option<String>,
    editor: Option<Editor>,
    removal: Option<Removal>,
    mutation: Option<Mutation>,
    sign_in: Option<SignInSession>,
    sign_in_after_save: Option<SignInTarget>,
    _scope_subscription: Subscription,
}

#[derive(Clone, PartialEq, Eq)]
struct ScopeKey {
    environment: Option<String>,
    permission: PermissionState,
    connected: bool,
    project_scoped: bool,
}

#[derive(Clone)]
struct McpInventory {
    enabled: bool,
    servers: Vec<McpGatewayServer>,
    icons: HashMap<String, Arc<Image>>,
}

impl McpInventory {
    fn from_response(response: McpGatewayServers) -> Self {
        let icons = response
            .servers
            .iter()
            .filter_map(|server| {
                let icon = server.icon.as_deref().and_then(decode_data_url)?;
                Some((server.name.clone(), icon))
            })
            .collect();
        Self {
            enabled: response.enabled,
            servers: response.servers,
            icons,
        }
    }
}

#[derive(Clone)]
struct AgentInventory {
    servers: Vec<AgentMcpServer>,
    icons: Vec<Option<Arc<Image>>>,
}

impl AgentInventory {
    fn from_response(response: AgentMcpServers) -> Self {
        let icons = response
            .servers
            .iter()
            .map(|server| server.icon.as_deref().and_then(decode_data_url))
            .collect();
        Self {
            servers: response.servers,
            icons,
        }
    }
}

/// What the panel asks of the dialog.
pub(super) enum ToolsEvent {
    OpenLabs,
}

impl EventEmitter<ToolsEvent> for ToolsPanel {}
impl EventEmitter<Notice> for ToolsPanel {}

impl ToolsPanel {
    pub fn new(scope: Entity<ScopeBar>, actions: ActionSender, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&scope, |this, _, cx| this.scope_changed(cx));
        Self {
            scope,
            actions,
            configs: HashMap::new(),
            config_requests: HashMap::new(),
            wide: true,
            active: false,
            scope_key: None,
            mcp_request: None,
            mcp: None,
            agents_request: None,
            agents: None,
            agent_filter: None,
            agent_menu_open: false,
            server_menu: None,
            editor: None,
            removal: None,
            mutation: None,
            sign_in: None,
            sign_in_after_save: None,
            _scope_subscription: subscription,
        }
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    /// The attached environment's `mcpGatewayEnabled`, `mcpServers` and managed policy.
    pub fn set_config(
        &mut self,
        config: ToolsConfig,
        managed_policy: Option<ManagedPolicy>,
        cx: &mut Context<Self>,
    ) {
        self.set_environment_config("primary".to_owned(), config, managed_policy, cx);
    }

    pub(super) fn set_environment_config(
        &mut self,
        environment: String,
        config: ToolsConfig,
        managed_policy: Option<ManagedPolicy>,
        cx: &mut Context<Self>,
    ) {
        let next = EnvironmentToolsConfig {
            tools: config,
            managed_policy,
        };
        if self.configs.get(&environment) == Some(&next) {
            return;
        }
        let config_changed = self
            .configs
            .get(&environment)
            .is_none_or(|current| current.tools != next.tools);
        self.configs.insert(environment.clone(), next);
        let selected = self
            .target_environment(cx)
            .is_some_and(|target| target.id == environment);
        if self.active && selected && config_changed {
            self.mcp = None;
            self.mcp_request = None;
            self.refresh(cx);
        }
        cx.notify();
    }

    pub(super) fn set_streamed_config(
        &mut self,
        environment: String,
        config: EnvironmentToolsConfig,
        cx: &mut Context<Self>,
    ) {
        if !self.environment_is_eligible(&environment, cx) {
            return;
        }
        self.config_requests
            .retain(|_, requested| requested != &environment);
        self.set_environment_config(environment, config.tools, config.managed_policy, cx);
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.sync_environment_configs(cx);
        } else {
            self.discard_sign_in(cx);
            self.close_overlay(cx);
            self.server_menu = None;
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.discard_sign_in(cx);
        self.sync_environment_configs(cx);
        self.mcp_request = None;
        self.mcp = None;
        self.agents_request = None;
        self.agents = None;
        self.agent_filter = None;
        self.agent_menu_open = false;
        self.server_menu = None;
        self.scope_key = Some(self.current_scope_key(cx));
        if self.active {
            self.refresh(cx);
        }
        cx.notify();
    }

    fn current_scope_key(&self, cx: &App) -> ScopeKey {
        let scope = self.scope.read(cx);
        let resolved = labs::resolve(scope.search(), scope.data());
        let target = self.target_environment(cx);
        ScopeKey {
            environment: target.as_ref().map(|environment| environment.id.clone()),
            permission: target
                .as_ref()
                .map(|environment| environment.permission.clone())
                .unwrap_or_default(),
            connected: target.is_some_and(|environment| environment.connected),
            project_scoped: matches!(resolved, Scope::Project(_)),
        }
    }

    /// Any connected environment whose session may read its config and whose Labs MCP gateway
    /// is on. The attached environment counts before the scope bar has data.
    pub fn any_gateway_enabled(&self, cx: &App) -> bool {
        self.configs.iter().any(|(id, config)| {
            config.tools.mcp_gateway_enabled && self.environment_is_eligible(id, cx)
        })
    }

    fn environment_is_eligible(&self, id: &str, cx: &App) -> bool {
        let data = self.scope.read(cx).data();
        match data
            .environments
            .iter()
            .find(|environment| environment.id == id)
        {
            Some(environment) => {
                environment.connected && (id == "primary" || Self::authorized(environment))
            }
            None => id == "primary",
        }
    }

    fn authorized(environment: &labs::Environment) -> bool {
        environment.connected
            && environment
                .permission
                .grants(ScopeRequirement::OrchestrationRead)
    }

    /// Loads `server.getConfig` for every connected environment this session can read, so the
    /// Tools nav gate and the selected environment's rows use that server's own settings.
    fn sync_environment_configs(&mut self, cx: &mut Context<Self>) {
        let data = self.scope.read(cx).data().clone();
        let eligible: HashSet<String> = data
            .environments
            .iter()
            .filter(|environment| Self::authorized(environment))
            .map(|environment| environment.id.clone())
            .collect();
        let primary_connected = data
            .environments
            .iter()
            .find(|environment| environment.id == "primary")
            .is_none_or(|environment| environment.connected);
        let keep = |id: &str| {
            if id == "primary" {
                primary_connected
            } else {
                eligible.contains(id)
            }
        };
        self.configs.retain(|id, _| keep(id));
        self.config_requests.retain(|_, id| keep(id));
        for environment in &data.environments {
            if environment.id == "primary" || !Self::authorized(environment) {
                continue;
            }
            if self.configs.contains_key(&environment.id)
                || self
                    .config_requests
                    .values()
                    .any(|id| id == &environment.id)
            {
                continue;
            }
            let Some(sender) = crate::environments::sender(&environment.id) else {
                continue;
            };
            let token = tools::next_token();
            let action = Action::Call {
                token,
                call: Call::GetConfig,
                payload: json!({}),
            };
            if sender.try_send(action).is_ok() {
                self.config_requests.insert(token, environment.id.clone());
            }
        }
    }

    fn scope_changed(&mut self, cx: &mut Context<Self>) {
        self.sync_environment_configs(cx);
        let key = self.current_scope_key(cx);
        self.settle_disconnected_mutation(cx);
        if self.scope_key.as_ref() == Some(&key) {
            return;
        }
        self.scope_key = Some(key);
        self.discard_sign_in(cx);
        self.server_menu = None;
        self.mcp_request = None;
        self.mcp = None;
        self.agents_request = None;
        self.agents = None;
        self.agent_filter = None;
        self.agent_menu_open = false;
        if self.active {
            self.refresh(cx);
        }
        cx.notify();
    }

    fn target_environment(&self, cx: &App) -> Option<labs::Environment> {
        let scope = self.scope.read(cx);
        let data = scope.data();
        let resolved = labs::resolve(scope.search(), data);
        let candidates: Vec<String> = match &resolved {
            Scope::Unavailable(_) => return None,
            Scope::Environment(id) => vec![id.clone()],
            Scope::Project(ids) => ids.clone(),
            Scope::All => data
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
        };
        let find = |id: &str| {
            data.environments
                .iter()
                .find(|environment| environment.id == id)
                .cloned()
        };
        let primary = candidates.iter().find(|id| *id == "primary");
        primary
            .and_then(|id| find(id))
            .or_else(|| {
                candidates
                    .iter()
                    .filter_map(|id| find(id))
                    .find(|environment| environment.connected)
            })
            .or_else(|| candidates.first().and_then(|id| find(id)))
    }

    fn can_manage(&self, cx: &App) -> bool {
        self.target_environment(cx).is_some_and(|environment| {
            environment
                .permission
                .grants(ScopeRequirement::ProvidersManage)
        })
    }

    fn can_write(&self, cx: &App) -> bool {
        self.target_environment(cx).is_some_and(|environment| {
            environment
                .permission
                .grants(ScopeRequirement::SettingsWrite)
        })
    }

    fn project_scoped(&self, cx: &App) -> bool {
        let scope = self.scope.read(cx);
        matches!(
            labs::resolve(scope.search(), scope.data()),
            Scope::Project(_)
        )
    }

    /// `editDisabledReason`: only shown when this connection could manage servers otherwise.
    fn scope_notice(&self, cx: &App) -> Option<&'static str> {
        if !self.can_manage(cx) {
            return None;
        }
        if !self.can_write(cx) {
            return Some(
                "This connection lacks permission to change settings on the selected environment.",
            );
        }
        if self.project_scoped(cx) {
            return Some(
                "MCP servers apply to the whole environment. Select All projects to change them.",
            );
        }
        None
    }

    fn managed_reason(&self, server: &str, cx: &App) -> Option<String> {
        let policy = self.selected_config(cx)?.managed_policy.as_ref()?;
        policy
            .locks(&format!("mcpServers.{server}"))
            .then(|| policy.managed_message())
    }

    fn selected_config(&self, cx: &App) -> Option<&EnvironmentToolsConfig> {
        let target = self.target_environment(cx)?;
        self.configs.get(&target.id)
    }

    fn rpc_sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn send(&mut self, environment: &str, call: Call, payload: Value) -> Option<u64> {
        let token = tools::next_token();
        self.rpc_sender(environment)?
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .ok()?;
        Some(token)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.target_environment(cx) else {
            return;
        };
        if !target.connected {
            return;
        }
        if target
            .permission
            .grants(ScopeRequirement::OrchestrationRead)
            && self.mcp_request.is_none()
            && self.mcp.is_none()
        {
            self.mcp_request = self.send(&target.id, Call::McpGatewayServers, json!({}));
            if self.mcp_request.is_none() {
                self.mcp = Some(Err("The connection is unavailable.".to_owned()));
            }
        }
        if self.can_manage(cx) && self.agents_request.is_none() && self.agents.is_none() {
            self.agents_request = self.send(&target.id, Call::ToolsAgentMcpServers, json!({}));
            if self.agents_request.is_none() {
                self.agents = Some(Err("The connection is unavailable.".to_owned()));
            }
        }
        cx.notify();
    }

    fn retry_mcp(&mut self, cx: &mut Context<Self>) {
        if self.mcp_request.is_some() {
            return;
        }
        self.mcp = None;
        self.refresh(cx);
    }

    fn check_again(&mut self, cx: &mut Context<Self>) {
        if self.mcp_request.is_some() || !self.can_manage(cx) {
            return;
        }
        let Some(target) = self
            .target_environment(cx)
            .filter(|target| target.connected)
        else {
            return;
        };
        self.mcp_request = self.send(&target.id, Call::McpGatewayServers, json!({}));
        if self.mcp_request.is_none() {
            self.mcp = Some(Err("The connection is unavailable.".to_owned()));
        }
        cx.notify();
    }

    fn retry_agents(&mut self, cx: &mut Context<Self>) {
        if self.agents_request.is_some() {
            return;
        }
        self.agents = None;
        self.refresh(cx);
    }

    /// Call from MainView on call result.
    pub(super) fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if self.on_sign_in_call(token, &event, cx) {
            return;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if self.mutation_completed(token, &event, cx) {
            return;
        }
        if let Some(environment) = self.config_requests.remove(&token) {
            if self.environment_is_eligible(&environment, cx)
                && let CallEvent::Done(value) = event
            {
                let config = EnvironmentToolsConfig::from_config(&value);
                self.set_environment_config(environment, config.tools, config.managed_policy, cx);
            }
        } else if self.mcp_request == Some(token) {
            self.mcp_request = None;
            self.mcp = Some(match event {
                CallEvent::Done(value) => serde_json::from_value::<McpGatewayServers>(value)
                    .map(McpInventory::from_response)
                    .map_err(|error| format!("Invalid MCP server status: {error}")),
                CallEvent::Failed(message) => Err(message),
                CallEvent::Progress(_) => unreachable!(),
            });
        } else if self.agents_request == Some(token) {
            self.agents_request = None;
            self.agents = Some(match event {
                CallEvent::Done(value) => serde_json::from_value::<AgentMcpServers>(value)
                    .map(AgentInventory::from_response)
                    .map_err(|error| format!("Invalid agent MCP server list: {error}")),
                CallEvent::Failed(message) => Err(message),
                CallEvent::Progress(_) => unreachable!(),
            });
        }
        cx.notify();
    }

    fn agent_sources(&self) -> Vec<AgentMcpServerSource> {
        let Some(Ok(inventory)) = &self.agents else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        inventory
            .servers
            .iter()
            .flat_map(|server| server.sources.iter())
            .filter(|source| seen.insert(source.driver.clone()))
            .cloned()
            .collect()
    }

    fn shown_agent_filter(&self) -> Option<String> {
        let filter = self.agent_filter.clone()?;
        self.agent_sources()
            .iter()
            .any(|source| source.driver == filter)
            .then_some(filter)
    }

    fn visible_agent_indices(&self, cx: &App) -> Vec<usize> {
        let Some(Ok(inventory)) = &self.agents else {
            return Vec::new();
        };
        let shown = self.shown_agent_filter();
        let mut indices: Vec<usize> = inventory
            .servers
            .iter()
            .enumerate()
            .filter(|(_, server)| {
                shown.as_deref().is_none_or(|driver| {
                    server.sources.iter().any(|source| source.driver == driver)
                })
            })
            .map(|(index, _)| index)
            .collect();
        let configs = self
            .selected_config(cx)
            .map(|config| &config.tools.mcp_servers);
        let rank = |server: &AgentMcpServer| {
            if server.transport.is_none() {
                2
            } else {
                u8::from(
                    configs
                        .is_some_and(|configs| tools::is_agent_mcp_server_in_t3(server, configs)),
                )
            }
        };
        indices.sort_by(|left, right| {
            let left_server = &inventory.servers[*left];
            let right_server = &inventory.servers[*right];
            rank(left_server)
                .cmp(&rank(right_server))
                .then_with(|| left_server.name.cmp(&right_server.name))
        });
        indices
    }

    fn gateway_banner(&self) -> Option<GatewayOffImpact> {
        let Some(Ok(inventory)) = &self.mcp else {
            return None;
        };
        tools::gateway_off_impact(inventory.enabled, &inventory.servers)
    }

    fn icon(icon: Option<&Arc<Image>>, command: bool, dimmed: bool, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        if let Some(icon) = icon {
            return div()
                .size(px(16.))
                .flex_shrink_0()
                .when(dimmed, |this| this.opacity(0.55))
                .child(img(ImageSource::Image(icon.clone())).size(px(16.)))
                .into_any_element();
        }
        let color = if dimmed {
            theme.muted_foreground
        } else {
            theme.foreground
        };
        Icon::new(if command {
            Icons::SquareTerminal
        } else {
            Icons::Globe
        })
        .size(px(16.))
        .text_color(color)
        .into_any_element()
    }

    fn note_badge(id: String, note: McpServerNote, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let dot = match note.tone {
            McpNoteTone::Ready => theme.muted_foreground.opacity(0.45),
            McpNoteTone::Muted => theme.muted_foreground.opacity(0.30),
            McpNoteTone::Warning => warning(&theme),
            McpNoteTone::Error => theme.destructive,
        };
        h_flex()
            .id(id)
            .gap_1()
            .items_center()
            .min_w_0()
            .tooltip(tooltip(note.detail()))
            .child(div().size_2().rounded_full().flex_shrink_0().bg(dot))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(note.label()),
            )
            .into_any_element()
    }

    fn managed_icon(&self, server: &str, cx: &App) -> Option<AnyElement> {
        let reason = self.managed_reason(server, cx)?;
        Some(
            div()
                .id(format!("tools-managed-{server}"))
                .flex_shrink_0()
                .tooltip(tooltip(reason))
                .child(
                    Icon::new(Icons::Building2)
                        .size(px(14.))
                        .text_color(Tokens::of(cx).muted_foreground),
                )
                .into_any_element(),
        )
    }

    fn title_row(
        &self,
        name: &str,
        icon: AnyElement,
        managed: Option<AnyElement>,
        dimmed: bool,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        h_flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(icon)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if dimmed {
                        theme.muted_foreground
                    } else {
                        theme.foreground
                    })
                    .child(SharedString::from(name.to_owned())),
            )
            .children(managed)
            .into_any_element()
    }

    fn address(id: String, summary: &str, cx: &App) -> AnyElement {
        div()
            .id(id)
            .min_w_0()
            .truncate()
            .font_family("monospace")
            .text_xs()
            .line_height(px(20.))
            .text_color(Tokens::of(cx).muted_foreground)
            .tooltip(tooltip(summary.to_owned()))
            .child(SharedString::from(summary.to_owned()))
            .into_any_element()
    }

    fn server_row(
        &self,
        server: &McpGatewayServer,
        icon: Option<&Arc<Image>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let config = self
            .selected_config(cx)
            .and_then(|config| config.tools.mcp_servers.get(&server.name));
        let note = tools::mcp_server_note(server, config);
        let command = config.is_some_and(|config| config.transport.is_stdio());
        let dimmed = server.unavailable == Some(tools::McpUnavailable::TurnedOff);
        let title = self.title_row(
            &server.name,
            Self::icon(icon, command, dimmed, cx),
            self.managed_icon(&server.name, cx),
            dimmed,
            cx,
        );
        let address = Self::address(format!("tools-server-{}", server.name), &server.summary, cx);
        let controls = self.server_controls(server, config.is_some(), note, cx);
        let note =
            note.map(|note| Self::note_badge(format!("tools-note-{}", server.name), note, cx));
        if self.wide {
            h_flex()
                .w_full()
                .min_h(px(42.))
                .items_center()
                .gap_4()
                .px_4()
                .py(px(6.))
                .hover(|style| style.bg(Tokens::of(cx).muted.opacity(0.25)))
                .child(div().w(px(208.)).flex_shrink_0().child(title))
                .child(div().flex_1().min_w_0().child(address))
                .child(div().w(px(150.)).flex_shrink_0().children(note))
                .children(controls)
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .gap_1()
                .px_4()
                .py_2()
                .hover(|style| style.bg(Tokens::of(cx).muted.opacity(0.25)))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(div().min_w_0().child(title))
                        .children(note)
                        .children(controls),
                )
                .child(address)
                .into_any_element()
        }
    }

    fn add_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.can_manage(cx) {
            return None;
        }
        let reason = self
            .add_lock(cx)
            .or_else(|| self.scope_notice(cx).map(str::to_owned));
        let enabled = self.can_edit(cx) && reason.is_none() && self.mutation.is_none();
        let view = cx.entity();
        Some(
            button("tools-add-server", Variant::Outline, enabled, cx)
                .debug_selector(|| "tools-add-server".to_owned())
                .child(Icon::new(Icons::Plus).size(px(14.)))
                .child(tr("Add server"))
                .when_some(reason, |button, reason| button.tooltip(tooltip(reason)))
                .when(enabled, |button| {
                    button.on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.open_editor(McpServerFormMode::Add, window, cx)
                        });
                    })
                })
                .into_any_element(),
        )
    }

    fn server_controls(
        &self,
        server: &McpGatewayServer,
        configured: bool,
        note: Option<McpServerNote>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.can_manage(cx) {
            return None;
        }
        let view = cx.entity();
        let name = &server.name;
        let control = if server.sign_in == tools::McpSignIn::SignedIn {
            let name = name.clone();
            let view = view.clone();
            let enabled = self.mutation.is_none();
            Some(
                button(
                    format!("tools-sign-out-{name}"),
                    Variant::Outline,
                    enabled,
                    cx,
                )
                .child(if self.signing_out(&name) {
                    tr("Signing out…")
                } else {
                    tr("Sign out")
                })
                .when(enabled, |button| {
                    button.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.sign_out(name.clone(), cx));
                    })
                })
                .into_any_element(),
            )
        } else if tools::classify_group(server) == tools::McpServerGroup::NeedsSignIn {
            let name = name.clone();
            let view = view.clone();
            let enabled = self.can_start_sign_in(&name, cx);
            Some(
                button(
                    format!("tools-sign-in-{name}"),
                    Variant::Primary,
                    enabled,
                    cx,
                )
                .debug_selector(|| "tools-sign-in".to_owned())
                .child(tr("Sign in"))
                .when(enabled, |button| {
                    button.on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.start_sign_in(&name, window, cx));
                    })
                })
                .into_any_element(),
            )
        } else if note.is_some_and(|note| note.kind == tools::McpNoteKind::Unreachable) {
            let view = view.clone();
            let checking = self.mcp_request.is_some();
            Some(
                button(
                    format!("tools-check-again-{name}"),
                    Variant::Outline,
                    !checking,
                    cx,
                )
                .child(if checking {
                    tr("Checking…")
                } else {
                    tr("Check again")
                })
                .when(!checking, |button| {
                    button.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.check_again(cx));
                    })
                })
                .into_any_element(),
            )
        } else {
            None
        };
        let reason = self
            .managed_reason(name, cx)
            .or_else(|| self.scope_notice(cx).map(str::to_owned));
        let enabled = self.can_edit(cx) && reason.is_none() && self.mutation.is_none();
        let id = format!("tools-server-more-{name}");
        let more = ComponentButton::new(id.clone())
            .ghost()
            .with_size(gpui_component::Size::Small)
            .disabled(!enabled)
            .tooltip(reason.unwrap_or_else(|| format!("More for {name}")))
            .child(Icon::new(Icons::Ellipsis).size(px(16.)));
        let menu = configured.then(|| {
            let name = name.clone();
            let menu_view = view.clone();
            let menu_name = name.clone();
            Popover::new(id)
                .anchor(Anchor::TopRight)
                .offset(px(4.))
                .open(enabled && self.server_menu.as_deref() == Some(&name))
                .p_0()
                .appearance(false)
                .trigger(more)
                .on_open_change(move |opened, _, cx| {
                    view.update(cx, |this, cx| {
                        if *opened && enabled {
                            this.server_menu = Some(name.clone());
                        } else if this.server_menu.as_deref() == Some(&name) {
                            this.server_menu = None;
                        }
                        cx.notify();
                    });
                })
                .content(move |_, _, cx| {
                    let edit = menu_view.clone();
                    let remove = edit.clone();
                    let edit_name = menu_name.clone();
                    let remove_name = menu_name.clone();
                    popup_shell(144., cx)
                        .child(
                            button("tools-server-edit", Variant::Ghost, true, cx)
                                .debug_selector(|| "tools-server-edit".to_owned())
                                .justify_start()
                                .child(tr("Edit"))
                                .on_click(move |_, window, cx| {
                                    edit.update(cx, |this, cx| {
                                        this.server_menu = None;
                                        this.edit_server(edit_name.clone(), window, cx);
                                        cx.notify();
                                    })
                                }),
                        )
                        .child(
                            button("tools-server-remove", Variant::GhostDestructive, true, cx)
                                .debug_selector(|| "tools-server-remove".to_owned())
                                .justify_start()
                                .child(tr("Remove"))
                                .on_click(move |_, _, cx| {
                                    remove.update(cx, |this, cx| {
                                        this.server_menu = None;
                                        this.confirm_removal(remove_name.clone(), cx);
                                        cx.notify();
                                    })
                                }),
                        )
                        .into_any_element()
                })
                .into_any_element()
        });
        Some(
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .children(control)
                .children(menu)
                .into_any_element(),
        )
    }

    fn mcp_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let target = self.target_environment(cx);
        let notice = self.scope_notice(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let add = self.add_button(cx);

        if target.is_none() {
            let scope = self.scope.read(cx);
            let message = match labs::resolve(scope.search(), scope.data()) {
                Scope::Unavailable(message) => message,
                _ => "No environment is available.",
            };
            rows.push(note_row(message, true, cx).into_any_element());
            return section_with_action(tr("MCP servers"), add, group(rows, cx)).into_any_element();
        }

        if let Some(target) = &target
            && !target.connected
        {
            if let Some(notice) = notice {
                rows.push(note_row(notice, true, cx).into_any_element());
            }
            rows.push(
                note_row(
                    format!("Reconnect {} to see its MCP servers.", target.label),
                    true,
                    cx,
                )
                .into_any_element(),
            );
            return section_with_action(tr("MCP servers"), add, group(rows, cx)).into_any_element();
        }

        if let Some(target) = &target
            && !target
                .permission
                .grants(ScopeRequirement::OrchestrationRead)
        {
            let message = match &target.permission {
                PermissionState::Unknown => "Checking access…",
                PermissionState::Known(_) => {
                    "This connection lacks permission to view MCP servers."
                }
            };
            rows.push(note_row(message, true, cx).into_any_element());
            return section_with_action(tr("MCP servers"), add, group(rows, cx)).into_any_element();
        }

        if self.mcp_request.is_some() && self.mcp.is_none() {
            if let Some(notice) = notice {
                rows.push(note_row(notice, true, cx).into_any_element());
            }
            rows.push(
                h_flex()
                    .px_4()
                    .py_3()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(theme.foreground)
                    .child(spinner(16., theme.muted_foreground))
                    .child(tr("Checking your MCP servers…"))
                    .into_any_element(),
            );
        } else if let Some(Err(error)) = &self.mcp {
            if let Some(notice) = notice {
                rows.push(note_row(notice, true, cx).into_any_element());
            }
            let view = cx.entity();
            rows.push(
                row(
                    tr("Couldn't check your MCP servers"),
                    SharedString::from(error.clone()),
                    None,
                    button("tools-mcp-retry", Variant::Outline, true, cx)
                        .child(tr("Try again"))
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| this.retry_mcp(cx));
                        })
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        } else if let Some(Ok(inventory)) = &self.mcp {
            if inventory.servers.is_empty() {
                if let Some(notice) = notice {
                    rows.push(note_row(notice, true, cx).into_any_element());
                }
                let description = if self.can_manage(cx) {
                    "Add one here, or from the servers your agents use below."
                } else {
                    "No MCP servers configured on this environment."
                };
                rows.push(
                    row(
                        tr("No MCP servers"),
                        description,
                        None,
                        div().into_any_element(),
                        self.wide,
                        cx,
                    )
                    .into_any_element(),
                );
            } else {
                if let Some(impact) = self.gateway_banner() {
                    let message = match impact {
                        GatewayOffImpact::SignIn => {
                            "The MCP gateway is off, so you can't sign in here."
                        }
                        GatewayOffImpact::Use => {
                            "The MCP gateway is off, so agents don't use these sign-ins."
                        }
                        GatewayOffImpact::SignInAndUse => {
                            "The MCP gateway is off. Turn it on in Labs to use sign-ins here."
                        }
                    };
                    let view = cx.entity();
                    rows.push(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_x_4()
                            .gap_y_2()
                            .px_4()
                            .py(px(10.))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(message),
                            )
                            .child(
                                button("tools-open-labs", Variant::Outline, true, cx)
                                    .child(tr("Open Labs"))
                                    .on_click(move |_, _, cx| {
                                        view.update(cx, |_, cx| cx.emit(ToolsEvent::OpenLabs));
                                    }),
                            )
                            .into_any_element(),
                    );
                }

                if let Some(notice) = notice {
                    rows.push(note_row(notice, true, cx).into_any_element());
                }

                if self.wide {
                    rows.push(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_4()
                            .px_4()
                            .py_2()
                            .text_xs()
                            .text_color(theme.muted_foreground.opacity(0.75))
                            .child(div().w(px(208.)).flex_shrink_0().child(tr("Server")))
                            .child(div().flex_1().min_w_0().child(tr("Address or command")))
                            .child(div().w(px(150.)).flex_shrink_0())
                            .into_any_element(),
                    );
                }

                let (groups, show_headers) = tools::group_mcp_servers(&inventory.servers);
                for (group_index, grouped) in groups.iter().enumerate() {
                    if show_headers {
                        rows.push(
                            div()
                                .w_full()
                                .px_4()
                                .pt(px(10.))
                                .pb_1()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.muted_foreground)
                                .when(group_index > 0, |this| {
                                    this.border_t_1().border_color(theme.border.opacity(0.5))
                                })
                                .child(grouped.group.label())
                                .into_any_element(),
                        );
                    }
                    for server in &grouped.servers {
                        rows.push(self.server_row(server, inventory.icons.get(&server.name), cx));
                    }
                }
            }
        } else {
            if let Some(notice) = notice {
                rows.push(note_row(notice, true, cx).into_any_element());
            }
            rows.push(
                h_flex()
                    .px_4()
                    .py_3()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(theme.foreground)
                    .child(spinner(16., theme.muted_foreground))
                    .child(tr("Checking your MCP servers…"))
                    .into_any_element(),
            );
        }

        section_with_action(tr("MCP servers"), add, group(rows, cx)).into_any_element()
    }

    fn agent_filter(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let agents = self.agent_sources();
        if agents.len() < 2 {
            return None;
        }
        let shown = self.shown_agent_filter();
        let label = shown
            .as_deref()
            .and_then(|driver| {
                agents
                    .iter()
                    .find(|source| source.driver == driver)
                    .map(|source| source.agent.clone())
            })
            .unwrap_or_else(|| tr("All agents"));
        let view = cx.entity();
        let trigger = ComponentButton::new("tools-agent-filter")
            .outline()
            .with_size(gpui_component::Size::Small)
            .child(label)
            .child(Icon::new(Icons::ChevronDown).size(px(14.)));
        let selected = shown
            .as_deref()
            .and_then(|driver| agents.iter().position(|source| source.driver == driver))
            .map_or(0, |index| index + 1);
        let choices: Vec<Option<String>> = std::iter::once(None)
            .chain(agents.iter().map(|source| Some(source.driver.clone())))
            .collect();
        let mut labels: Vec<SharedString> = vec![tr("All agents").into()];
        labels.extend(agents.iter().map(|source| source.agent.clone().into()));
        let pick_view = view.clone();
        let content =
            move |_: &mut gpui_component::popover::PopoverState,
                  _: &mut gpui::Window,
                  cx: &mut gpui::Context<gpui_component::popover::PopoverState>| {
                let view = pick_view.clone();
                let choices = choices.clone();
                select_menu(
                    &Menu {
                        id: "tools-agent-filter-menu",
                        labels: labels.clone(),
                        icons: Vec::new(),
                        headings: Vec::new(),
                        descriptions: Vec::new(),
                        selected,
                        highlighted: 0,
                        width: 200.,
                        on_pick: Rc::new(move |index, _, cx| {
                            let filter = choices.get(index).cloned().flatten();
                            view.update(cx, |this, cx| {
                                this.agent_filter = filter;
                                this.agent_menu_open = false;
                                cx.notify();
                            });
                        }),
                        on_hover: Rc::new(|_, _| {}),
                    },
                    cx,
                )
                .into_any_element()
            };
        Some(
            Popover::new("tools-agent-filter")
                .anchor(Anchor::TopRight)
                .offset(px(4.))
                .open(self.agent_menu_open)
                .p_0()
                .appearance(false)
                .on_open_change(move |opened, _, cx| {
                    view.update(cx, |this, cx| {
                        this.agent_menu_open = *opened;
                        cx.notify();
                    });
                })
                .trigger(trigger)
                .content(content)
                .into_any_element(),
        )
    }

    fn agent_icons(sources: &[AgentMcpServerSource], dimmed: bool, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let mut seen = HashSet::new();
        let icons: Vec<AnyElement> = sources
            .iter()
            .filter(|source| seen.insert(source.driver.clone()))
            .map(
                |source| match crate::assets::provider_icon(&source.driver, theme.dark) {
                    Some(path) => img(path)
                        .size(px(14.))
                        .flex_shrink_0()
                        .when(dimmed, |icon| icon.opacity(0.6))
                        .into_any_element(),
                    None => div()
                        .size(px(14.))
                        .rounded_sm()
                        .bg(theme.muted)
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(theme.muted_foreground)
                        .child(source.agent.chars().next().unwrap_or('?').to_string())
                        .into_any_element(),
                },
            )
            .collect();
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .children(icons)
            .into_any_element()
    }

    fn agent_row(
        &self,
        index: usize,
        server: &AgentMcpServer,
        icon: Option<&Arc<Image>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let added = self.selected_config(cx).is_some_and(|config| {
            tools::is_agent_mcp_server_in_t3(server, &config.tools.mcp_servers)
        });
        let unsupported = server.transport.is_none();
        let quiet = added || unsupported;
        let title = self.title_row(
            &server.name,
            Self::icon(
                icon,
                server.transport.as_ref().is_some_and(|t| t.is_stdio()),
                quiet,
                cx,
            ),
            None,
            quiet,
            cx,
        );
        let summary = match &server.transport {
            Some(transport) => Self::address(
                format!("tools-agent-address-{index}"),
                &tools::transport_summary(transport),
                cx,
            ),
            None => div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(if server.unsupported.as_deref() == Some("sse") {
                    tr("SSE transport")
                } else {
                    tr("Unsupported transport")
                })
                .into_any_element(),
        };
        let sources = h_flex()
            .id(format!("tools-agent-sources-{index}"))
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .tooltip(tooltip(tools::format_agent_sources_detail(&server.sources)))
            .child(Self::agent_icons(&server.sources, quiet, cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(tools::format_agent_sources_compact(
                        &server.sources,
                    ))),
            )
            .into_any_element();
        let status = if added {
            Some(
                h_flex()
                    .id(format!("tools-agent-added-{index}"))
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .tooltip(tooltip(tr("Already in T3 Code.")))
                    .child(
                        Icon::new(Icons::Check)
                            .size(px(14.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(tr("Added"))
                    .into_any_element(),
            )
        } else if unsupported {
            Some(
                h_flex()
                    .id(format!("tools-agent-unsupported-{index}"))
                    .items_center()
                    .gap(px(6.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .tooltip(tooltip(tr("Uses SSE, which T3 Code doesn't support.")))
                    .child(div().size_2().rounded_full().bg(warning(&theme)))
                    .child(tr("Unsupported"))
                    .into_any_element(),
            )
        } else {
            let reason = self
                .add_lock(cx)
                .or_else(|| self.scope_notice(cx).map(str::to_owned));
            let enabled = self.can_edit(cx) && reason.is_none();
            let server = server.clone();
            let view = cx.entity();
            Some(
                button(
                    format!("tools-agent-import-{index}"),
                    Variant::Outline,
                    enabled,
                    cx,
                )
                .debug_selector(move || format!("tools-agent-import-{index}"))
                .tooltip(tooltip(
                    reason.unwrap_or_else(|| format!("Add {} to T3 Code", server.name)),
                ))
                .child(tr("Add to T3 Code"))
                .when(enabled, |button| {
                    button.on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.import_server(&server, window, cx));
                    })
                })
                .into_any_element(),
            )
        };
        if self.wide {
            h_flex()
                .w_full()
                .min_h(px(42.))
                .items_center()
                .gap_4()
                .px_4()
                .py(px(6.))
                .hover(|style| style.bg(theme.muted.opacity(0.25)))
                .child(div().w(px(208.)).flex_shrink_0().child(title))
                .child(div().flex_1().min_w_0().child(summary))
                .child(div().w(px(176.)).flex_shrink_0().child(sources))
                .child(div().min_w(px(100.)).flex_shrink_0().children(status))
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .gap_1()
                .px_4()
                .py_2()
                .hover(|style| style.bg(theme.muted.opacity(0.25)))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(div().min_w_0().child(title))
                        .children(status),
                )
                .child(summary)
                .child(sources)
                .into_any_element()
        }
    }

    fn agents_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let mut rows: Vec<AnyElement> = vec![
            note_row(
                tr("Servers from your agents' own configs. Adding one copies it to T3 Code without changing their files."),
                true,
                cx,
            )
            .into_any_element(),
        ];
        if self.agents_request.is_some() && self.agents.is_none() {
            rows.push(
                h_flex()
                    .px_4()
                    .py_3()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(theme.foreground)
                    .child(spinner(16., theme.muted_foreground))
                    .child(tr("Reading your agents' configs…"))
                    .into_any_element(),
            );
        } else if let Some(Err(error)) = &self.agents {
            let view = cx.entity();
            rows.push(
                row(
                    tr("Couldn't read your agents' configs"),
                    SharedString::from(error.clone()),
                    None,
                    button("tools-agents-retry", Variant::Outline, true, cx)
                        .child(tr("Try again"))
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| this.retry_agents(cx));
                        })
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        } else if let Some(Ok(inventory)) = &self.agents {
            let indices = self.visible_agent_indices(cx);
            if indices.is_empty() {
                rows.push(
                    row(
                        tr("No MCP servers found"),
                        tr("None of Claude, Codex, Grok Build, Kiro, Antigravity or fx names one in its config."),
                        None,
                        div().into_any_element(),
                        self.wide,
                        cx,
                    )
                    .into_any_element(),
                );
            } else {
                if self.wide {
                    rows.push(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_4()
                            .px_4()
                            .py_2()
                            .text_xs()
                            .text_color(theme.muted_foreground.opacity(0.75))
                            .child(div().w(px(208.)).flex_shrink_0().child(tr("Server")))
                            .child(div().flex_1().min_w_0().child(tr("Address or command")))
                            .child(div().w(px(176.)).flex_shrink_0().child(tr("From")))
                            .child(div().w(px(100.)).flex_shrink_0())
                            .into_any_element(),
                    );
                }
                for index in indices {
                    rows.push(self.agent_row(
                        index,
                        &inventory.servers[index],
                        inventory.icons[index].as_ref(),
                        cx,
                    ));
                }
            }
        } else {
            rows.push(
                h_flex()
                    .px_4()
                    .py_3()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(theme.foreground)
                    .child(spinner(16., theme.muted_foreground))
                    .child(tr("Reading your agents' configs…"))
                    .into_any_element(),
            );
        }

        let filter = self.agent_filter(cx);
        section_with_action(tr("Found in your agents"), filter, group(rows, cx)).into_any_element()
    }
}

impl Render for ToolsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut sections = vec![self.mcp_section(cx)];
        if self.can_manage(cx) {
            sections.push(self.agents_section(cx));
        }
        v_flex().w_full().gap_8().children(sections)
    }
}

fn decode_data_url(icon: &str) -> Option<Arc<Image>> {
    let (header, data) = icon.split_once(',')?;
    if !header.starts_with("data:image/") || !header.ends_with(";base64") {
        return None;
    }
    let bytes = STANDARD.decode(data).ok()?;
    let format = if header.contains("svg") {
        ImageFormat::SVG
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        ImageFormat::PNG
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        ImageFormat::JPEG
    } else if bytes.starts_with(b"GIF8") {
        ImageFormat::GIF
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        ImageFormat::WEBP
    } else if bytes.starts_with(&[0, 0, 1, 0]) {
        ImageFormat::ICO
    } else {
        return None;
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData};
    use crate::settings_tools::McpServerGroup;

    fn scope(permission: PermissionState, project: bool) -> ScopeData {
        ScopeData {
            ready: true,
            environments: vec![Environment {
                id: "primary".to_owned(),
                label: "Primary".to_owned(),
                address: String::new(),
                display_url: String::new(),
                machine: MachineKind::Desktop,
                connected: true,
                writable: true,
                permission,
            }],
            projects: if project {
                vec![crate::settings_labs::Project {
                    key: "project".to_owned(),
                    name: "Project".to_owned(),
                    root: "/work/project".to_owned(),
                    icon: crate::projects::ProjectIcon::for_title("Project"),
                    archived: false,
                    environments: vec!["primary".to_owned()],
                }]
            } else {
                Vec::new()
            },
        }
    }

    fn panel(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<ToolsPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        let (panel, _actions, calls, cx) = panel_with_actions(cx, data);
        (panel, calls, cx)
    }

    fn panel_with_actions(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<ToolsPanel>,
        ActionSender,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar
            });
            ToolsPanel::new(scope, actions.clone(), cx)
        });
        (panel, actions, calls, cx)
    }

    fn environment(
        id: &str,
        connected: bool,
        permission: PermissionState,
    ) -> crate::settings_labs::Environment {
        crate::settings_labs::Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Laptop,
            connected,
            writable: false,
            permission,
        }
    }

    fn scope_with(environments: Vec<crate::settings_labs::Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn activate(panel: &Entity<ToolsPanel>, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_active(true, cx);
                panel.reload(cx);
            });
        });
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call) {
        match calls.try_recv() {
            Ok(Action::Call { token, call, .. }) => (token, call),
            other => panic!("expected a call, got {other:?}"),
        }
    }

    fn drain_calls(calls: &async_channel::Receiver<Action>) -> Vec<(u64, Call)> {
        let mut drained = Vec::new();
        while let Ok(Action::Call { token, call, .. }) = calls.try_recv() {
            drained.push((token, call));
        }
        drained
    }

    fn token_of(calls: &[(u64, Call)], wanted: Call) -> u64 {
        calls
            .iter()
            .find(|(_, call)| *call == wanted)
            .map(|(token, _)| *token)
            .unwrap_or_else(|| panic!("expected {wanted:?} in {calls:?}"))
    }

    fn read_and(scope: ScopeRequirement) -> PermissionState {
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
            ScopeRequirement::OrchestrationRead.as_str().to_owned(),
            scope.as_str().to_owned(),
        ]))
    }

    fn edit_permissions() -> PermissionState {
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
            [
                ScopeRequirement::OrchestrationRead,
                ScopeRequirement::ProvidersManage,
                ScopeRequirement::SettingsWrite,
            ]
            .map(|permission| permission.as_str().to_owned())
            .to_vec(),
        ))
    }

    struct Host(Entity<ToolsPanel>);

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.0.update(cx, |panel, cx| panel.overlay(window, cx));
            div()
                .relative()
                .size_full()
                .child(self.0.clone())
                .children(overlay)
        }
    }

    fn panel_with_overlay(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<ToolsPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar
            });
            Host(cx.new(|cx| ToolsPanel::new(scope, actions, cx)))
        });
        let panel = cx.update(|_, cx| host.read(cx).0.clone());
        (panel, calls, cx)
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        let point = cx
            .debug_bounds(selector)
            .expect("control is painted")
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn tool_editor_saves_from_the_native_overlay_and_retries_a_failed_write(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel_with_overlay(cx, scope(edit_permissions(), false));
        activate(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_config(ToolsConfig::default(), None, cx)
            });
        });
        drain_calls(&calls);
        click(cx, "tools-add-server");
        click(cx, "mcp-server-name");
        cx.simulate_keystrokes("d e m o");
        click(cx, "mcp-server-command");
        cx.simulate_keystrokes("n p x");
        click(cx, "mcp-server-save");
        let Ok(Action::Call {
            token,
            call,
            payload,
        }) = calls.try_recv()
        else {
            panic!("expected settings write");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["mcpServers"]["demo"]["transport"]["command"],
            "npx"
        );
        click(cx, "mcp-server-save");
        assert!(
            calls.try_recv().is_err(),
            "the editor permits one write at a time"
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Failed("example failure".into()), cx);
                assert!(panel.editor.is_some());
            })
        });
        drain_calls(&calls);
        click(cx, "mcp-server-save");
        let Ok(Action::Call {
            token,
            call,
            payload: retry,
        }) = calls.try_recv()
        else {
            panic!("expected retry");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(retry, payload);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(payload["patch"].clone()), cx);
                assert!(panel.editor.is_none());
                assert!(
                    panel
                        .selected_config(cx)
                        .unwrap()
                        .tools
                        .mcp_servers
                        .contains_key("demo")
                );
            })
        });
    }

    #[gpui::test]
    fn saving_an_http_import_opens_sign_in_on_the_owning_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-tools-oauth";
        let (panel, primary_calls, ref mut cx) = panel_with_overlay(
            cx,
            scope_with(vec![
                environment("primary", true, edit_permissions()),
                environment(linked, true, edit_permissions()),
            ]),
        );
        let (actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(actions));
        activate(&panel, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_search_for_test(
                        crate::settings_labs::ScopeSearch {
                            project: None,
                            machine: Some(linked.to_owned()),
                        },
                        cx,
                    );
                });
                panel.set_environment_config(linked.to_owned(), ToolsConfig::default(), None, cx);
                panel.open_editor(
                    McpServerFormMode::Import {
                        name: "demo".to_owned(),
                        transport: tools::McpTransport::Http {
                            url: "https://server.example/mcp".to_owned(),
                            headers: Vec::new(),
                            oauth: None,
                        },
                        dropped: Vec::new(),
                    },
                    window,
                    cx,
                );
            });
        });
        drain_calls(&primary_calls);
        drain_calls(&linked_calls);
        click(cx, "mcp-server-save");
        let (saved, call) = next_call(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        assert!(primary_calls.try_recv().is_err());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    saved,
                    CallEvent::Done(json!({"mcpServers": {"demo": {
                        "transport": {"type": "http", "url": "https://server.example/mcp"}
                    }}})),
                    cx,
                );
            })
        });
        let (inventory, call) = next_call(&linked_calls);
        assert_eq!(call, Call::McpGatewayServers);
        assert!(
            linked_calls.try_recv().is_err(),
            "sign-in waits for fresh inventory"
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(inventory, CallEvent::Done(json!({
                "enabled": true,
                "servers": [{
                    "name": "demo", "signIn": "signed-out", "summary": "https://server.example/mcp"
                }],
            })), cx);
            })
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let (automatic, call) = next_call(&linked_calls);
        assert_eq!(call, Call::McpGatewaySignInStart);
        click(cx, "mcp-sign-in-cancel");
        assert_eq!(
            linked_calls.try_recv().unwrap(),
            Action::EndCall { token: automatic }
        );
        click(cx, "tools-sign-in");
        let (manual, call) = next_call(&linked_calls);
        assert_eq!(call, Call::McpGatewaySignInStart);
        assert_ne!(automatic, manual);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_search_for_test(crate::settings_labs::ScopeSearch::default(), cx);
                });
            })
        });
        assert_eq!(
            linked_calls.try_recv().unwrap(),
            Action::EndCall { token: manual }
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    manual,
                    CallEvent::Done(json!({
                        "authorizationUrl": "https://identity.example/authorize"
                    })),
                    cx,
                );
                assert!(
                    panel.sign_in.is_none(),
                    "late responses cannot reopen a dismissed dialog"
                );
            })
        });
        assert!(
            !drain_calls(&primary_calls)
                .iter()
                .any(|&(_, call)| call == Call::McpGatewaySignInStart)
        );
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn removing_an_http_server_requires_sign_out_before_the_settings_write(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx, scope(edit_permissions(), false));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_config(
                    ToolsConfig::from_settings(&json!({"mcpServers": {"demo": {
                        "transport": {"type": "http", "url": "https://example.test/mcp"}
                    }}})),
                    None,
                    cx,
                );
                panel.confirm_removal("demo".to_owned(), cx);
                panel.remove_server(cx);
            })
        });
        let (first, call) = next_call(&calls);
        assert_eq!(call, Call::McpGatewaySignOut);
        assert!(calls.try_recv().is_err());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(first, CallEvent::Failed("sign-out denied".to_owned()), cx);
                assert!(
                    panel
                        .selected_config(cx)
                        .unwrap()
                        .tools
                        .mcp_servers
                        .contains_key("demo")
                );
            })
        });
        assert!(calls.try_recv().is_err());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.confirm_removal("demo".to_owned(), cx);
                panel.remove_server(cx);
            })
        });
        let (retry, call) = next_call(&calls);
        assert_eq!(call, Call::McpGatewaySignOut);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(retry, CallEvent::Done(Value::Null), cx);
            })
        });
        let Ok(Action::Call {
            token,
            call,
            payload,
        }) = calls.try_recv()
        else {
            panic!("expected removal");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(payload, json!({"patch": {"mcpServers": {"demo": null}}}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({"mcpServers": {}})), cx);
                assert!(
                    panel
                        .selected_config(cx)
                        .unwrap()
                        .tools
                        .mcp_servers
                        .is_empty()
                );
            })
        });
    }

    #[gpui::test]
    fn inventory_loads_when_the_tab_opens(cx: &mut gpui::TestAppContext) {
        let data = scope(
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
            false,
        );
        let (panel, calls, ref mut cx) = panel(cx, data);
        activate(&panel, cx);

        let (_, call) = next_call(&calls);
        assert_eq!(call, Call::McpGatewayServers);
        assert!(
            cx.update(|_, cx| panel.read(cx).mcp_request.is_some()),
            "the request stays pending until its response"
        );
        assert!(
            calls.try_recv().is_err(),
            "read-only users get no agent discovery call"
        );
    }

    #[gpui::test]
    fn a_gateway_response_drives_groups_notes_and_gateway_off_state(cx: &mut gpui::TestAppContext) {
        let data = scope(read_and(ScopeRequirement::ProvidersManage), false);
        let (panel, calls, ref mut cx) = panel(cx, data);
        activate(&panel, cx);
        let (mcp_token, _) = next_call(&calls);
        let (agent_token, agent_call) = next_call(&calls);
        assert_eq!(agent_call, Call::ToolsAgentMcpServers);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    mcp_token,
                    CallEvent::Done(json!({
                        "enabled": false,
                        "servers": [
                            {"name": "linear", "summary": "https://mcp.linear.app/mcp", "signIn": "signed-in", "unavailable": "labs-off"},
                            {"name": "notion", "summary": "https://mcp.notion.com/mcp", "signIn": "signed-out", "unavailable": "labs-off"},
                            {"name": "local", "summary": "npx server", "signIn": "no-sign-in", "unavailable": "runs-locally"}
                        ]
                    })),
                    cx,
                );
                panel.on_call(
                    agent_token,
                    CallEvent::Done(json!({"servers": []})),
                    cx,
                );
            });
        });

        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert_eq!(panel.gateway_banner(), Some(GatewayOffImpact::SignInAndUse));
            let inventory = panel.mcp.as_ref().unwrap().as_ref().unwrap();
            let (groups, show_headers) = tools::group_mcp_servers(&inventory.servers);
            assert!(show_headers);
            assert_eq!(
                groups.iter().map(|group| group.group).collect::<Vec<_>>(),
                vec![
                    McpServerGroup::SignedIn,
                    McpServerGroup::NeedsSignIn,
                    McpServerGroup::Other
                ]
            );
            assert_eq!(
                tools::mcp_server_note(&inventory.servers[2], None).map(|note| note.label()),
                Some("Local")
            );
        });
    }

    #[gpui::test]
    fn failures_keep_the_error_and_try_again_sends_a_fresh_request(cx: &mut gpui::TestAppContext) {
        let data = scope(
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
            false,
        );
        let (panel, calls, ref mut cx) = panel(cx, data);
        activate(&panel, cx);
        let (token, _) = next_call(&calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Failed("Not authorized".to_owned()), cx);
            });
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).mcp.as_ref().unwrap().as_ref().err().cloned()),
            Some("Not authorized".to_owned())
        );

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.retry_mcp(cx)));
        assert!(matches!(next_call(&calls).1, Call::McpGatewayServers));
    }

    #[gpui::test]
    fn agent_discovery_requires_manage_and_filter_narrows_to_one_agent(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = scope(read_and(ScopeRequirement::ProvidersManage), false);
        let (panel, calls, ref mut cx) = panel(cx, data);
        activate(&panel, cx);
        let (mcp_token, _) = next_call(&calls);
        let (agent_token, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    mcp_token,
                    CallEvent::Done(json!({"enabled": true, "servers": []})),
                    cx,
                );
                panel.on_call(
                    agent_token,
                    CallEvent::Done(json!({
                        "servers": [
                            {
                                "name": "linear",
                                "transport": {"type": "http", "url": "https://mcp.linear.app/mcp"},
                                "valuesToEnter": [],
                                "dropped": [],
                                "sources": [{"agent": "Claude", "driver": "claudeAgent", "file": "~/.claude.json"}]
                            },
                            {
                                "name": "filesystem",
                                "transport": {"type": "stdio", "command": "npx", "args": ["-y", "fs"]},
                                "valuesToEnter": [],
                                "dropped": [],
                                "sources": [{"agent": "Codex", "driver": "codex", "file": "~/.codex/config.toml"}]
                            }
                        ]
                    })),
                    cx,
                );
            });
        });

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert_eq!(panel.visible_agent_indices(cx).len(), 2);
                panel.agent_filter = Some("codex".to_owned());
                let visible = panel.visible_agent_indices(cx);
                assert_eq!(visible.len(), 1);
                let inventory = panel.agents.as_ref().unwrap().as_ref().unwrap();
                assert_eq!(inventory.servers[visible[0]].name, "filesystem");
            });
        });
    }

    #[gpui::test]
    fn project_scope_and_managed_policy_explain_the_locks(cx: &mut gpui::TestAppContext) {
        let data = scope(
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                "providers:manage".to_owned(),
                "settings:write".to_owned(),
            ])),
            true,
        );
        let (panel, _calls, ref mut cx) = panel(cx, data);
        let policy: ManagedPolicy = serde_json::from_value(json!({
            "organization": "Example Org",
            "lockedSettings": ["mcpServers.linear"]
        }))
        .expect("policy");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_config(ToolsConfig::default(), Some(policy), cx);
                panel.scope.update(cx, |scope, cx| {
                    scope.set_search_for_test(
                        crate::settings_labs::ScopeSearch {
                            project: Some("project".to_owned()),
                            machine: None,
                        },
                        cx,
                    );
                });
            });
        });

        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert_eq!(
                panel.scope_notice(cx),
                Some("MCP servers apply to the whole environment. Select All projects to change them.")
            );
            assert_eq!(
                panel.managed_reason("linear", cx).as_deref(),
                Some("Managed by Example Org.")
            );
            assert_eq!(panel.managed_reason("other", cx), None);
        });
    }

    #[gpui::test]
    fn read_only_users_do_not_get_the_managed_notice(cx: &mut gpui::TestAppContext) {
        let data = scope(PermissionState::denied(), true);
        let (panel, calls, ref mut cx) = panel(cx, data);
        activate(&panel, cx);
        assert!(calls.try_recv().is_err());
        let policy: ManagedPolicy = serde_json::from_value(json!({
            "organization": "Example Org",
            "lockedSettings": ["mcpServers.linear"]
        }))
        .expect("policy");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_config(ToolsConfig::default(), Some(policy), cx);
            });
            let panel = panel.read(cx);
            assert_eq!(panel.scope_notice(cx), None);
            assert!(!panel.can_manage(cx));
        });
    }

    #[gpui::test]
    fn changing_the_gateway_config_refetches_inventory(cx: &mut gpui::TestAppContext) {
        let data = scope(
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
            false,
        );
        let (panel, calls, ref mut cx) = panel(cx, data);
        activate(&panel, cx);
        let (first, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    first,
                    CallEvent::Done(json!({"enabled": false, "servers": []})),
                    cx,
                );
                panel.set_config(
                    ToolsConfig::from_settings(&json!({"mcpGatewayEnabled": true})),
                    None,
                    cx,
                );
            });
        });
        let (second, call) = next_call(&calls);
        assert_ne!(first, second);
        assert_eq!(call, Call::McpGatewayServers);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    first,
                    CallEvent::Done(json!({"enabled": false, "servers": []})),
                    cx,
                );
                assert!(panel.mcp.is_none());
                panel.on_call(
                    second,
                    CallEvent::Done(json!({"enabled": true, "servers": []})),
                    cx,
                );
                assert!(panel.mcp.as_ref().unwrap().as_ref().unwrap().enabled);
            });
        });
    }

    #[gpui::test]
    fn a_linked_environment_can_enable_tools_on_its_own(cx: &mut gpui::TestAppContext) {
        let linked = "linked-gateway-enable";
        let data = scope_with(vec![
            environment(
                "primary",
                true,
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
            environment(
                linked,
                true,
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
        ]);
        let (panel, actions, calls, ref mut cx) = panel_with_actions(cx, data);
        crate::environments::set_sender_for_test(linked, Some(actions));
        activate(&panel, cx);
        let config_token = token_of(&drain_calls(&calls), Call::GetConfig);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_config(ToolsConfig::default(), None, cx);
                assert!(!panel.any_gateway_enabled(cx));
                panel.on_call(
                    config_token,
                    CallEvent::Done(json!({
                        "settings": {"mcpGatewayEnabled": true, "mcpServers": {}}
                    })),
                    cx,
                );
                assert!(panel.any_gateway_enabled(cx));
            });
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn the_selected_linked_server_supplies_notes_locks_and_added_state(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-selected-settings";
        let data = scope_with(vec![
            environment("primary", true, read_and(ScopeRequirement::ProvidersManage)),
            environment(linked, true, read_and(ScopeRequirement::ProvidersManage)),
        ]);
        let (panel, actions, calls, ref mut cx) = panel_with_actions(cx, data);
        crate::environments::set_sender_for_test(linked, Some(actions));
        activate(&panel, cx);
        let config_token = token_of(&drain_calls(&calls), Call::GetConfig);

        let primary_policy: ManagedPolicy = serde_json::from_value(json!({
            "organization": "Primary Org",
            "lockedSettings": ["mcpServers.alpha"]
        }))
        .expect("primary policy");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_config(
                    ToolsConfig::from_settings(&json!({
                        "mcpGatewayEnabled": true,
                        "mcpServers": {
                            "alpha": {"transport": {"type": "http", "url": "https://primary.example/mcp"}}
                        }
                    })),
                    Some(primary_policy),
                    cx,
                );
                panel.on_call(
                    config_token,
                    CallEvent::Done(json!({
                        "settings": {
                            "mcpGatewayEnabled": true,
                            "mcpServers": {
                                "zeta": {"transport": {
                                    "type": "http",
                                    "url": "https://linked.example/mcp",
                                    "headers": [{"name": "Authorization", "value": "x", "sensitive": true}]
                                }},
                                "linked-only": {"transport": {"type": "stdio", "command": "npx", "args": ["linked"]}}
                            }
                        },
                        "managedPolicy": {
                            "organization": "Linked Org",
                            "lockedSettings": ["mcpServers.zeta"]
                        }
                    })),
                    cx,
                );
                panel.scope.update(cx, |scope, cx| {
                    scope.set_search_for_test(
                        crate::settings_labs::ScopeSearch {
                            project: None,
                            machine: Some(linked.to_owned()),
                        },
                        cx,
                    );
                });
            });
        });

        let linked_calls = drain_calls(&calls);
        let mcp_token = token_of(&linked_calls, Call::McpGatewayServers);
        let agents_token = token_of(&linked_calls, Call::ToolsAgentMcpServers);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    mcp_token,
                    CallEvent::Done(json!({
                        "enabled": true,
                        "servers": [
                            {"name": "zeta", "summary": "https://linked.example/mcp", "signIn": "no-sign-in"},
                            {"name": "linked-only", "summary": "npx linked", "signIn": "no-sign-in"}
                        ]
                    })),
                    cx,
                );
                panel.on_call(
                    agents_token,
                    CallEvent::Done(json!({
                        "servers": [
                            {
                                "name": "alpha",
                                "transport": {"type": "http", "url": "https://primary.example/mcp"},
                                "valuesToEnter": [],
                                "dropped": [],
                                "sources": [{"agent": "Claude", "driver": "claudeAgent", "file": "~/.claude.json"}]
                            },
                            {
                                "name": "zeta",
                                "transport": {
                                    "type": "http",
                                    "url": "https://linked.example/mcp",
                                    "headers": [{"name": "Authorization", "value": "x", "sensitive": true}]
                                },
                                "valuesToEnter": [],
                                "dropped": [],
                                "sources": [{"agent": "Claude", "driver": "claudeAgent", "file": "~/.claude.json"}]
                            }
                        ]
                    })),
                    cx,
                );
            });
        });

        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let selected = panel.selected_config(cx).expect("linked config");
            assert!(selected.tools.mcp_servers.contains_key("linked-only"));
            assert!(!selected.tools.mcp_servers.contains_key("alpha"));

            let zeta = tools::McpGatewayServer {
                name: "zeta".to_owned(),
                summary: "https://linked.example/mcp".to_owned(),
                unavailable: None,
                icon: None,
                sign_in: tools::McpSignIn::NoSignIn,
            };
            let note = tools::mcp_server_note(&zeta, Some(&selected.tools.mcp_servers["zeta"]));
            assert_eq!(
                note.map(|note| note.kind),
                Some(tools::McpNoteKind::Headers)
            );
            assert_eq!(
                panel.managed_reason("zeta", cx).as_deref(),
                Some("Managed by Linked Org.")
            );
            assert_eq!(panel.managed_reason("alpha", cx), None);

            let inventory = panel.agents.as_ref().unwrap().as_ref().unwrap();
            let names: Vec<&str> = panel
                .visible_agent_indices(cx)
                .into_iter()
                .map(|index| inventory.servers[index].name.as_str())
                .collect();
            assert_eq!(names, vec!["alpha", "zeta"]);
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn refreshing_the_selected_linked_config_refetches_inventory(cx: &mut gpui::TestAppContext) {
        let linked = "linked-config-refresh";
        let data = scope_with(vec![
            environment(
                "primary",
                true,
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
            environment(
                linked,
                true,
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
        ]);
        let (panel, actions, calls, ref mut cx) = panel_with_actions(cx, data);
        crate::environments::set_sender_for_test(linked, Some(actions));
        activate(&panel, cx);
        let config_token = token_of(&drain_calls(&calls), Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_streamed_config(
                    linked.to_owned(),
                    EnvironmentToolsConfig::from_config(&json!({
                        "settings": {
                            "mcpGatewayEnabled": true,
                            "mcpServers": {
                                "alpha": {"transport": {"type": "http", "url": "https://alpha.example/mcp"}}
                            }
                        }
                    })),
                    cx,
                );
                panel.on_call(
                    config_token,
                    CallEvent::Done(json!({"settings": {"mcpGatewayEnabled": false}})),
                    cx,
                );
                assert!(panel.any_gateway_enabled(cx));
                panel.scope.update(cx, |scope, cx| {
                    scope.set_search_for_test(
                        crate::settings_labs::ScopeSearch {
                            project: None,
                            machine: Some(linked.to_owned()),
                        },
                        cx,
                    );
                });
            });
        });
        let first_mcp = token_of(&drain_calls(&calls), Call::McpGatewayServers);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    first_mcp,
                    CallEvent::Done(json!({"enabled": true, "servers": []})),
                    cx,
                );
                panel.set_streamed_config(
                    linked.to_owned(),
                    EnvironmentToolsConfig::from_config(&json!({
                        "settings": {
                            "mcpGatewayEnabled": true,
                            "mcpServers": {
                                "beta": {"transport": {"type": "http", "url": "https://beta.example/mcp"}}
                            }
                        },
                    })),
                    cx,
                );
            });
        });

        let second_mcp = token_of(&drain_calls(&calls), Call::McpGatewayServers);
        assert_ne!(first_mcp, second_mcp);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    first_mcp,
                    CallEvent::Done(json!({
                        "enabled": true,
                        "servers": [{"name": "stale", "summary": "https://stale.example", "signIn": "signed-in"}]
                    })),
                    cx,
                );
                assert!(panel.mcp.is_none());
                panel.on_call(
                    second_mcp,
                    CallEvent::Done(json!({
                        "enabled": true,
                        "servers": [{"name": "beta", "summary": "https://beta.example/mcp", "signIn": "signed-in"}]
                    })),
                    cx,
                );
                let inventory = panel.mcp.as_ref().unwrap().as_ref().unwrap();
                assert_eq!(inventory.servers[0].name, "beta");
            });
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn disconnect_drops_the_linked_config_and_its_late_response(cx: &mut gpui::TestAppContext) {
        let linked = "linked-disconnect";
        let data = scope_with(vec![
            environment(
                "primary",
                true,
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
            environment(
                linked,
                true,
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
        ]);
        let (panel, actions, calls, ref mut cx) = panel_with_actions(cx, data);
        crate::environments::set_sender_for_test(linked, Some(actions));
        activate(&panel, cx);
        let config_token = token_of(&drain_calls(&calls), Call::GetConfig);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_data(
                        scope_with(vec![
                            environment(
                                "primary",
                                true,
                                PermissionState::granted(ScopeRequirement::OrchestrationRead),
                            ),
                            environment(linked, false, PermissionState::Unknown),
                        ]),
                        cx,
                    );
                });
                panel.on_call(
                    config_token,
                    CallEvent::Done(json!({
                        "settings": {"mcpGatewayEnabled": true, "mcpServers": {}}
                    })),
                    cx,
                );
                assert!(!panel.configs.contains_key(linked));
                assert!(!panel.any_gateway_enabled(cx));
            });
        });
        assert!(
            !drain_calls(&calls)
                .iter()
                .any(|(_, call)| *call == Call::GetConfig),
            "a disconnected environment is not asked again"
        );
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn a_stale_inventory_response_is_ignored_after_a_scope_switch(cx: &mut gpui::TestAppContext) {
        let linked = "linked-stale-inventory";
        let data = scope_with(vec![
            environment(
                "primary",
                true,
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
            environment(
                linked,
                true,
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            ),
        ]);
        let (panel, actions, calls, ref mut cx) = panel_with_actions(cx, data);
        crate::environments::set_sender_for_test(linked, Some(actions));
        activate(&panel, cx);
        let primary_mcp = token_of(&drain_calls(&calls), Call::McpGatewayServers);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_search_for_test(
                        crate::settings_labs::ScopeSearch {
                            project: None,
                            machine: Some(linked.to_owned()),
                        },
                        cx,
                    );
                });
            });
        });
        let linked_calls = drain_calls(&calls);
        let linked_mcp = token_of(&linked_calls, Call::McpGatewayServers);
        assert_ne!(primary_mcp, linked_mcp);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    primary_mcp,
                    CallEvent::Done(json!({
                        "enabled": true,
                        "servers": [{"name": "stale", "summary": "https://stale.example", "signIn": "signed-in"}]
                    })),
                    cx,
                );
                assert!(panel.mcp.is_none());
                panel.on_call(
                    linked_mcp,
                    CallEvent::Done(json!({
                        "enabled": true,
                        "servers": [{"name": "fresh", "summary": "https://fresh.example", "signIn": "signed-in"}]
                    })),
                    cx,
                );
                let inventory = panel.mcp.as_ref().unwrap().as_ref().unwrap();
                assert_eq!(inventory.servers[0].name, "fresh");
            });
        });
        crate::environments::set_sender_for_test(linked, None);
    }
}
