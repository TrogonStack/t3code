//! The Devices tab: `DeviceIntegrationSettings` (IntegrationsSettings.tsx:804-1030) and
//! `DeviceSourcesSettings` (DeviceSourcesSettings.tsx) with their host editors. The panel owns
//! its popovers, editors and requests, so the other tabs stay untouched. Server-settings writes
//! follow the Labs tab: optimistic, put back when the call fails.

mod editors;
pub(in crate::ui::settings) mod widgets;

use super::components::{Toggle, group, reset_button, section, switch};
use super::scope_inheritance::{Marker, PopTrigger, marker_row, popup_shell};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::settings_devices::{
    self as devices, AddKind, DeviceConfig, DeviceState, Key, Row, SimlockHost, Source,
    StatusAction, Tone, Tool,
};
use crate::settings_labs::{Scope, resolve};
use crate::status::CallEvent;
use editors::Editor;
use gpui::{ElementId, Subscription};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;
use widgets::{Variant, button, icon_button, menu_item, spinner, warning, xs_button};

#[derive(Clone, Copy, Debug, Default)]
struct PlatformHover {
    open: bool,
    trigger: bool,
    content: bool,
    epoch: u64,
}

/// Opens a platform popover on hover and closes it once the pointer has left both the trigger and
/// the popup. The epoch drops a pending close when the pointer comes back.
fn platform_hover(
    state: &Entity<PlatformHover>,
    entered: bool,
    trigger: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let epoch = state.update(cx, |state, _| {
        state.epoch += 1;
        if trigger {
            state.trigger = entered;
        } else {
            state.content = entered;
        }
        if entered {
            state.open = true;
        }
        state.epoch
    });
    window.refresh();
    if entered {
        return;
    }
    let state = state.clone();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            cx.update(|window, cx| {
                state.update(cx, |state, _| {
                    if state.epoch == epoch && !state.trigger && !state.content {
                        state.open = false;
                    }
                });
                window.refresh();
            })
            .ok();
        })
        .detach();
}

/// A switch write in flight.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    Key(Key),
}

/// A version action in flight (`pendingAction`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Versions {
    Update(Tool),
    Inspect,
}

/// What a request in flight is for.
enum Pending {
    Configure {
        previous: DeviceConfig,
    },
    Override {
        previous: DeviceConfig,
    },
    List {
        versions: Option<Versions>,
        environment: String,
    },
    Hosts {
        previous: DeviceConfig,
        title: &'static str,
    },
    Test {
        seq: u64,
    },
    RowTest {
        label: String,
    },
    Account {
        seq: u64,
    },
    EnvironmentConfig {
        environment: String,
    },
    DeviceState {
        environment: String,
        generation: u64,
    },
    SimlockIdentity {
        environment: String,
        generation: u64,
    },
    SimlockSave {
        environment: String,
        hosts: Vec<SimlockHost>,
    },
    Secret {
        field: Entity<super::secret_field::SecretField>,
    },
}

struct SimlockSaveBatch {
    remaining: usize,
    failures: Vec<String>,
    title: &'static str,
}

struct DeviceStateRequest {
    token: u64,
    generation: u64,
    sender: ActionSender,
}

/// A failure or a test result, shown under the sources card in place of the web's toast.
struct Notice {
    title: String,
    description: String,
    error: bool,
}

pub struct DevicesPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    active: bool,
    wide: bool,
    config: DeviceConfig,
    projects: devices::ProjectIds,
    state: Option<DeviceState>,
    busy: Option<Busy>,
    versions: Option<Versions>,
    update_error: Option<(Tool, String)>,
    pending: HashMap<u64, Pending>,
    next_token: u64,
    notice: Option<Notice>,
    add_menu: bool,
    row_menu: Option<String>,
    editor: Option<Editor>,
    secret_sources: Vec<crate::secret_source::SecretSource>,
    retrying: Option<String>,
    retry_token: Option<u64>,
    environment_configs: HashMap<String, DeviceConfig>,
    config_attempted: HashSet<String>,
    device_states: HashMap<String, DeviceState>,
    state_requests: HashMap<String, DeviceStateRequest>,
    state_errors: HashMap<String, String>,
    state_generations: HashMap<String, u64>,
    state_retry: HashSet<String>,
    state_selection: Vec<String>,
    simlock_save: Option<SimlockSaveBatch>,
    #[cfg(test)]
    test_senders: HashMap<String, ActionSender>,
    _subscriptions: Vec<Subscription>,
}

/// What the scope bar says about the one attached environment.
struct Ctx {
    in_project: bool,
    members: Vec<String>,
    label: String,
    machine: crate::projects::MachineKind,
    connected: bool,
    hub: Result<(), String>,
    agent: Result<(), String>,
}

fn is_state(value: &Value) -> bool {
    value.get("hosts").is_some()
}

impl DevicesPanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let observed = cx.observe(&scope, |_, _, cx| cx.notify());
        Self {
            actions,
            scope,
            active: false,
            wide: true,
            config: DeviceConfig::default(),
            projects: devices::ProjectIds::new(),
            secret_sources: Vec::new(),
            state: None,
            busy: None,
            versions: None,
            update_error: None,
            pending: HashMap::new(),
            next_token: devices::TOKEN_BASE,
            notice: None,
            add_menu: false,
            row_menu: None,
            editor: None,
            retrying: None,
            retry_token: None,
            environment_configs: HashMap::new(),
            config_attempted: HashSet::new(),
            device_states: HashMap::new(),
            state_requests: HashMap::new(),
            state_errors: HashMap::new(),
            state_generations: HashMap::new(),
            state_retry: HashSet::new(),
            state_selection: Vec::new(),
            simlock_save: None,
            #[cfg(test)]
            test_senders: HashMap::new(),
            _subscriptions: vec![observed],
        }
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    /// The tab only reads the environments' live device state while it is on screen.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.state_retry
                .extend(self.state_selection.iter().cloned());
            self.sync_device_states(cx);
        } else {
            self.stop_all_device_states();
        }
        cx.notify();
    }

    fn stop_device_state(&mut self, environment: &str) {
        let Some(request) = self.state_requests.remove(environment) else {
            return;
        };
        let _ = request.sender.try_send(Action::EndCall {
            token: request.token,
        });
        self.pending.remove(&request.token);
    }

    fn stop_all_device_states(&mut self) {
        let environments: Vec<String> = self.state_requests.keys().cloned().collect();
        for environment in environments {
            self.stop_device_state(&environment);
        }
    }

    fn start_device_state(&mut self, environment: &crate::settings_labs::Environment) -> bool {
        let id = environment.id.clone();
        let Some(sender) = self.action_sender(&id) else {
            self.state_errors.insert(
                id,
                "The environment's connection is unavailable.".to_owned(),
            );
            return false;
        };
        let generation = self.state_generations.get(&id).copied().unwrap_or(0) + 1;
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call: Call::SubscribeDeviceState,
            payload: json!({}),
        };
        if sender.try_send(action).is_err() {
            self.state_errors.insert(
                id,
                "The environment's connection is unavailable.".to_owned(),
            );
            return false;
        }
        self.state_generations.insert(id.clone(), generation);
        self.state_requests.insert(
            id.clone(),
            DeviceStateRequest {
                token,
                generation,
                sender,
            },
        );
        self.pending.insert(
            token,
            Pending::DeviceState {
                environment: id.clone(),
                generation,
            },
        );
        self.state_errors.remove(&id);
        self.state_retry.remove(&id);
        true
    }

    fn selected_environments(&self, cx: &App) -> Vec<crate::settings_labs::Environment> {
        let (search, data) = {
            let scope = self.scope.read(cx);
            (scope.search().clone(), scope.data().clone())
        };
        match resolve(&search, &data) {
            Scope::All => data.environments.clone(),
            Scope::Environment(id) => data
                .environments
                .iter()
                .filter(|environment| environment.id == id)
                .cloned()
                .collect(),
            Scope::Project(ids) => data
                .environments
                .iter()
                .filter(|environment| ids.contains(&environment.id))
                .cloned()
                .collect(),
            Scope::Unavailable(_) => Vec::new(),
        }
    }

    fn can_read_device_state(environment: &crate::settings_labs::Environment) -> bool {
        environment.connected
            && environment
                .permission
                .grants(crate::permissions::ScopeRequirement::OrchestrationRead)
    }

    /// Subscribes to the selected environments' own device state. Attached state never stands in
    /// for a linked environment: each row reads the snapshot its environment's stream sent.
    fn sync_device_states(&mut self, cx: &App) {
        if !self.active {
            return;
        }
        let selected = self.selected_environments(cx);
        let ids: Vec<String> = selected
            .iter()
            .map(|environment| environment.id.clone())
            .collect();
        if ids != self.state_selection {
            self.state_selection = ids.clone();
            for id in &ids {
                self.state_retry.insert(id.clone());
                self.state_errors.remove(id);
            }
        }
        let selected_ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let known: HashSet<String> = self
            .state_requests
            .keys()
            .chain(self.device_states.keys())
            .chain(self.state_errors.keys())
            .cloned()
            .collect();
        for id in known {
            if !selected_ids.contains(id.as_str()) {
                self.stop_device_state(&id);
                self.device_states.remove(&id);
                self.state_errors.remove(&id);
                self.state_retry.remove(&id);
            }
        }
        for environment in &selected {
            if !Self::can_read_device_state(environment) {
                self.stop_device_state(&environment.id);
                self.device_states.remove(&environment.id);
                self.state_errors.remove(&environment.id);
                self.state_retry.insert(environment.id.clone());
                continue;
            }
            if self.state_requests.contains_key(&environment.id)
                || !self.state_retry.contains(&environment.id)
            {
                continue;
            }
            self.start_device_state(environment);
        }
        self.refresh_selected_configs(cx);
    }

    /// The attached environment's device settings and the projects that hold the overrides.
    pub fn set_data(
        &mut self,
        config: DeviceConfig,
        projects: devices::ProjectIds,
        secret_sources: Vec<crate::secret_source::SecretSource>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = self.projects != projects;
        if self.secret_sources != secret_sources {
            self.secret_sources = secret_sources;
            if let Some(editor) = &self.editor {
                editor.set_sources(&self.secret_sources, cx);
            }
        }
        self.projects = projects;
        let saving = self.pending.values().any(|pending| {
            matches!(
                pending,
                Pending::Configure { .. }
                    | Pending::Override { .. }
                    | Pending::Hosts { .. }
                    | Pending::SimlockSave { .. }
            )
        });
        if !saving && self.config != config {
            self.config = config;
            changed = true;
        }
        self.environment_configs
            .insert("primary".to_owned(), self.config.clone());
        if changed {
            cx.notify();
        }
    }

    /// Closes menus and the dialog as the settings page opens, and asks for the device state.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.add_menu = false;
        self.row_menu = None;
        self.editor = None;
        self.notice = None;
        self.update_error = None;
        self.retrying = None;
        self.retry_token = None;
        self.environment_configs
            .retain(|environment, _| environment == "primary");
        self.config_attempted.clear();
        self.stop_all_device_states();
        self.device_states.clear();
        self.state_errors.clear();
        self.state_retry.clear();
        self.state_selection.clear();
        self.list(json!({}), None, cx);
        self.sync_device_states(cx);
        cx.notify();
    }

    /// Closes the innermost open menu or the dialog; returns whether there was one.
    pub fn close_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let closed = if self.row_menu.take().is_some() || std::mem::take(&mut self.add_menu) {
            true
        } else if let Some(editor) = &mut self.editor {
            if std::mem::take(&mut editor.app_menu) {
                true
            } else if editor.saving {
                false
            } else {
                self.editor = None;
                true
            }
        } else {
            false
        };
        if closed {
            cx.notify();
        }
        closed
    }

    fn action_sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            return Some(self.actions.clone());
        }
        #[cfg(test)]
        if let Some(sender) = self.test_senders.get(environment) {
            return Some(sender.clone());
        }
        crate::environments::sender(environment)
    }

    fn send_to(&mut self, environment: &str, call: Call, payload: Value, pending: Pending) -> bool {
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call,
            payload,
        };
        let Some(sender) = self.action_sender(environment) else {
            return false;
        };
        if sender.try_send(action).is_err() {
            return false;
        }
        self.pending.insert(token, pending);
        true
    }

    fn send(&mut self, call: Call, payload: Value, pending: Pending) -> bool {
        self.send_to("primary", call, payload, pending)
    }

    fn list(&mut self, payload: Value, versions: Option<Versions>, cx: &mut Context<Self>) {
        self.list_to("primary", payload, versions, cx);
    }

    fn list_to(
        &mut self,
        environment: &str,
        payload: Value,
        versions: Option<Versions>,
        cx: &mut Context<Self>,
    ) {
        let sent = self.send_to(
            environment,
            Call::DeviceList,
            payload,
            Pending::List {
                versions,
                environment: environment.to_owned(),
            },
        );
        if environment == "primary" && sent {
            self.versions = versions;
        }
        cx.notify();
    }

    fn retry_host(&mut self, host: String, cx: &mut Context<Self>) {
        let token = self.next_token;
        if !self.send(
            Call::DeviceList,
            json!({ "retryHostId": host }),
            Pending::List {
                versions: None,
                environment: "primary".to_owned(),
            },
        ) {
            self.retrying = None;
            self.retry_token = None;
        } else {
            self.retrying = Some(host);
            self.retry_token = Some(token);
        }
        cx.notify();
    }

    /// The Simlock host lists of every environment whose config is loaded. The attached
    /// environment is always available; linked ones arrive through `server.getConfig`.
    fn simlock_environments(&mut self, cx: &mut Context<Self>) -> Vec<devices::SimlockEnvironment> {
        self.refresh_simlock_configs(cx);
        self.loaded_simlock_environments(cx)
    }

    fn loaded_simlock_environments(&self, cx: &App) -> Vec<devices::SimlockEnvironment> {
        let data = self.scope.read(cx).data().clone();
        let mut environments = Vec::new();
        for environment in &data.environments {
            let Some(config) = self.environment_configs.get(&environment.id) else {
                continue;
            };
            environments.push(devices::SimlockEnvironment {
                id: environment.id.clone(),
                label: environment.label.clone(),
                hosts: config.simlock_device_hosts.clone(),
            });
        }
        if environments.is_empty() {
            environments.push(devices::SimlockEnvironment {
                id: "primary".to_owned(),
                label: self
                    .scope
                    .read(cx)
                    .data()
                    .environments
                    .first()
                    .map_or_else(|| "Environment".to_owned(), |env| env.label.clone()),
                hosts: self.config.simlock_device_hosts.clone(),
            });
        }
        environments
    }

    /// Reads linked environments' configs so a shared Simlock host keeps each environment's own
    /// token. Only connected environments that grant read access are asked.
    fn refresh_simlock_configs(&mut self, cx: &mut Context<Self>) {
        self.refresh_configs(cx, false);
    }

    fn refresh_selected_configs(&mut self, cx: &App) {
        self.refresh_configs(cx, true);
    }

    fn refresh_configs(&mut self, cx: &App, selected_only: bool) {
        let data = self.scope.read(cx).data().clone();
        for environment in &data.environments {
            if environment.id == "primary"
                || (selected_only && !self.state_selection.contains(&environment.id))
                || !environment.connected
                || !environment
                    .permission
                    .grants(crate::permissions::ScopeRequirement::OrchestrationRead)
                || self.environment_configs.contains_key(&environment.id)
                || self.config_attempted.contains(&environment.id)
            {
                continue;
            }
            let Some(sender) = self.action_sender(&environment.id) else {
                continue;
            };
            let token = self.next_token;
            self.next_token += 1;
            let action = Action::Call {
                token,
                call: Call::GetConfig,
                payload: json!({}),
            };
            if sender.try_send(action).is_ok() {
                self.config_attempted.insert(environment.id.clone());
                self.pending.insert(
                    token,
                    Pending::EnvironmentConfig {
                        environment: environment.id.clone(),
                    },
                );
            }
        }
    }

    fn send_identity_requests(
        &mut self,
        requests: Vec<editors::IdentityRequest>,
        cx: &mut Context<Self>,
    ) {
        for request in requests {
            let editors::IdentityRequest {
                environment,
                generation,
                payload,
            } = request;
            let sent = self.send_to(
                &environment,
                Call::DeviceSimlockIdentity,
                payload,
                Pending::SimlockIdentity {
                    environment: environment.clone(),
                    generation,
                },
            );
            if !sent && let Some(editor) = &mut self.editor {
                editor.finish_identity(
                    &environment,
                    generation,
                    CallEvent::Failed(tr("The environment is not connected.")),
                );
            }
        }
        cx.notify();
    }

    fn ctx(&self, cx: &App) -> Ctx {
        let scope = self.scope.read(cx);
        let (search, data) = (scope.search(), scope.data());
        let environment = data
            .environments
            .iter()
            .find(|e| e.connected && e.writable)
            .or(data.environments.first());
        Ctx {
            in_project: matches!(resolve(search, data), Scope::Project(_)),
            members: search
                .project
                .as_ref()
                .and_then(|key| self.projects.get(key))
                .cloned()
                .unwrap_or_default(),
            label: environment.map_or_else(|| "Environment".to_owned(), |e| e.label.clone()),
            machine: environment.map_or(crate::projects::MachineKind::Desktop, |e| e.machine),
            connected: environment.is_some_and(|e| e.connected && e.writable),
            hub: devices::reach(Key::Hub, search, data),
            agent: devices::reach(Key::Agent, search, data),
        }
    }

    fn project_override(&self, key: Key, ctx: &Ctx) -> Option<bool> {
        ctx.members
            .iter()
            .find_map(|id| self.config.project_override(key, id))
    }

    fn value(&self, key: Key, ctx: &Ctx) -> bool {
        if ctx.in_project && key.project_scoped() {
            self.project_override(key, ctx)
                .unwrap_or_else(|| self.config.environment_value(key))
        } else {
            self.config.environment_value(key)
        }
    }

    fn loaded(&self) -> bool {
        self.state.is_some()
    }

    fn hub_busy(&self) -> bool {
        self.busy.is_some() || self.state.as_ref().is_some_and(DeviceState::busy)
    }

    fn hosts_busy(&self) -> bool {
        self.pending
            .values()
            .any(|p| matches!(p, Pending::Hosts { .. }))
    }

    /// Whether the switch ignores clicks (IntegrationsSettings.tsx:950-1017).
    fn gated(&self, key: Key, ctx: &Ctx) -> bool {
        match key {
            Key::Hub => ctx.hub.is_err() || !self.loaded() || !ctx.connected || self.hub_busy(),
            Key::Agent => {
                ctx.agent.is_err()
                    || !ctx.connected
                    || (!ctx.in_project
                        && (!self.loaded()
                            || !self.config.enable_device_support
                            || self.hub_busy()))
            }
        }
    }

    fn toggle(&mut self, key: Key, cx: &mut Context<Self>) {
        let ctx = self.ctx(cx);
        if self.gated(key, &ctx) {
            return;
        }
        let next = !self.value(key, &ctx);
        self.write(key, Some(next), &ctx, cx);
    }

    fn reset(&mut self, key: Key, cx: &mut Context<Self>) {
        let ctx = self.ctx(cx);
        if self.gated(key, &ctx) {
            return;
        }
        let value = if ctx.in_project && key.project_scoped() {
            None
        } else {
            Some(false)
        };
        self.write(key, value, &ctx, cx);
    }

    /// A project scope writes the override of every project of the group (`None` removes it);
    /// anywhere else the environment's value is written through `device.configure`.
    fn write(&mut self, key: Key, value: Option<bool>, ctx: &Ctx, cx: &mut Context<Self>) {
        let previous = self.config.clone();
        if ctx.in_project && key.project_scoped() {
            let patch = devices::merge_override_patches(
                ctx.members
                    .iter()
                    .map(|id| devices::override_patch(&self.config, id, key, value))
                    .collect(),
            );
            for id in &ctx.members {
                let entry = self
                    .config
                    .project_settings_overrides
                    .entry(id.clone())
                    .or_default();
                match value {
                    Some(value) => {
                        entry.insert(key.wire().to_owned(), json!(value));
                    }
                    None => {
                        entry.remove(key.wire());
                    }
                }
            }
            if !self.send(
                Call::UpdateSettings,
                patch,
                Pending::Override {
                    previous: previous.clone(),
                },
            ) {
                self.config = previous;
            }
        } else {
            let value = value.unwrap_or(false);
            match key {
                Key::Hub => {
                    self.config.enable_device_support = value;
                    if !value {
                        self.config.enable_agent_device_access = false;
                    }
                }
                Key::Agent => self.config.enable_agent_device_access = value,
            }
            if self.send(
                Call::DeviceConfigure,
                devices::configure_payload(key, value),
                Pending::Configure {
                    previous: previous.clone(),
                },
            ) {
                self.busy = Some(Busy::Key(key));
            } else {
                self.config = previous;
            }
        }
        cx.notify();
    }

    fn update_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.update_error = None;
        self.list(
            json!({"updateTool": tool.wire()}),
            Some(Versions::Update(tool)),
            cx,
        );
    }

    fn check_versions(&mut self, cx: &mut Context<Self>) {
        self.update_error = None;
        self.list(json!({"inspectOnly": true}), Some(Versions::Inspect), cx);
    }

    fn notify_failure(&mut self, title: impl Into<String>, description: impl Into<String>) {
        self.notice = Some(Notice {
            title: title.into(),
            description: description.into(),
            error: true,
        });
    }

    /// The outcome of a request.
    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_))
            && !matches!(self.pending.get(&token), Some(Pending::DeviceState { .. }))
        {
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        if let Pending::DeviceState {
            environment,
            generation,
        } = pending
        {
            let current = self
                .state_requests
                .get(&environment)
                .is_some_and(|request| request.token == token && request.generation == generation);
            if !current {
                return;
            }
            match event {
                CallEvent::Progress(value) => {
                    self.device_states
                        .insert(environment.clone(), DeviceState::parse(&value));
                    self.state_errors.remove(&environment);
                    self.pending.insert(
                        token,
                        Pending::DeviceState {
                            environment,
                            generation,
                        },
                    );
                }
                CallEvent::Done(_) => {
                    self.state_requests.remove(&environment);
                    self.device_states.remove(&environment);
                    self.state_errors.insert(
                        environment,
                        "Device status is no longer available.".to_owned(),
                    );
                }
                CallEvent::Failed(message) => {
                    self.state_requests.remove(&environment);
                    self.device_states.remove(&environment);
                    self.state_errors.insert(environment, message);
                }
            }
            cx.notify();
            return;
        }
        if let Pending::Secret { field } = pending {
            use super::secret_field::Check;
            let state = match event {
                CallEvent::Done(value) if value["_tag"] == "Resolved" => Check::Resolved,
                CallEvent::Done(value) => Check::Failed(
                    value["detail"]
                        .as_str()
                        .unwrap_or("The secret could not be resolved.")
                        .to_owned(),
                ),
                CallEvent::Failed(message) => Check::Failed(message),
                CallEvent::Progress(_) => return,
            };
            field.update(cx, |field, cx| field.set_check(state, cx));
            return;
        }
        let label = self.ctx(cx).label;
        match (pending, event) {
            (Pending::Configure { previous }, event) => {
                self.busy = None;
                match event {
                    CallEvent::Done(value) if is_state(&value) => {
                        let state = DeviceState::parse(&value);
                        self.state = Some(state.clone());
                        self.device_states.insert("primary".to_owned(), state);
                    }
                    CallEvent::Failed(_) => {
                        self.config = previous;
                        self.notify_failure(
                            "Device settings not saved on all environments",
                            format!("Could not update {label}."),
                        );
                    }
                    _ => {}
                }
            }
            (Pending::Override { previous }, CallEvent::Failed(_)) => {
                self.config = previous;
                self.notify_failure(
                    "Device settings not saved on all environments",
                    format!("Could not update {label}."),
                );
            }
            (
                Pending::List {
                    versions,
                    environment,
                },
                event,
            ) => {
                if environment == "primary" {
                    if self.retry_token == Some(token) {
                        self.retrying = None;
                        self.retry_token = None;
                    }
                    if self.versions == versions {
                        self.versions = None;
                    }
                }
                match event {
                    CallEvent::Done(value) => {
                        let state = DeviceState::parse(&value);
                        if environment == "primary" {
                            self.state = Some(state.clone());
                            self.update_error = None;
                        }
                        if self.state_selection.contains(&environment)
                            && !self.device_states.contains_key(&environment)
                        {
                            self.device_states.insert(environment, state);
                        }
                    }
                    CallEvent::Failed(message) => match versions {
                        Some(Versions::Update(tool)) if environment == "primary" => {
                            self.update_error = Some((tool, message));
                        }
                        _ => self.notify_failure("Could not load devices", message),
                    },
                    CallEvent::Progress(_) => {}
                }
            }
            (Pending::Hosts { previous, title }, event) => match event {
                CallEvent::Done(_) => {
                    self.editor = None;
                    self.list(json!({}), None, cx);
                }
                CallEvent::Failed(message) => {
                    self.config = previous;
                    if let Some(editor) = &mut self.editor {
                        editor.saving = false;
                        editor.error = Some(message.clone());
                    }
                    self.notify_failure(title, format!("{label}: {message}"));
                }
                CallEvent::Progress(_) => {}
            },
            (Pending::Test { seq }, event) => {
                if let Some(editor) = self.editor.as_mut().filter(|e| e.seq == seq) {
                    editor.finish_test(event);
                }
            }
            (Pending::RowTest { label: host }, event) => {
                self.notice = Some(match event {
                    CallEvent::Failed(message) => Notice {
                        title: format!("{host}: 1 of 1 environments failed"),
                        description: format!("{label}: {message}"),
                        error: true,
                    },
                    _ => Notice {
                        title: format!("{host}: connection checks passed"),
                        description: tr(
                            "Connected or already available locally on each selected environment.",
                        ),
                        error: false,
                    },
                });
            }
            (Pending::Account { seq }, event) => {
                if let Some(editor) = self.editor.as_mut().filter(|e| e.seq == seq) {
                    editor.finish_account(event);
                }
            }
            (Pending::EnvironmentConfig { environment }, event) => match event {
                CallEvent::Done(value) => {
                    let config = DeviceConfig::from_settings(&value["settings"]);
                    self.environment_configs.insert(environment.clone(), config);
                    let environments = self.loaded_simlock_environments(cx);
                    if let Some(editor) = &mut self.editor {
                        editor.set_simlock_environments_data(&environments);
                    }
                }
                CallEvent::Failed(_) => {
                    self.config_attempted.remove(&environment);
                }
                CallEvent::Progress(_) => {}
            },
            (
                Pending::SimlockIdentity {
                    environment,
                    generation,
                },
                event,
            ) => {
                if let Some(editor) = &mut self.editor {
                    editor.finish_identity(&environment, generation, event);
                }
            }
            (Pending::SimlockSave { environment, hosts }, event) => {
                let failure = match event {
                    CallEvent::Done(settings) => {
                        let mut hosts = settings
                            .get("simlockDeviceHosts")
                            .and_then(|value| serde_json::from_value(value.clone()).ok())
                            .unwrap_or(hosts);
                        for host in &mut hosts {
                            host.redact_literal();
                        }
                        if environment == "primary" {
                            self.config.simlock_device_hosts = hosts.clone();
                        }
                        self.environment_configs
                            .entry(environment.clone())
                            .or_default()
                            .simlock_device_hosts = hosts;
                        None
                    }
                    CallEvent::Failed(message) => Some(message),
                    CallEvent::Progress(_) => return,
                };
                self.settle_simlock_save(&environment, failure, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn open_editor(
        &mut self,
        kind: AddKind,
        existing: Option<&Source>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_menu = false;
        self.row_menu = None;
        let simlock_environments = if kind == AddKind::Simlock {
            self.simlock_environments(cx)
        } else {
            Vec::new()
        };
        let editor = Editor::open(
            kind,
            existing,
            &self.config,
            &simlock_environments,
            &self.secret_sources,
            window,
            cx,
        );
        let account = editor.wants_account();
        self.editor = Some(editor);
        if account {
            self.check_account(cx);
        }
        if kind == AddKind::Simlock {
            self.simlock_identity_changed(cx);
        }
        cx.notify();
    }

    fn save_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(save) = editor.save(&self.config, cx) else {
            return;
        };
        match save {
            Err(message) => editor.error = Some(message),
            Ok(save) => {
                editor.saving = true;
                editor.error = None;
                if let Some(patches) = save.simlock_patches().map(|patches| patches.to_vec()) {
                    self.save_simlock(patches, save.title, cx);
                    cx.notify();
                    return;
                }
                let previous = self.config.clone();
                save.apply(&mut self.config);
                let payload = save.patch();
                if !self.send(
                    Call::UpdateSettings,
                    payload,
                    Pending::Hosts {
                        previous: previous.clone(),
                        title: save.title,
                    },
                ) {
                    self.config = previous;
                    if let Some(editor) = &mut self.editor {
                        editor.saving = false;
                    }
                }
            }
        }
        cx.notify();
    }

    /// Writes the shared Simlock fields to every loaded environment with that environment's own
    /// token. Successful environments stay saved when another one fails.
    fn save_simlock(
        &mut self,
        patches: Vec<(String, Vec<SimlockHost>)>,
        title: &'static str,
        cx: &mut Context<Self>,
    ) {
        if patches.is_empty() {
            if let Some(editor) = &mut self.editor {
                editor.saving = false;
            }
            return;
        }
        self.simlock_save = Some(SimlockSaveBatch {
            remaining: patches.len(),
            failures: Vec::new(),
            title,
        });
        for (environment, mut hosts) in patches {
            let payload = devices::hosts_patch("simlockDeviceHosts", &hosts);
            for host in &mut hosts {
                host.redact_literal();
            }
            if !self.send_to(
                &environment,
                Call::UpdateSettings,
                payload,
                Pending::SimlockSave {
                    environment: environment.clone(),
                    hosts,
                },
            ) {
                self.settle_simlock_save(
                    &environment,
                    Some(tr("The environment is not connected.")),
                    cx,
                );
            }
        }
    }

    fn settle_simlock_save(
        &mut self,
        environment: &str,
        failure: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(batch) = &mut self.simlock_save else {
            return;
        };
        if let Some(message) = failure {
            let label = self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .find(|candidate| candidate.id == environment)
                .map(|candidate| candidate.label.clone())
                .unwrap_or_else(|| environment.to_owned());
            batch.failures.push(format!("{label}: {message}"));
        }
        batch.remaining = batch.remaining.saturating_sub(1);
        if batch.remaining > 0 {
            return;
        }
        let batch = self.simlock_save.take().expect("batch checked above");
        if batch.failures.is_empty() {
            self.editor = None;
            self.list(json!({}), None, cx);
        } else {
            if let Some(editor) = &mut self.editor {
                editor.saving = false;
                editor.error = Some(batch.failures.join("\n"));
            }
            self.notify_failure(batch.title, batch.failures.join("\n"));
        }
        cx.notify();
    }

    fn remove(&mut self, row: &Row, cx: &mut Context<Self>) {
        self.row_menu = None;
        if let Source::Simlock(host) = &row.source {
            let patches: Vec<(String, Vec<SimlockHost>)> = self
                .loaded_simlock_environments(cx)
                .into_iter()
                .filter(|environment| {
                    environment
                        .hosts
                        .iter()
                        .any(|candidate| candidate.id == host.id)
                })
                .map(|environment| {
                    (
                        environment.id.clone(),
                        devices::update_simlock_hosts(&environment.hosts, host, true),
                    )
                })
                .collect();
            self.save_simlock(patches, "Simlock host not removed everywhere", cx);
            cx.notify();
            return;
        }
        let Some(save) = editors::removal(&row.source, &self.config) else {
            return;
        };
        let previous = self.config.clone();
        save.apply(&mut self.config);
        let patch = save.patch();
        if !self.send(
            Call::UpdateSettings,
            patch,
            Pending::Hosts {
                previous: previous.clone(),
                title: save.title,
            },
        ) {
            self.config = previous;
        }
        cx.notify();
    }

    fn test_row(&mut self, row: &Row, cx: &mut Context<Self>) {
        self.row_menu = None;
        if let Source::Ssh(host) = &row.source {
            self.send(
                Call::DeviceTestHost,
                devices::test_payload(host),
                Pending::RowTest {
                    label: host.label.clone(),
                },
            );
        }
        cx.notify();
    }

    pub(super) fn test_connection(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(payload) = editor.start_test(cx) else {
            return;
        };
        let seq = editor.seq;
        self.send(Call::DeviceTestHost, payload, Pending::Test { seq });
        cx.notify();
    }

    pub(super) fn check_secret(
        &mut self,
        field: &Entity<super::secret_field::SecretField>,
        provider: &str,
        reference: &str,
        cx: &mut Context<Self>,
    ) {
        let payload = crate::secret_source::check_payload(provider, reference);
        let pending = Pending::Secret {
            field: field.clone(),
        };
        if !self.send(Call::CheckSecretSource, payload, pending) {
            field.update(cx, |field, cx| {
                field.set_check(
                    super::secret_field::Check::Failed(tr("Could not reach the server.")),
                    cx,
                )
            });
        }
    }

    pub(super) fn check_account(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let payload = editor.start_account(cx);
        let seq = editor.seq;
        self.send(Call::DeviceEasAccount, payload, Pending::Account { seq });
        cx.notify();
    }

    fn simlock_token_event(
        &mut self,
        environment: &str,
        field: &Entity<super::secret_field::SecretField>,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.refresh_simlock_token(environment, field, cx);
        let requests = editor.sync_identity(cx);
        self.send_identity_requests(requests, cx);
        cx.notify();
    }

    fn simlock_identity_changed(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let requests = editor.sync_identity(cx);
        self.send_identity_requests(requests, cx);
        cx.notify();
    }

    fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }

    /// The switch, inert under a tooltip when the scope or a precondition forbids a write.
    fn switch_control(
        &self,
        id: &'static str,
        key: Key,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let checked = self.value(key, ctx);
        let why = match key {
            Key::Hub => ctx.hub.clone().err(),
            Key::Agent => ctx.agent.clone().err(),
        };
        let toggle: Toggle = if self.gated(key, ctx) {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| view.update(cx, |this, cx| this.toggle(key, cx)))
        };
        let switch = switch(id, checked, toggle, window, cx);
        if !self.gated(key, ctx) {
            return switch;
        }
        div()
            .id((id, 1usize))
            .opacity(0.5)
            .when_some(why, |inert, why| inert.tooltip(tooltip(why)))
            .child(switch)
            .into_any_element()
    }

    /// The spinner and label beside a switch whose write is in flight.
    fn pending_label(&self, key: Key, cx: &App) -> Option<AnyElement> {
        (self.busy == Some(Busy::Key(key))).then(|| {
            let muted = Tokens::of(cx).muted_foreground;
            h_flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(muted)
                .child(spinner(12., muted))
                .child(
                    self.state
                        .as_ref()
                        .map_or("Updating\u{2026}", DeviceState::setup_label),
                )
                .into_any_element()
        })
    }

    fn reset_control(
        &self,
        id: &'static str,
        key: Key,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dirty = if ctx.in_project && key.project_scoped() {
            self.project_override(key, ctx).is_some()
        } else if ctx.in_project {
            false
        } else {
            self.config.environment_value(key)
        };
        if !dirty || self.gated(key, ctx) {
            return None;
        }
        let view = cx.entity();
        Some(reset_button(
            id,
            move |_, _, cx| view.update(cx, |this, cx| this.reset(key, cx)),
            window,
            cx,
        ))
    }

    fn marker(&self, id: &'static str, key: Key, ctx: &Ctx) -> Marker {
        let project = self.project_override(key, ctx);
        let environment = self.config.environment_value(key);
        let (state, summary) =
            devices::inheritance(key, ctx.in_project, project, environment, &ctx.label);
        Marker {
            id,
            state,
            summary,
            layers: devices::layers(key, &ctx.label, ctx.in_project, project, environment),
            machine: ctx.machine,
            environment: ctx.label.clone(),
            groups: Vec::new(),
        }
    }

    /// `DeviceToolVersions`: the status link and its popover (DeviceToolVersions.tsx).
    fn version_link(
        &self,
        id: &'static str,
        tool: Tool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let key = ElementId::from(id);
        let open = window.use_keyed_state(ElementId::from((key.clone(), "open")), cx, |_, _| false);
        let opened = *open.read(cx);
        let toggled = open.clone();
        let label = self
            .state
            .as_ref()
            .map_or_else(|| tr("Version unknown"), |s| s.tool_label(tool));
        let trigger = div()
            .id(key)
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .cursor_pointer()
            .hover(move |style| style.text_color(foreground))
            .child(label);
        let snapshot = VersionsView {
            tool,
            version: self.state.as_ref().and_then(|s| s.tool(tool).cloned()),
            known: self
                .state
                .as_ref()
                .is_some_and(|s| s.local().is_some_and(|h| h.tools.is_some())),
            can_update: self.state.as_ref().is_some_and(|s| s.supports_tool_update),
            can_inspect: self
                .state
                .as_ref()
                .is_some_and(|s| s.supports_tool_inspection),
            pending: self.versions,
            error: self
                .update_error
                .as_ref()
                .filter(|(failed, _)| *failed == tool)
                .map(|(_, message)| message.clone()),
            enabled: self.ctx(cx).connected && self.versions.is_none() && !self.hub_busy(),
        };
        let view = cx.entity();
        Popover::new(ElementId::from((id, 2usize)))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(opened)
            .p_0()
            .appearance(false)
            .on_open_change(move |next, _, cx| toggled.update(cx, |open, _| *open = *next))
            .trigger(PopTrigger::new(trigger))
            .content(move |_, _, cx| popup_shell(cx).child(versions_body(&snapshot, &view, cx)))
            .into_any_element()
    }

    fn devices_card(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let wide = self.wide;
        let hub_status = self.version_link("settings-devices-hub-version", Tool::Hub, window, cx);
        let agent_status =
            self.version_link("settings-devices-agent-version", Tool::Agent, window, cx);
        let hub_switch = h_flex()
            .items_center()
            .gap_2()
            .children(self.pending_label(Key::Hub, cx))
            .child(self.switch_control("settings-devices-hub", Key::Hub, ctx, window, cx))
            .into_any_element();
        let agent_switch = h_flex()
            .items_center()
            .gap_2()
            .children(self.pending_label(Key::Agent, cx))
            .child(self.switch_control("settings-devices-agent", Key::Agent, ctx, window, cx))
            .into_any_element();
        let hub = marker_row(
            "settings-devices-hub-row",
            "Use devices",
            h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(
                    crate::localization::format_slots("862a3e2e99dfadb6", &[""]).unwrap_or_else(
                        || "Open simulators and emulators in the Device panel. Hub:".into(),
                    ),
                )
                .child(hub_status),
            Some(self.marker("settings-devices-hub-marker", Key::Hub, ctx)),
            self.reset_control("settings-devices-hub-reset", Key::Hub, ctx, window, cx),
            hub_switch,
            wide,
            window,
            cx,
        );
        let agent = marker_row(
            "settings-devices-agent-row",
            "Agents can use devices",
            h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(
                    crate::localization::format_slots("151f86b6dcd56244", &[""]).unwrap_or_else(
                        || {
                            "New agent sessions can open and drive these devices. agent-device:"
                                .into()
                        },
                    ),
                )
                .child(agent_status),
            Some(self.marker("settings-devices-agent-marker", Key::Agent, ctx)),
            self.reset_control("settings-devices-agent-reset", Key::Agent, ctx, window, cx),
            agent_switch,
            wide,
            window,
            cx,
        );
        group(vec![hub.into_any_element(), agent.into_any_element()], cx)
    }

    /// The Add source button and its menu (DeviceSourcesSettings.tsx:521-557).
    fn add_source(&self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let enabled = !disabled && self.editor.is_none();
        let theme = Tokens::of(cx);
        let foreground = theme.foreground;
        let trigger = button("settings-device-add", Variant::Outline, enabled, cx)
            .child(Icon::new(Icons::Plus).size(px(14.)))
            .child(tr("Add source"))
            .child(
                div()
                    .opacity(0.7)
                    .text_color(foreground)
                    .child(Icon::new(Icons::ChevronDown).size(px(14.))),
            );
        if !enabled {
            return trigger.into_any_element();
        }
        let items = devices::add_menu(
            self.state.as_ref(),
            self.config.simlock_device_hosts_enabled,
        );
        let view = cx.entity();
        let opened = view.clone();
        Popover::new("settings-device-add-menu")
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(self.add_menu)
            .p_0()
            .appearance(false)
            .on_open_change(move |next, _, cx| {
                opened.update(cx, |this, cx| {
                    this.add_menu = *next;
                    cx.notify();
                })
            })
            .trigger(PopTrigger::new(trigger))
            .content(move |_, _, cx| {
                popup_shell(cx)
                    .min_w(px(192.))
                    .p_1()
                    .children(items.iter().enumerate().map(|(index, (kind, label))| {
                        let (view, kind) = (view.clone(), *kind);
                        menu_item(("settings-device-add-item", index), *label, false, cx).on_click(
                            move |_, window, cx| {
                                view.update(cx, |this, cx| this.open_editor(kind, None, window, cx))
                            },
                        )
                    }))
            })
            .into_any_element()
    }

    fn platform_icons(
        &self,
        row: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let known: Vec<&devices::RowEnvironment> = row
            .environments
            .iter()
            .filter(|environment| environment.added && environment.platforms.is_some())
            .collect();
        [devices::Platform::Ios, devices::Platform::Android]
            .into_iter()
            .filter(|platform| {
                known.iter().any(|environment| {
                    environment.platforms.as_ref().is_some_and(|platforms| {
                        platforms
                            .iter()
                            .any(|availability| availability.platform == *platform)
                    })
                })
            })
            .map(|platform| self.platform_icon(row, platform, &known, window, cx))
            .collect()
    }

    fn platform_icon(
        &self,
        row: &Row,
        platform: devices::Platform,
        known: &[&devices::RowEnvironment],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let (name, icon) = match platform {
            devices::Platform::Ios => ("iOS", Icons::Apple),
            devices::Platform::Android => ("Android", Icons::Bot),
        };
        let entries: Vec<(&devices::RowEnvironment, &devices::Availability)> = known
            .iter()
            .filter_map(|environment| {
                environment
                    .platforms
                    .as_ref()?
                    .iter()
                    .find(|availability| availability.platform == platform)
                    .map(|availability| (*environment, availability))
            })
            .collect();
        let available_on: Vec<&devices::RowEnvironment> = entries
            .iter()
            .filter(|(_, availability)| availability.available)
            .map(|(environment, _)| *environment)
            .collect();
        let available = !available_on.is_empty();
        let partial = available && available_on.len() < entries.len();
        let uniform = entries.first().is_none_or(|(_, first)| {
            entries.iter().all(|(_, availability)| {
                availability.available == first.available && availability.reason == first.reason
            })
        });
        let shared_reason = entries
            .first()
            .and_then(|(_, availability)| availability.reason.clone());
        let text_color = if available {
            theme.foreground
        } else {
            theme.muted_foreground.opacity(0.45)
        };
        let row_key = row.key.clone();
        let id = |part| SharedString::from(format!("settings-device-{part}-{row_key}-{name}"));
        let content_id = ElementId::from(id("platform-content"));
        let hover = window.use_keyed_state(ElementId::from(id("platform-hover")), cx, |_, _| {
            PlatformHover::default()
        });
        let opened = hover.read(cx).open;
        let toggled = hover.clone();
        let trigger_hover = hover.clone();
        let mut trigger = div()
            .id(id("platform-trigger"))
            .debug_selector(|| format!("platform-trigger-{row_key}-{name}"))
            .relative()
            .size(px(24.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .text_color(text_color)
            .hover(move |style| style.bg(theme.accent))
            .on_hover(move |entered, window, cx| {
                platform_hover(&trigger_hover, *entered, true, window, cx)
            })
            .child(Icon::new(icon).size(px(16.)));
        if partial {
            trigger = trigger.child(
                div()
                    .absolute()
                    .top(px(1.))
                    .right(px(1.))
                    .size(px(6.))
                    .rounded_full()
                    .bg(warning(&theme)),
            );
        }
        let content_hover = hover.clone();
        let popover_debug = format!("platform-popover-{row_key}-{name}");
        let shared = row.shared;
        let several = row.environments.len() > 1;
        let environments = row.environments.clone();
        let entries: Vec<(String, String, bool, Option<String>)> = entries
            .iter()
            .map(|(environment, availability)| {
                (
                    environment.id.clone(),
                    environment.label.clone(),
                    availability.available,
                    availability.reason.clone(),
                )
            })
            .collect();
        let environment_row = |row_key: &str,
                               name: &str,
                               environment: &devices::RowEnvironment,
                               detail: Option<String>,
                               cx: &App| {
            let theme = Tokens::of(cx);
            let row_key = row_key.to_owned();
            let name = name.to_owned();
            let environment_id = environment.id.clone();
            div()
                .debug_selector(move || {
                    format!("platform-environment-{row_key}-{name}-{environment_id}")
                })
                .child(div().truncate().text_xs().child(environment.label.clone()))
                .when_some(detail, |row, detail| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(detail),
                    )
                })
        };
        Popover::new(ElementId::from(id("platform-popover")))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(opened)
            .p_0()
            .appearance(false)
            .on_open_change(move |next, _, cx| {
                toggled.update(cx, |state, _| {
                    state.open = *next;
                    state.epoch += 1;
                    if !next {
                        state.trigger = false;
                        state.content = false;
                    }
                })
            })
            .trigger(PopTrigger::new(trigger))
            .content(move |_, _, cx| {
                let theme = Tokens::of(cx);
                let heading = if available {
                    if partial {
                        format!("{name} available on some")
                    } else {
                        format!("{name} available")
                    }
                } else {
                    format!("{name} not available")
                };
                let mut body = popup_shell(cx).p_3().child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(heading),
                );
                if shared {
                    if uniform
                        && !available
                        && let Some(reason) = shared_reason.clone()
                    {
                        body = body.child(
                            div()
                                .mt_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(reason),
                        );
                    }
                    if several {
                        let connected: Vec<&devices::RowEnvironment> = environments
                            .iter()
                            .filter(|environment| environment.added)
                            .collect();
                        let not_added: Vec<&devices::RowEnvironment> = environments
                            .iter()
                            .filter(|environment| !environment.added)
                            .collect();
                        let mut groups = v_flex().mt_2().gap_1p5().text_xs();
                        let group = |groups: gpui::Div, heading: &str, rows: Vec<gpui::Div>| {
                            if rows.is_empty() {
                                return groups;
                            }
                            groups
                                .child(
                                    div()
                                        .text_color(theme.muted_foreground)
                                        .child(heading.to_owned()),
                                )
                                .children(rows)
                        };
                        if uniform {
                            groups = group(
                                groups,
                                "Connected",
                                connected
                                    .into_iter()
                                    .map(|environment| {
                                        environment_row(&row_key, name, environment, None, cx)
                                    })
                                    .collect(),
                            );
                        } else {
                            groups = group(
                                groups,
                                "Available",
                                entries
                                    .iter()
                                    .filter(|(_, _, available, _)| *available)
                                    .filter_map(|(id, _, _, _)| {
                                        environments
                                            .iter()
                                            .find(|environment| &environment.id == id)
                                    })
                                    .map(|environment| {
                                        environment_row(&row_key, name, environment, None, cx)
                                    })
                                    .collect(),
                            );
                            groups = group(
                                groups,
                                "Not available",
                                entries
                                    .iter()
                                    .filter(|(_, _, available, _)| !*available)
                                    .filter_map(|(id, _, _, reason)| {
                                        environments
                                            .iter()
                                            .find(|environment| &environment.id == id)
                                            .map(|environment| (environment, reason.clone()))
                                    })
                                    .map(|(environment, reason)| {
                                        environment_row(&row_key, name, environment, reason, cx)
                                    })
                                    .collect(),
                            );
                        }
                        groups = group(
                            groups,
                            "Not added",
                            not_added
                                .into_iter()
                                .map(|environment| {
                                    environment_row(&row_key, name, environment, None, cx)
                                })
                                .collect(),
                        );
                        body = body.child(groups);
                    }
                } else if several {
                    let mut rows = v_flex().mt_2().gap_1().text_xs();
                    for (id, _, available, reason) in &entries {
                        if let Some(environment) = environments
                            .iter()
                            .find(|environment| &environment.id == id)
                        {
                            let detail = if *available {
                                None
                            } else {
                                Some(reason.clone().unwrap_or_else(|| tr("Not available")))
                            };
                            rows = rows.child(environment_row(
                                &row_key,
                                name,
                                environment,
                                detail,
                                cx,
                            ));
                        }
                    }
                    body = body.child(rows);
                } else if !available {
                    let reason = entries
                        .first()
                        .and_then(|(_, _, _, reason)| reason.clone())
                        .unwrap_or_else(|| tr("Not set up on this machine."));
                    body = body.child(
                        div()
                            .mt_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(reason),
                    );
                }
                let hover = content_hover.clone();
                body.id(content_id.clone())
                    .on_hover(move |entered, window, cx| {
                        platform_hover(&hover, *entered, false, window, cx)
                    })
                    .debug_selector(|| popover_debug.clone())
            })
            .into_any_element()
    }

    fn row_actions(
        &self,
        index: usize,
        row: &Row,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let view = cx.entity();
        let mut actions = Vec::new();
        let status_action = (row.environments.len() <= 1)
            .then(|| row.status.as_ref().and_then(|status| status.action.clone()))
            .flatten();
        if let Some(action) = status_action {
            let (label, payload) = match action {
                StatusAction::Refresh => ("Refresh", json!({})),
                StatusAction::Retry(id) => ("Retry", json!({"retryHostId": id})),
            };
            let enabled = self.versions.is_none();
            let view = view.clone();
            let environment = row
                .environments
                .first()
                .map(|environment| environment.id.clone())
                .unwrap_or_else(|| "primary".to_owned());
            actions.push(
                button(
                    ("settings-device-status-action", index),
                    Variant::Outline,
                    enabled,
                    cx,
                )
                .child(label)
                .when(enabled, |b| {
                    b.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.list_to(&environment, payload.clone(), None, cx)
                        })
                    })
                })
                .into_any_element(),
            );
        }
        if matches!(row.source, Source::Local) {
            return actions;
        }
        let enabled = !locked;
        let existing = row.source.clone();
        let edit = {
            let view = view.clone();
            button(
                ("settings-device-edit", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .child(tr("Edit"))
            .when(enabled, |b| {
                b.on_click(move |_, window, cx| {
                    let kind = match &existing {
                        Source::Eas(_) => AddKind::Eas,
                        Source::Simlock(_) => AddKind::Simlock,
                        _ => AddKind::Ssh,
                    };
                    let existing = existing.clone();
                    view.update(cx, |this, cx| {
                        this.open_editor(kind, Some(&existing), window, cx)
                    })
                })
            })
            .into_any_element()
        };
        actions.push(edit);
        let more = icon_button(
            ("settings-device-more", index),
            Variant::GhostMuted,
            enabled,
            cx,
        )
        .child(
            Icon::new(Icons::Ellipsis)
                .size(px(16.))
                .rotate(gpui::radians(std::f32::consts::FRAC_PI_2)),
        );
        if !enabled {
            actions.push(more.into_any_element());
            return actions;
        }
        let key = row.key.clone();
        let opened = view.clone();
        let row = row.clone();
        let content_view = view;
        actions.push(
            Popover::new(("settings-device-more-menu", index))
                .anchor(Anchor::TopRight)
                .offset(px(4.))
                .open(self.row_menu.as_deref() == Some(key.as_str()))
                .p_0()
                .appearance(false)
                .on_open_change(move |next, _, cx| {
                    let key = key.clone();
                    opened.update(cx, |this, cx| {
                        this.row_menu = next.then_some(key);
                        cx.notify();
                    })
                })
                .trigger(PopTrigger::new(more))
                .content(move |_, _, cx| {
                    let mut menu = popup_shell(cx).min_w(px(160.)).p_1();
                    if matches!(row.source, Source::Ssh(_)) {
                        let (view, row) = (content_view.clone(), row.clone());
                        menu = menu.child(
                            menu_item(
                                ("settings-device-test", index),
                                "Test connection",
                                false,
                                cx,
                            )
                            .on_click(move |_, _, cx| {
                                view.update(cx, |this, cx| this.test_row(&row, cx))
                            }),
                        );
                    }
                    let (view, row) = (content_view.clone(), row.clone());
                    menu.child(
                        menu_item(("settings-device-remove", index), "Remove", true, cx).on_click(
                            move |_, _, cx| view.update(cx, |this, cx| this.remove(&row, cx)),
                        ),
                    )
                })
                .into_any_element(),
        );
        actions
    }

    fn source_status_line(
        &self,
        row: &Row,
        environment: &devices::RowEnvironment,
        status: &devices::SourceStatus,
        several: bool,
        first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let warn = warning(&theme);
        let muted = theme.muted_foreground;
        let multiple = row.environments.len() > 1;
        let color = match status.tone {
            Tone::Pending => muted,
            Tone::Warning => warn,
            Tone::Error => theme.destructive,
        };
        let text = match status.tone {
            Tone::Error if !several => status
                .detail
                .clone()
                .unwrap_or_else(|| status.label.clone()),
            _ => status.label.clone(),
        };
        let mut line = h_flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .text_xs()
            .text_color(color);
        if status.tone == Tone::Pending {
            line = line.child(spinner(12., color));
        }
        if multiple {
            line = line.child(
                div()
                    .flex_shrink_0()
                    .child(format!("{}: ", environment.label)),
            );
        }
        line = line.child(div().min_w_0().child(text));
        let detail_popover =
            status.tone == Tone::Warning || (status.tone == Tone::Error && several);
        if detail_popover && let Some(detail) = status.detail.clone() {
            let row_key = row.key.clone();
            let environment_id = environment.id.clone();
            let id = |part| {
                SharedString::from(format!(
                    "settings-device-details-{part}-{row_key}-{environment_id}"
                ))
            };
            let open = window.use_keyed_state(ElementId::from(id("open")), cx, |_, _| false);
            let opened = *open.read(cx);
            let toggled = open.clone();
            let trigger_debug = format!("details-trigger-{row_key}-{environment_id}");
            let mut trigger = div().child(
                xs_button(id("trigger"), Variant::Ghost, true, cx)
                    .debug_selector(move || trigger_debug.clone())
                    .child(tr("Details")),
            );
            if first {
                let trigger_debug = row_key.clone();
                trigger =
                    trigger.debug_selector(move || format!("details-trigger-{trigger_debug}"));
            }
            let popover_debug = format!("details-popover-{row_key}-{environment_id}");
            let base_debug = first.then(|| format!("details-popover-{row_key}"));
            line = line.child(
                Popover::new(ElementId::from(id("popover")))
                    .anchor(Anchor::TopRight)
                    .offset(px(4.))
                    .open(opened)
                    .p_0()
                    .appearance(false)
                    .on_open_change(move |next, _, cx| toggled.update(cx, |open, _| *open = *next))
                    .trigger(PopTrigger::new(trigger))
                    .content(move |_, _, cx| {
                        let theme = Tokens::of(cx);
                        let mono = cx.theme().mono_font_family.clone();
                        let mut detail_body = div()
                            .max_w(px(320.))
                            .font_family(mono)
                            .text_xs()
                            .line_height(px(16.))
                            .text_color(theme.muted_foreground)
                            .child(detail.clone());
                        if let Some(base_debug) = base_debug.clone() {
                            detail_body = detail_body.debug_selector(move || base_debug.clone());
                        }
                        let popover_debug = popover_debug.clone();
                        div()
                            .debug_selector(move || popover_debug.clone())
                            .child(detail_body)
                    })
                    .into_any_element(),
            );
        }
        if multiple && let Some(action) = status.action.clone() {
            let (label, payload) = match action {
                StatusAction::Refresh => ("Refresh", json!({})),
                StatusAction::Retry(id) => ("Retry", json!({"retryHostId": id})),
            };
            let enabled = self.versions.is_none();
            let environment = environment.id.clone();
            let view = cx.entity();
            line = line.child(
                xs_button(
                    SharedString::from(format!(
                        "settings-device-status-action-{}-{}",
                        row.key, environment
                    )),
                    Variant::Outline,
                    enabled,
                    cx,
                )
                .child(label)
                .when(enabled, |button| {
                    button.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.list_to(&environment, payload.clone(), None, cx)
                        })
                    })
                }),
            );
        }
        line.into_any_element()
    }

    fn source_row(
        &self,
        index: usize,
        row: &Row,
        locked: bool,
        several: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let (muted, border) = (theme.muted_foreground, theme.border);
        let badge = row.kind.map(|kind| {
            div()
                .flex_shrink_0()
                .rounded(px(4.))
                .border_1()
                .border_color(border)
                .px(px(4.))
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(muted)
                .child(kind.to_uppercase())
        });
        let statuses: Vec<AnyElement> = row
            .environments
            .iter()
            .enumerate()
            .filter_map(|(index, environment)| {
                environment.status.as_ref().map(|status| {
                    self.source_status_line(
                        row,
                        environment,
                        status,
                        several,
                        index == 0,
                        window,
                        cx,
                    )
                })
            })
            .collect();
        let icons = self.platform_icons(row, window, cx);
        h_flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(row.title.clone()),
                            )
                            .children(badge),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(row.description.clone()),
                    )
                    .children(statuses),
            )
            .child(h_flex().items_center().gap_1().children(icons))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .children(self.row_actions(index, row, locked, cx)),
            )
            .into_any_element()
    }

    fn notice_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.notice.as_ref()?;
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let tone = if notice.error {
            theme.destructive
        } else {
            theme.foreground
        };
        Some(
            h_flex()
                .items_start()
                .gap_3()
                .rounded(px(8.))
                .border_1()
                .border_color(if notice.error {
                    theme.destructive.opacity(0.5)
                } else {
                    theme.border
                })
                .px_3()
                .py_2()
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tone)
                                .child(notice.title.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(notice.description.clone()),
                        ),
                )
                .child(
                    icon_button(
                        "settings-device-notice-close",
                        Variant::GhostMuted,
                        true,
                        cx,
                    )
                    .on_click(move |_, _, cx| view.update(cx, |this, cx| this.dismiss_notice(cx)))
                    .child(Icon::new(Icons::X).size(px(14.))),
                )
                .into_any_element(),
        )
    }

    fn sources_section(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.sync_device_states(cx);
        let selected = self.selected_environments(cx);
        let default_config = DeviceConfig::default();
        let environments: Vec<devices::EnvironmentDevice<'_>> = selected
            .iter()
            .map(|environment| {
                let can_read = Self::can_read_device_state(environment);
                let config = if environment.id == "primary" {
                    &self.config
                } else if can_read {
                    self.environment_configs
                        .get(&environment.id)
                        .unwrap_or(&default_config)
                } else {
                    &default_config
                };
                let state = if !can_read {
                    None
                } else if environment.id == "primary" {
                    self.device_states
                        .get(&environment.id)
                        .or(self.state.as_ref())
                } else {
                    self.device_states.get(&environment.id)
                };
                devices::EnvironmentDevice {
                    id: &environment.id,
                    label: &environment.label,
                    config,
                    state,
                    active: config.enable_device_support,
                }
            })
            .collect();
        let rows = devices::rows_for_environments(&environments);
        let locked = devices::sources_disabled(ctx.in_project, self.hosts_busy(), ctx.connected);
        let several = self.scope.read(cx).data().environments.len() > 1;
        let cards: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.source_row(index, row, locked, several, window, cx))
            .collect();
        let header = h_flex()
            .min_h(px(28.))
            .items_center()
            .justify_between()
            .px_4()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Device sources")),
            )
            .child(self.add_source(locked, cx));
        v_flex()
            .gap(px(10.))
            .child(header)
            .child(group(cards, cx))
            .children(selected.iter().filter_map(|environment| {
                let error = self.state_errors.get(&environment.id)?;
                Some(
                    div()
                        .px_4()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(format!("{}: {error}", environment.label)),
                )
            }))
            .children(self.notice_row(cx))
    }

    /// `DeviceHostUpdates` (DeviceHostUpdates.tsx): local host install/start/failure cards.
    fn host_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = Tokens::of(cx);
        let supports_retry = self
            .state
            .as_ref()
            .is_some_and(|state| state.supports_host_retry);
        let retrying = self.retrying.clone();
        devices::host_cards(self.state.as_ref())
            .into_iter()
            .map(|card| {
                let failed = card.failed;
                let retry_id = format!("device-host-retry-{}", card.id);
                let retry = (failed && supports_retry).then(|| {
                    let pending = retrying.as_deref() == Some(card.id.as_str());
                    let view = cx.entity();
                    let host = card.id.clone();
                    button(
                        SharedString::from(retry_id.clone()),
                        Variant::Outline,
                        retrying.is_none(),
                        cx,
                    )
                    .child(if pending { tr("Retrying…") } else { tr("Retry") })
                    .when(retrying.is_none(), |button| {
                        button.on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| this.retry_host(host.clone(), cx))
                        })
                    })
                    .debug_selector(|| retry_id.clone())
                });
                let mut column = v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(card.label.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .line_height(px(16.))
                            .text_color(theme.muted_foreground)
                            .child(card.detail.clone()),
                    );
                if failed {
                    column = column.child(
                        div()
                            .mt_1()
                            .text_xs()
                            .line_height(px(16.))
                            .text_color(theme.muted_foreground)
                            .child(
                                tr("Check the host connection and network access, then retry. Your device settings are saved."),
                            ),
                    );
                }
                h_flex()
                    .items_start()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border.opacity(0.6))
                    .px_3()
                    .py_2()
                    .debug_selector(|| format!("device-host-card-{}", card.id))
                    .child(column)
                    .children(retry)
                    .into_any_element()
            })
            .collect()
    }

    /// The host editor over a backdrop, built by the settings dialog next to its own overlays.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let label = self.ctx(cx).label;
        let view = cx.entity();
        let sources = self.secret_sources.clone();
        let requests = self
            .editor
            .as_mut()?
            .ensure_simlock_fields(&sources, window, cx);
        self.send_identity_requests(requests, cx);
        let editor = self.editor.as_mut()?;
        Some(editor.view(&label, &view, window, cx))
    }
}

/// What the version popover shows, taken when the panel renders.
struct VersionsView {
    tool: Tool,
    version: Option<devices::ToolVersion>,
    known: bool,
    can_update: bool,
    can_inspect: bool,
    pending: Option<Versions>,
    error: Option<String>,
    enabled: bool,
}

fn versions_body(snapshot: &VersionsView, view: &Entity<DevicesPanel>, cx: &App) -> gpui::Div {
    let theme = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let tool = snapshot.tool;
    let mut body = v_flex().w(px(320.)).max_w_full().p_4().child(
        div()
            .text_sm()
            .line_height(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(tool.name()),
    );
    match (&snapshot.version, snapshot.known) {
        (Some(version), true) => {
            let value = |text: String| {
                div()
                    .text_xs()
                    .font_family(mono.clone())
                    .text_right()
                    .child(text)
            };
            let label = |text: &'static str| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(text)
            };
            let installed = if version.installed.is_empty() {
                "None".to_owned()
            } else {
                version
                    .installed
                    .iter()
                    .map(|v| format!("v{v}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let running = version
                .running
                .as_ref()
                .map_or_else(|| tr("Not running"), |v| format!("v{v}"));
            body = body.child(
                div()
                    .mt_4()
                    .grid()
                    .grid_cols(2)
                    .gap_x_6()
                    .gap_y_1()
                    .child(label("Running"))
                    .child(value(running))
                    .child(label("Required"))
                    .child(value(format!("v{}", version.required)))
                    .child(label("Installed"))
                    .child(value(installed)),
            );
        }
        _ => {
            body = body.child(
                div()
                    .mt_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("Versions have not been checked.")),
            );
        }
    }
    body = body.child(
        div()
            .mt_4()
            .pt_3()
            .border_t_1()
            .border_color(theme.border.opacity(0.5))
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(tr("Tools update automatically on this host when needed.")),
    );
    if let Some(error) = &snapshot.error {
        body = body.child(
            div()
                .mt_2()
                .text_xs()
                .text_color(theme.destructive)
                .child(error.clone()),
        );
    }
    let update = snapshot.can_update
        && snapshot
            .version
            .as_ref()
            .is_some_and(devices::ToolVersion::needs_update);
    if update || snapshot.can_inspect {
        let mut actions = h_flex().mt_3().flex_wrap().gap_2();
        if update && let Some(version) = &snapshot.version {
            let updating = snapshot.pending == Some(Versions::Update(tool));
            let label = if updating {
                "Updating\u{2026}".to_owned()
            } else {
                format!("Update to v{}", version.required)
            };
            let view = view.clone();
            actions = actions.child(
                button(
                    ("settings-device-update", tool as usize),
                    Variant::Primary,
                    snapshot.enabled,
                    cx,
                )
                .child(label)
                .when(snapshot.enabled, |b| {
                    b.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.update_tool(tool, cx))
                    })
                }),
            );
        }
        if snapshot.can_inspect {
            let checking = snapshot.pending == Some(Versions::Inspect);
            let view = view.clone();
            actions = actions.child(
                button(
                    ("settings-device-check", tool as usize),
                    Variant::Outline,
                    snapshot.enabled,
                    cx,
                )
                .child(if checking {
                    tr("Checking…")
                } else {
                    tr("Check versions")
                })
                .when(snapshot.enabled, |b| {
                    b.on_click(move |_, _, cx| view.update(cx, |this, cx| this.check_versions(cx)))
                }),
            );
        }
        body = body.child(actions);
    }
    body
}

impl Render for DevicesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ctx = self.ctx(cx);
        let card = self.devices_card(&ctx, window, cx);
        let updates = self.host_cards(cx);
        v_flex()
            .w_full()
            .gap_8()
            .child(section(
                tr("Devices"),
                v_flex().gap_2().child(card).children(updates),
            ))
            .child(self.sources_section(&ctx, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement, SessionGrants};
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData, ScopeSearch};
    use crate::status::CallEvent;
    use gpui::Modifiers;

    fn environment(id: &str, label: &str, read: bool) -> Environment {
        Environment {
            id: id.to_owned(),
            label: label.to_owned(),
            address: format!("{id}.example:3773"),
            display_url: format!("https://{id}.example:3773"),
            machine: MachineKind::Desktop,
            connected: true,
            writable: id == "primary",
            permission: if read {
                PermissionState::Known(SessionGrants::from_permissions(vec![
                    ScopeRequirement::OrchestrationRead.as_str().to_owned(),
                    ScopeRequirement::SettingsWrite.as_str().to_owned(),
                ]))
            } else {
                PermissionState::Unknown
            },
        }
    }

    fn scope_data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn config(value: Value) -> DeviceConfig {
        DeviceConfig::from_settings(&value)
    }

    struct Host {
        panel: Entity<DevicesPanel>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div().child(self.panel.clone()).children(overlay)
        }
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn open_panel(
        cx: &mut gpui::TestAppContext,
        config: DeviceConfig,
        state: Option<DeviceState>,
        environments: Vec<Environment>,
    ) -> (
        Entity<DevicesPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(scope_data(environments), cx);
                bar.set_search_for_test(ScopeSearch::default().select_environment("primary"), cx);
                bar
            });
            let panel = cx.new(|cx| {
                let mut panel = DevicesPanel::new(actions.clone(), scope, cx);
                panel.set_data(config, devices::ProjectIds::new(), Vec::new(), cx);
                panel.state = state;
                panel
            });
            Host { panel }
        });
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        draw(&mut cx);
        (panel, calls, cx)
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn host_state(status: &str, detail: Option<&str>) -> DeviceState {
        let mut status_value = json!({"status": status});
        if let Some(detail) = detail {
            status_value["detail"] = json!(detail);
        }
        DeviceState::parse(&json!({
            "supportsHostRetry": true,
            "supportsSimlockHosts": true,
            "hostStatus": "ready",
            "hostStatuses": {"local": status_value},
            "hosts": [{
                "id": "local",
                "kind": "local",
                "label": "This machine",
                "platforms": [
                    {"platform": "ios", "available": false, "reason": "Xcode is missing"},
                    {"platform": "android", "available": true}
                ]
            }]
        }))
    }

    #[gpui::test]
    fn local_host_cards_retry_the_selected_host(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            config(json!({"enableDeviceSupport": true})),
            Some(host_state("failed", Some("npm is missing"))),
            vec![environment("primary", "Primary", true)],
        );
        assert!(cx.debug_bounds("device-host-card-local").is_some());
        click(cx, "device-host-retry-local");
        let (token, payload) = super::super::test_support::expect_call(&calls, Call::DeviceList);
        assert_eq!(payload, json!({"retryHostId": "local"}));
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).retrying.clone()),
            Some("local".to_owned())
        );

        let ready = DeviceState::parse(&json!({
            "supportsHostRetry": true,
            "hostStatus": "ready",
            "hostStatuses": {"local": {"status": "ready"}},
            "hosts": [{"id": "local", "kind": "local", "label": "This machine", "platforms": []}]
        }));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(ready_value(&ready)), cx)
            })
        });
        draw(cx);
        assert_eq!(cx.update(|_, cx| panel.read(cx).retrying.clone()), None);
        assert!(cx.debug_bounds("device-host-card-local").is_none());
    }

    fn ready_value(state: &DeviceState) -> Value {
        let mut value = json!({
            "supportsHostRetry": state.supports_host_retry,
            "hostStatus": "ready",
            "hostStatuses": {
                "local": {"status": "ready"}
            },
            "hosts": [{
                "id": "local",
                "kind": "local",
                "label": "This machine",
                "platforms": []
            }]
        });
        if !state.supports_host_retry {
            value["supportsHostRetry"] = json!(false);
        }
        value
    }

    #[gpui::test]
    fn platform_popovers_open_on_hover_for_their_own_host(cx: &mut gpui::TestAppContext) {
        let (_panel, _calls, ref mut cx) = open_panel(
            cx,
            config(json!({"enableDeviceSupport": true})),
            Some(host_state("ready", None)),
            vec![environment("primary", "Primary", true)],
        );
        assert!(cx.debug_bounds("platform-trigger-local-iOS").is_some());
        assert!(cx.debug_bounds("platform-trigger-local-Android").is_some());
        let point = cx
            .debug_bounds("platform-trigger-local-iOS")
            .unwrap()
            .center();
        cx.simulate_mouse_move(point, None, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
        assert!(cx.debug_bounds("platform-popover-local-iOS").is_some());
    }

    #[gpui::test]
    fn details_popovers_cover_warnings_and_multi_environment_errors(cx: &mut gpui::TestAppContext) {
        let warning = DeviceState::parse(&json!({
            "hostStatus": "ready",
            "hostStatuses": {"local": {
                "status": "ready",
                "androidDiscoveryIncomplete": true,
                "detail": "adb timed out"
            }},
            "hosts": [{
                "id": "local", "kind": "local", "label": "This machine",
                "platforms": []
            }]
        }));
        let (_panel, _calls, ref mut cx) = open_panel(
            cx,
            config(json!({"enableDeviceSupport": true})),
            Some(warning),
            vec![environment("primary", "Primary", true)],
        );
        assert!(cx.debug_bounds("details-trigger-local").is_some());
        click(cx, "details-trigger-local");
        assert!(cx.debug_bounds("details-popover-local").is_some());
    }

    #[gpui::test]
    fn error_details_popover_opens_when_several_environments_are_in_scope(
        cx: &mut gpui::TestAppContext,
    ) {
        let failed = DeviceState::parse(&json!({
            "hostStatus": "ready",
            "hostStatuses": {"local": {"status": "failed", "detail": "connection refused"}},
            "hosts": [{
                "id": "local", "kind": "local", "label": "This machine", "platforms": []
            }]
        }));
        let (_panel, _calls, ref mut cx) = open_panel(
            cx,
            config(json!({"enableDeviceSupport": true})),
            Some(failed),
            vec![
                environment("primary", "Primary", true),
                environment("linked", "Linked", true),
            ],
        );
        assert!(cx.debug_bounds("details-trigger-local").is_some());
        click(cx, "details-trigger-local");
        assert!(cx.debug_bounds("details-popover-local").is_some());
    }

    #[gpui::test]
    fn simlock_tokens_are_per_environment_and_identity_checks_are_write_only(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut host = devices::new_simlock_host("s".to_owned());
        host.gateway_url = "https://gateway.example.test:4700".to_owned();
        host.agent_token = json!("primary-token");
        let mut other = devices::new_simlock_host("other".to_owned());
        other.agent_token = json!("other-token");
        let primary_config = config(json!({
            "enableDeviceSupport": true,
            "simlockDeviceHostsEnabled": true,
            "simlockDeviceHosts": [{
                "kind": "simlock", "id": "s", "label": "Simlock",
                "gatewayUrl": "https://gateway.example.test:4700",
                "agentToken": "primary-token", "maxLeases": 2, "maxLeaseMinutes": 60
            }, {
                "kind": "simlock", "id": "other", "label": "Other",
                "gatewayUrl": "https://other.example.test:4700",
                "agentToken": "other-token", "maxLeases": 1, "maxLeaseMinutes": 30
            }]
        }));
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            primary_config,
            Some(host_state("ready", None)),
            vec![
                environment("primary", "Primary", true),
                environment("linked", "Linked", true),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        let mut linked_other = other.clone();
        linked_other.agent_token = json!("linked-other-token");
        let mut linked_host = host.clone();
        linked_host.agent_token = json!("linked-token");
        let linked_config = DeviceConfig {
            simlock_device_hosts: vec![linked_host, linked_other],
            ..DeviceConfig::default()
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .environment_configs
                    .insert("linked".to_owned(), linked_config);
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
                cx.notify();
            });
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_editor(
                    AddKind::Simlock,
                    Some(&Source::Simlock(host.clone())),
                    window,
                    cx,
                )
            })
        });
        draw(cx);
        let fields = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let editor = panel.editor.as_ref().unwrap();
            editor.simlock_field_labels()
        });
        assert_eq!(
            fields,
            vec![
                ("primary".to_owned(), "Primary".to_owned()),
                ("linked".to_owned(), "Linked".to_owned()),
            ]
        );

        let (primary_identity_token, primary_identity) =
            super::super::test_support::expect_call(&calls, Call::DeviceSimlockIdentity);
        let (_, linked_identity) =
            super::super::test_support::expect_call(&linked_calls, Call::DeviceSimlockIdentity);
        assert_eq!(primary_identity["hostId"], json!("s"));
        assert!(primary_identity.get("agentToken").is_none());
        assert_eq!(linked_identity["hostId"], json!("s"));
        assert!(linked_identity.get("agentToken").is_none());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    primary_identity_token,
                    CallEvent::Done(json!({
                        "gatewayUrl": "https://gateway.example.test:4700",
                        "signedInAs": "agent",
                        "tokenSource": "env"
                    })),
                    cx,
                )
            })
        });
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .editor
                .as_ref()
                .unwrap()
                .identity_status("primary")
                .unwrap()
                .label()),
            Some("Using this machine's agent-device token (agent).".to_owned())
        );

        let linked_field = cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel
                .editor
                .as_ref()
                .unwrap()
                .simlock_field("linked")
                .unwrap()
        });
        cx.update(|window, cx| {
            linked_field.update(cx, |field, cx| {
                field.set_typed("linked-replacement", window, cx)
            });
            panel.update(cx, |panel, cx| {
                panel.simlock_token_event("linked", &linked_field, cx)
            });
        });
        let (_, identity) =
            super::super::test_support::expect_call(&linked_calls, Call::DeviceSimlockIdentity);
        assert_eq!(identity["agentToken"], json!("linked-replacement"));

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.save_editor(cx)));
        let (primary_token, primary_patch) =
            super::super::test_support::expect_call(&calls, Call::UpdateSettings);
        let (linked_token, linked_patch) =
            super::super::test_support::expect_call(&linked_calls, Call::UpdateSettings);
        let primary_hosts = primary_patch["patch"]["simlockDeviceHosts"]
            .as_array()
            .unwrap();
        assert_eq!(primary_hosts[0]["agentToken"], json!("primary-token"));
        assert_eq!(primary_hosts[1]["agentToken"], json!("other-token"));
        let linked_hosts = linked_patch["patch"]["simlockDeviceHosts"]
            .as_array()
            .unwrap();
        assert_eq!(linked_hosts[0]["agentToken"], json!("linked-replacement"));
        assert_eq!(linked_hosts[1]["agentToken"], json!("linked-other-token"));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(primary_token, CallEvent::Done(json!({})), cx);
                panel.on_call(linked_token, CallEvent::Done(json!({})), cx);
                assert_eq!(
                    panel.environment_configs["linked"].simlock_device_hosts[0].agent_token,
                    crate::secret_source::stored_literal()
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).editor.is_none()));
    }

    #[gpui::test]
    fn simlock_editor_loads_linked_environment_configs(cx: &mut gpui::TestAppContext) {
        let mut host = devices::new_simlock_host("s".to_owned());
        host.gateway_url = "https://gateway.example.test:4700".to_owned();
        let primary_config = config(json!({
            "enableDeviceSupport": true,
            "simlockDeviceHostsEnabled": true,
            "simlockDeviceHosts": [{
                "kind": "simlock", "id": "s", "label": "Simlock",
                "gatewayUrl": "https://gateway.example.test:4700",
                "agentToken": "primary-token", "maxLeases": 2, "maxLeaseMinutes": 60
            }]
        }));
        let (panel, _calls, ref mut cx) = open_panel(
            cx,
            primary_config,
            Some(host_state("ready", None)),
            vec![
                environment("primary", "Primary", true),
                environment("linked", "Linked", true),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
                cx.notify();
            });
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_editor(
                    AddKind::Simlock,
                    Some(&Source::Simlock(host.clone())),
                    window,
                    cx,
                )
            })
        });
        let (token, _) = super::super::test_support::expect_call(&linked_calls, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"settings": {
                        "simlockDeviceHosts": [{
                            "kind": "simlock", "id": "s", "label": "Simlock",
                            "gatewayUrl": "https://gateway.example.test:4700",
                            "agentToken": "linked-token", "maxLeases": 2, "maxLeaseMinutes": 60
                        }]
                    }})),
                    cx,
                )
            })
        });
        draw(cx);
        let labels = cx.update(|_, cx| {
            panel
                .read(cx)
                .editor
                .as_ref()
                .unwrap()
                .simlock_field_labels()
        });
        assert_eq!(
            labels,
            vec![
                ("primary".to_owned(), "Primary".to_owned()),
                ("linked".to_owned(), "Linked".to_owned()),
            ]
        );
    }

    fn activate(
        cx: &mut gpui::VisualTestContext,
        panel: &Entity<DevicesPanel>,
        search: ScopeSearch,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .scope
                    .update(cx, |scope, cx| scope.set_search_for_test(search, cx));
                panel.set_active(true, cx);
            });
        });
        draw(cx);
    }

    fn device_state_value(platforms: Value, status: Value) -> Value {
        json!({
            "supportsHostRetry": true,
            "supportsSimlockHosts": true,
            "hostStatus": "ready",
            "hostStatuses": {"local": status},
            "hosts": [{
                "id": "local",
                "kind": "local",
                "label": "This machine",
                "platforms": platforms,
            }]
        })
    }

    #[gpui::test]
    fn linked_platform_popovers_and_details_use_their_own_state(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            config(json!({"enableDeviceSupport": true})),
            Some(host_state("ready", None)),
            vec![
                environment("primary", "Primary", true),
                environment("linked", "Linked", true),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
                cx.notify();
            });
        });
        activate(cx, &panel, ScopeSearch::default());

        let (primary_token, primary_call) =
            super::super::test_support::expect_call(&calls, Call::SubscribeDeviceState);
        assert_eq!(primary_call, json!({}));
        let (linked_token, linked_call) =
            super::super::test_support::expect_call(&linked_calls, Call::SubscribeDeviceState);
        assert_eq!(linked_call, json!({}));
        let (linked_config_token, _) =
            super::super::test_support::expect_call(&linked_calls, Call::GetConfig);

        let primary_value = device_state_value(
            json!([
                {"platform": "ios", "available": true},
                {"platform": "android", "available": false, "reason": "No SDK"}
            ]),
            json!({"status": "failed", "detail": "primary down"}),
        );
        let linked_value = device_state_value(
            json!([
                {"platform": "ios", "available": false, "reason": "No Xcode"},
                {"platform": "android", "available": true}
            ]),
            json!({"status": "failed", "detail": "linked down"}),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    linked_config_token,
                    CallEvent::Done(json!({"settings": {"enableDeviceSupport": true}})),
                    cx,
                );
                panel.on_call(primary_token, CallEvent::Progress(primary_value), cx);
                panel.on_call(linked_token, CallEvent::Progress(linked_value), cx);
                panel.set_data(
                    config(json!({"enableDeviceSupport": true, "enableAgentDeviceAccess": true})),
                    devices::ProjectIds::new(),
                    Vec::new(),
                    cx,
                );
            });
        });
        draw(cx);

        let states = cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(panel.config.enable_agent_device_access);
            (
                panel.device_states["primary"].clone(),
                panel.device_states["linked"].clone(),
            )
        });
        assert!(states.0.local().unwrap().platforms[0].available);
        assert!(!states.1.local().unwrap().platforms[0].available);
        assert_eq!(
            states.1.local().unwrap().platforms[0].reason.as_deref(),
            Some("No Xcode")
        );

        assert!(cx.debug_bounds("platform-trigger-local-iOS").is_some());
        let point = cx
            .debug_bounds("platform-trigger-local-iOS")
            .unwrap()
            .center();
        cx.simulate_mouse_move(point, None, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
        assert!(cx.debug_bounds("platform-popover-local-iOS").is_some());
        assert!(
            cx.debug_bounds("platform-environment-local-iOS-primary")
                .is_some()
        );
        assert!(
            cx.debug_bounds("platform-environment-local-iOS-linked")
                .is_some()
        );

        click(cx, "details-trigger-local-primary");
        assert!(cx.debug_bounds("details-popover-local-primary").is_some());
        let viewport = cx.update(|window, _| window.viewport_size());
        cx.simulate_click(
            gpui::point(viewport.width - px(20.), viewport.height - px(20.)),
            Modifiers::default(),
        );
        draw(cx);
        assert!(cx.debug_bounds("details-popover-local-primary").is_none());
        click(cx, "details-trigger-local-linked");
        assert!(cx.debug_bounds("details-popover-local-linked").is_some());
    }

    #[gpui::test]
    fn device_state_subscriptions_drop_stale_responses_and_follow_scope(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            config(json!({"enableDeviceSupport": true})),
            Some(host_state("ready", None)),
            vec![
                environment("primary", "Primary", true),
                environment("linked", "Linked", true),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
                cx.notify();
            });
        });
        activate(cx, &panel, ScopeSearch::default());
        let (primary_token, _) =
            super::super::test_support::expect_call(&calls, Call::SubscribeDeviceState);
        let (linked_token, _) =
            super::super::test_support::expect_call(&linked_calls, Call::SubscribeDeviceState);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    primary_token,
                    CallEvent::Progress(json!({
                        "hostStatus": "ready",
                        "hostStatuses": {"local": {"status": "ready"}},
                        "hosts": [{"id": "local", "kind": "local", "label": "Primary",
                            "platforms": [{"platform": "ios", "available": true}]}]
                    })),
                    cx,
                );
                panel.on_call(
                    linked_token,
                    CallEvent::Progress(json!({
                        "hostStatus": "ready",
                        "hostStatuses": {"local": {"status": "ready"}},
                        "hosts": [{"id": "local", "kind": "local", "label": "Linked",
                            "platforms": [{"platform": "android", "available": true}]}]
                    })),
                    cx,
                );
            });
        });
        draw(cx);

        // Selecting one environment ends the other's stream; its late snapshot is ignored.
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_search_for_test(
                        ScopeSearch::default().select_environment("linked"),
                        cx,
                    )
                });
            });
        });
        draw(cx);
        match calls.try_recv().unwrap() {
            Action::EndCall { token } => assert_eq!(token, primary_token),
            other => panic!("expected EndCall, got {other:?}"),
        }
        assert!(cx.update(|_, cx| !panel.read(cx).device_states.contains_key("primary")));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    primary_token,
                    CallEvent::Progress(json!({
                        "hostStatus": "ready",
                        "hostStatuses": {"local": {"status": "ready"}},
                        "hosts": [{"id": "local", "kind": "local", "label": "Primary",
                            "platforms": [{"platform": "android", "available": true}]}]
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| !panel.read(cx).device_states.contains_key("primary")));

        // Back in scope, a fresh subscription replaces the cancelled token.
        activate(cx, &panel, ScopeSearch::default());
        let (fresh_token, _) =
            super::super::test_support::expect_call(&calls, Call::SubscribeDeviceState);
        assert_ne!(fresh_token, primary_token);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    fresh_token,
                    CallEvent::Progress(json!({
                        "hostStatus": "ready",
                        "hostStatuses": {"local": {"status": "ready"}},
                        "hosts": [{"id": "local", "kind": "local", "label": "Primary",
                            "platforms": [{"platform": "ios", "available": true}]}]
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).device_states.contains_key("primary")));
    }

    #[gpui::test]
    fn offline_and_unreadable_environments_do_not_subscribe(cx: &mut gpui::TestAppContext) {
        let mut offline = environment("linked", "Linked", true);
        offline.connected = false;
        let mut denied = environment("denied", "Denied", false);
        denied.writable = false;
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            config(json!({"enableDeviceSupport": true})),
            Some(host_state("ready", None)),
            vec![environment("primary", "Primary", true), offline, denied],
        );
        let (offline_actions, offline_calls) = async_channel::unbounded();
        let (denied_actions, denied_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), offline_actions);
                panel
                    .test_senders
                    .insert("denied".to_owned(), denied_actions);
                cx.notify();
            });
        });
        activate(cx, &panel, ScopeSearch::default());
        let (_, _) = super::super::test_support::expect_call(&calls, Call::SubscribeDeviceState);
        assert!(offline_calls.try_recv().is_err());
        assert!(denied_calls.try_recv().is_err());
    }
}
