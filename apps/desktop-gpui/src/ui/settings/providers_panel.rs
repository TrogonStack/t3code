//! The Providers tab's instance list and scoped editor for setup, runtime, and model settings.

use super::add_to_machine::Notice;
use super::components::{
    card, flat_group, row, row_with_preview, section, section_with_action, switch,
};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{
    Variant, button, dialog_of, field, icon_button, labeled, note, problem, spinner, xs_button,
};
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::scope_pickers::ScopeBar;
use super::secret_field::{Check, SecretEvent, SecretField, sm_field};
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::providers::{
    Advisory, Catalog, InstanceRow, ManagedInstanceLocks, ManagedPolicy, UpdateAction,
};
use crate::secret_source::SecretSource;
use crate::settings_labs::{Scope, ScopeSearch, resolve};
use crate::settings_providers::{self as model, Content, Variable};
use crate::settings_secrets::Config;
use crate::status::CallEvent;
use gpui::{Anchor, ClipboardItem, EventEmitter, Subscription};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::popover::Popover;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

mod accent;
mod add_provider;
mod codex_account;
mod extras;
mod models;
mod sessions;
mod setup;

const LIST_WIDTH: f32 = 272.;
const SPLIT_WIDTH: f32 = 768.;
const SENSITIVE_NOTE: &str =
    "Sensitive values are stored separately and never returned to the app.";
const REDACTED_NOTE: &str = " Enter a new value to rename a saved one or make it plain text.";

struct Row {
    id: u64,
    name: Entity<InputState>,
    field: Entity<SecretField>,
    /// The row as last loaded or stored: edits are measured against it.
    base: Variable,
    _subscriptions: Vec<Subscription>,
}

struct VariableCheck {
    row: u64,
    provider: String,
    reference: String,
}

/// A driver's dedicated Setup environment field, kept out of the generic Variables list.
struct SetupField {
    spec: model::EnvironmentField,
    field: Entity<SecretField>,
    _subscription: Subscription,
}

use add_provider::AddDialog;

/// A removal or reset the confirmation asks about.
#[derive(Clone)]
enum ConfirmAction {
    Instance {
        reset: bool,
    },
    RemoveRuntime {
        environment: String,
        instance_id: String,
    },
    SignOut {
        environment: String,
        instance_id: String,
    },
    DeleteNativeSession {
        environment: String,
        instance_id: String,
        project_id: String,
        session_id: String,
        title: String,
    },
    DisableAcpProvider {
        environment: String,
        instance_id: String,
        project_id: String,
        provider_id: String,
    },
}

struct Confirm {
    id: String,
    action: ConfirmAction,
}

/// What the scope bar says about the environment the tab manages.
struct Ctx {
    environment: String,
    connected: bool,
    editable: bool,
    in_project: bool,
    catalog_available: bool,
    label: String,
}

struct PendingProviderUpdate {
    environment: String,
    instance_id: String,
    batched: bool,
}

struct PendingUrlAuth {
    instance_id: String,
    url: url::Url,
}

/// One linked environment's provider catalog and server settings. The primary environment keeps
/// its existing fields; linked environments are loaded through their own connection.
#[derive(Clone)]
struct LinkedProviders {
    config: Config,
    instances: Vec<InstanceRow>,
    secret_sources: Vec<SecretSource>,
    last_settled_write: u64,
    needs_reconcile: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ScopeKey {
    environment: String,
    permission: PermissionState,
    connected: bool,
    in_project: bool,
}

#[derive(Clone)]
struct LinkedRead {
    environment: String,
    scope: ScopeKey,
}

#[derive(Clone)]
struct LinkedWrite {
    environment: String,
    previous: Value,
    scope: ScopeKey,
    failure_title: &'static str,
}

/// A provider instance a targeted request opened the tab on, e.g. the sidebar's launcher. The
/// instance is looked up on the named environment rather than through the list's normal current
/// selection, so a missing instance gets the same dedicated note it would get anywhere else.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ProviderSetupTarget {
    environment: String,
    instance_id: String,
}

pub struct ProvidersPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    wide: bool,
    split: bool,
    refreshing: Option<u64>,
    settings: Value,
    instances: Vec<InstanceRow>,
    sources: Vec<SecretSource>,
    project_provider_overrides: bool,
    secret_check_supported: bool,
    /// The newest server snapshot, applied once the in-flight writes settle.
    deferred: Option<(Config, Vec<InstanceRow>, Vec<SecretSource>)>,
    selected: Option<String>,
    /// Settings writes in flight, with the settings to fall back to.
    pending: HashMap<u64, Value>,
    /// Provider updates in flight, by token, with the instance each updates.
    updates: HashMap<u64, PendingProviderUpdate>,
    /// Whether the header's "Update all" is still waiting on its updates.
    update_all: bool,
    update_all_scope: Option<ScopeKey>,
    /// Failures collected while "Update all" runs, for its summary toast.
    update_all_failures: Vec<String>,
    update_all_total: usize,
    /// ACP browser-auth consent in flight, by token, with the instance it authenticates.
    auths: HashMap<u64, PendingUrlAuth>,
    /// Secret checks in flight, with the row that asked.
    checks: HashMap<u64, VariableCheck>,
    next_token: u64,
    next_row: u64,
    rows: Vec<Row>,
    rows_for: Option<String>,
    /// The variables last stored; an echo of them leaves the rows alone.
    last: Vec<Variable>,
    reseed: bool,
    display_name: Entity<InputState>,
    accent: Entity<accent::AccentPicker>,
    dialog: Option<AddDialog>,
    confirm: Option<Confirm>,
    add_label: Entity<InputState>,
    add_id: Entity<InputState>,
    /// The create call in flight, with the instance it adds.
    creating: Option<(u64, String)>,
    /// A provider instance a targeted request opened the tab on.
    setup_target: Option<ProviderSetupTarget>,
    /// The Runtime inputs of the selected instance, by field key.
    runtime: Vec<(&'static str, Entity<InputState>)>,
    /// The literal command arguments of a local ACP Registry instance, by position.
    runtime_args: Vec<Entity<InputState>>,
    /// The (environment, instance id) the `runtime_args` inputs were built for.
    runtime_args_scope: Option<(String, String)>,
    /// The stored arguments as last rendered; a mismatch rebuilds the inputs.
    last_args: Vec<String>,
    /// Subscriptions of the argument inputs.
    _runtime_args_subscriptions: Vec<Subscription>,
    /// `SettingsSecretValue` Runtime inputs, by field key.
    runtime_secrets: Vec<(&'static str, Entity<SecretField>)>,
    runtime_rejected: Option<&'static str>,
    runtime_menu: Option<&'static str>,
    /// Dedicated environment fields of the selected instance.
    setup_fields: Vec<SetupField>,
    /// Checks for runtime and setup secret references.
    config_checks: HashMap<u64, (&'static str, bool)>,
    managed_policy: Option<ManagedPolicy>,
    /// Linked environments' `server.getConfig` snapshots, keyed by environment id.
    linked: HashMap<String, LinkedProviders>,
    /// Every environment's project groups, keyed by the scope's environment id.
    projects: HashMap<String, Vec<crate::projects::ProjectEntry>>,
    /// ACP native sessions and configurable agent providers for the visible instance.
    sessions: sessions::Sessions,
    /// Linked config reads in flight. A response is usable only while its scope is still current.
    linked_reads: HashMap<u64, LinkedRead>,
    /// Linked settings writes in flight, with the settings to restore on failure.
    linked_writes: HashMap<u64, LinkedWrite>,
    /// Linked provider refreshes in flight, with the scope that requested them.
    linked_refreshing: HashMap<u64, LinkedRead>,
    /// Per-instance auth and install streams for the Setup and Authentication sections.
    setup_sessions: HashMap<String, setup::Session>,
    /// Tokens of those streams and of the commands they drive.
    setup_tokens: HashMap<u64, setup::Token>,
    /// Managed Codex account rows, their add dialog, and ChatGPT profile handoffs.
    codex_accounts: codex_account::CodexAccounts,
    scope_key: Option<ScopeKey>,
    extras: extras::Extras,
    models: models::Models,
    _runtime_subscriptions: Vec<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Notice> for ProvidersPanel {}

impl ProvidersPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let display_name =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Instance label")));
        let accent_view = cx.entity();
        let accent = cx.new(|cx| {
            accent::AccentPicker::new(
                "provider-accent",
                tr("Provider"),
                Rc::new(move |value, _, cx| {
                    accent_view.update(cx, |this, cx| this.set_accent(value, cx));
                }),
                window,
                cx,
            )
        });
        let add_label = cx.new(|cx| InputState::new(window, cx).placeholder("Provider label"));
        let add_id = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Instance ID")));
        let extras = extras::Extras::new(window, cx);
        let models = models::Models::new(window, cx);
        let subscriptions = vec![
            cx.observe(&scope, |this, _, cx| this.scope_changed(cx)),
            cx.subscribe_in(
                &add_label,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.add_label_changed(window, cx),
                    InputEvent::PressEnter { .. } => this.submit_add(false, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &add_id,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.add_id_changed(cx),
                    InputEvent::PressEnter { .. } => this.submit_add(false, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &display_name,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Blur | InputEvent::PressEnter { .. } => this.commit_name(cx),
                    _ => {}
                },
            ),
        ];
        let mut panel = Self {
            actions,
            scope,
            wide: true,
            split: true,
            refreshing: None,
            settings: Value::Null,
            instances: Vec::new(),
            sources: Vec::new(),
            project_provider_overrides: false,
            secret_check_supported: false,
            deferred: None,
            selected: None,
            pending: HashMap::new(),
            updates: HashMap::new(),
            update_all: false,
            update_all_scope: None,
            update_all_failures: Vec::new(),
            update_all_total: 0,
            auths: HashMap::new(),
            checks: HashMap::new(),
            next_token: model::TOKEN_BASE,
            next_row: 0,
            rows: Vec::new(),
            rows_for: None,
            last: Vec::new(),
            reseed: false,
            display_name,
            accent,
            dialog: None,
            confirm: None,
            add_label,
            add_id,
            creating: None,
            setup_target: None,
            runtime: Vec::new(),
            runtime_args: Vec::new(),
            runtime_args_scope: None,
            last_args: Vec::new(),
            _runtime_args_subscriptions: Vec::new(),
            runtime_secrets: Vec::new(),
            runtime_rejected: None,
            runtime_menu: None,
            setup_fields: Vec::new(),
            config_checks: HashMap::new(),
            managed_policy: None,
            linked: HashMap::new(),
            projects: HashMap::new(),
            sessions: sessions::Sessions::default(),
            linked_reads: HashMap::new(),
            linked_writes: HashMap::new(),
            linked_refreshing: HashMap::new(),
            setup_sessions: HashMap::new(),
            setup_tokens: HashMap::new(),
            codex_accounts: codex_account::CodexAccounts::default(),
            scope_key: None,
            extras,
            models,
            _runtime_subscriptions: Vec::new(),
            _subscriptions: subscriptions,
        };
        panel.scope_changed(cx);
        panel
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub fn set_projects(
        &mut self,
        projects: HashMap<String, Vec<crate::projects::ProjectEntry>>,
        cx: &mut Context<Self>,
    ) {
        if self.projects != projects {
            self.projects = projects;
            cx.notify();
        }
    }

    /// `@min-[48rem]/providers`: the card splits into two panes from this container width.
    pub fn set_container(&mut self, width: f32, cx: &mut Context<Self>) {
        let split = width >= SPLIT_WIDTH;
        if self.split != split {
            self.split = split;
            cx.notify();
        }
    }

    /// The attached environment's instances; held while a write is in flight.
    pub fn set_data(
        &mut self,
        config: Config,
        instances: Vec<InstanceRow>,
        sources: Vec<SecretSource>,
        pickers: (Vec<crate::providers::PickerInstance>, Vec<(String, String)>),
        cx: &mut Context<Self>,
    ) {
        self.extras.set_restricted(config.providers_restricted);
        self.extras.set_agents(pickers, cx);
        if self.project_provider_overrides != config.project_provider_overrides {
            self.project_provider_overrides = config.project_provider_overrides;
            cx.notify();
        }
        if self.secret_check_supported != config.check_supported {
            self.secret_check_supported = config.check_supported;
            self.checks.clear();
            self.config_checks.clear();
            cx.notify();
        }
        if self.managed_policy != config.managed_policy {
            self.managed_policy = config.managed_policy.clone();
            cx.notify();
        }
        if let Some(driver) = self.dialog.as_ref().map(|dialog| dialog.driver)
            && !self.driver_allowed(driver)
        {
            self.close_add_dialog(cx);
        }
        self.deferred = Some((config, instances, sources));
        if self.pending.is_empty() {
            self.apply_deferred(cx);
        }
    }

    /// A linked environment's `server.getConfig`, as decoded by the same catalog the primary uses.
    pub fn set_environment_catalog(
        &mut self,
        environment: String,
        catalog: Catalog,
        cx: &mut Context<Self>,
    ) {
        if !self.linked_readable(&environment, cx) {
            return;
        }
        self.linked_reads
            .retain(|_, read| read.environment != environment);
        if self
            .linked_writes
            .values()
            .any(|write| write.environment == environment)
        {
            if let Some(linked) = self.linked.get_mut(&environment) {
                linked.needs_reconcile = true;
            }
            return;
        }
        self.linked.insert(
            environment,
            LinkedProviders {
                config: catalog.secrets().clone(),
                instances: catalog.instance_rows(),
                secret_sources: catalog.source_control().secret_sources().to_vec(),
                last_settled_write: 0,
                needs_reconcile: false,
            },
        );
        cx.notify();
    }

    fn linked_readable(&self, environment: &str, cx: &App) -> bool {
        environment != "primary"
            && self.scope.read(cx).data().environments.iter().any(|entry| {
                entry.id == environment
                    && entry.connected
                    && entry.permission.grants(ScopeRequirement::OrchestrationRead)
            })
    }

    /// Applies the latest config snapshot; writes show their optimistic value until then.
    fn apply_deferred(&mut self, cx: &mut Context<Self>) {
        let Some((config, instances, sources)) = self.deferred.take() else {
            return;
        };
        if self.settings != config.settings
            || self.instances != instances
            || self.sources != sources
            || self.managed_policy != config.managed_policy
        {
            let previous_instance = self
                .selected_instance(cx)
                .map(|instance| instance.id.clone());
            self.settings = config.settings;
            self.instances = instances;
            if previous_instance.as_deref()
                != self
                    .selected_instance(cx)
                    .map(|instance| instance.id.as_str())
            {
                self.models.reset();
            }
            self.managed_policy = config.managed_policy;
            if self.sources != sources {
                for row in &self.rows {
                    row.field
                        .update(cx, |field, cx| field.set_sources(&sources, cx));
                }
                for (_, field) in &self.runtime_secrets {
                    field.update(cx, |field, cx| field.set_sources(&sources, cx));
                }
                for setup in &self.setup_fields {
                    setup
                        .field
                        .update(cx, |field, cx| field.set_sources(&sources, cx));
                }
                self.sources = sources;
            }
            cx.notify();
        }
    }

    /// Starts from the stored rows, as the settings page opens.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.close_add_dialog(cx);
        self.confirm = None;
        self.selected = None;
        self.setup_target = None;
        self.creating = None;
        self.reset_setup();
        self.reset_codex_accounts();
        self.reseed = true;
        self.extras_reload(cx);
        self.models.reset();
        self.scope_changed(cx);
        self.sync_environment_providers(cx);
        cx.notify();
    }

    fn current_scope_key(&self, cx: &App) -> Option<ScopeKey> {
        let scope = self.scope.read(cx);
        let (search, data) = (scope.search(), scope.data());
        let resolved = resolve(search, data);
        let environment = match &resolved {
            Scope::Unavailable(_) => return None,
            Scope::Environment(id) => id.clone(),
            Scope::All => "primary".to_owned(),
            Scope::Project(ids) => ids
                .iter()
                .find(|id| id.as_str() == "primary")
                .or_else(|| ids.first())
                .cloned()?,
        };
        let entry = data
            .environments
            .iter()
            .find(|candidate| candidate.id == environment);
        Some(ScopeKey {
            environment: environment.clone(),
            permission: entry
                .map(|entry| entry.permission.clone())
                .unwrap_or_default(),
            connected: entry
                .map(|entry| entry.connected)
                .unwrap_or(environment == "primary"),
            in_project: matches!(resolved, Scope::Project(_)),
        })
    }

    fn scope_changed(&mut self, cx: &mut Context<Self>) {
        let data = self.scope.read(cx).data();
        let readable = |environment: &str| {
            data.environments.iter().any(|entry| {
                entry.id == environment
                    && entry.connected
                    && entry.permission.grants(ScopeRequirement::OrchestrationRead)
            })
        };
        self.linked.retain(|environment, _| readable(environment));
        self.linked_reads
            .retain(|_, read| readable(&read.environment));
        let next = self.current_scope_key(cx);
        if self.scope_key == next {
            self.sync_environment_providers(cx);
            return;
        }
        let permission_changed = match (&self.scope_key, &next) {
            (Some(previous), Some(next)) => {
                previous.environment == next.environment
                    && (previous.permission != next.permission
                        || previous.connected != next.connected)
            }
            _ => false,
        };
        self.scope_key = next;
        self.checks.clear();
        self.config_checks.clear();
        self.linked_reads
            .retain(|_, read| Some(&read.scope) == self.scope_key.as_ref());
        self.linked_refreshing
            .retain(|_, refresh| Some(&refresh.scope) == self.scope_key.as_ref());
        let stale_writes: Vec<String> = self
            .linked_writes
            .values()
            .filter(|write| Some(&write.scope) != self.scope_key.as_ref())
            .map(|write| write.environment.clone())
            .collect();
        self.linked_writes
            .retain(|_, write| Some(&write.scope) == self.scope_key.as_ref());
        for environment in stale_writes {
            self.linked.remove(&environment);
        }
        if permission_changed && let Some(environment) = self.scope_environment(cx) {
            self.linked.remove(&environment);
        }
        self.close_add_dialog(cx);
        self.confirm = None;
        self.creating = None;
        self.sessions.reset();
        self.reset_setup();
        self.reset_codex_accounts();
        self.clear_usage_dialogs();
        self.selected = None;
        if self.live_setup_target(cx).is_none() {
            self.setup_target = None;
        }
        self.reseed = true;
        self.models.reset();
        self.sync_environment_providers(cx);
        cx.notify();
    }

    fn scope_environment(&self, cx: &App) -> Option<String> {
        self.current_scope_key(cx).map(|key| key.environment)
    }

    /// Loads the linked environments in scope through their own senders. There is deliberately no
    /// primary fallback: a linked scope only becomes available when that machine answers.
    fn sync_environment_providers(&mut self, cx: &App) {
        let Some(key) = self.scope_key.clone() else {
            return;
        };
        let data = self.scope.read(cx).data().clone();
        let search = self.scope.read(cx).search().clone();
        let environments = match resolve(&search, &data) {
            Scope::All => data
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
            Scope::Environment(id) => vec![id],
            Scope::Project(ids) => ids,
            Scope::Unavailable(_) => return,
        };
        for environment in environments {
            if environment == "primary"
                || self
                    .linked
                    .get(&environment)
                    .is_some_and(|linked| !linked.needs_reconcile)
                || self
                    .linked_reads
                    .values()
                    .any(|read| read.environment == environment)
            {
                continue;
            }
            let readable = data.environments.iter().any(|candidate| {
                candidate.id == environment
                    && candidate.connected
                    && candidate
                        .permission
                        .grants(ScopeRequirement::OrchestrationRead)
            });
            if !readable {
                continue;
            }
            let Some(sender) = crate::environments::sender(&environment) else {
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
                self.linked_reads.insert(
                    token,
                    LinkedRead {
                        environment,
                        scope: key.clone(),
                    },
                );
            }
        }
    }

    fn environment_settings(&self, environment: &str) -> Option<&Value> {
        if environment == "primary" {
            Some(&self.settings)
        } else {
            self.linked
                .get(environment)
                .map(|linked| &linked.config.settings)
        }
    }

    fn environment_instances(&self, environment: &str) -> Option<&[InstanceRow]> {
        if environment == "primary" {
            Some(&self.instances)
        } else {
            self.linked
                .get(environment)
                .map(|linked| linked.instances.as_slice())
        }
    }

    fn environment_policy(&self, environment: &str) -> Option<&ManagedPolicy> {
        if environment == "primary" {
            self.managed_policy.as_ref()
        } else {
            self.linked
                .get(environment)
                .and_then(|linked| linked.config.managed_policy.as_ref())
        }
    }

    fn sender_for(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn scope_allows_write(&self, environment: &str, cx: &App) -> bool {
        let scope = self.scope.read(cx);
        match resolve(scope.search(), scope.data()) {
            Scope::Environment(id) => id == environment,
            Scope::All => environment == "primary",
            Scope::Project(_) | Scope::Unavailable(_) => false,
        }
    }

    /// The selected environment's own settings, for controls that edit one machine at a time.
    fn can_write_selected_setting(
        &self,
        environment: &str,
        requirement: ScopeRequirement,
        cx: &App,
    ) -> bool {
        !self.ctx(cx).in_project
            && self.scope_allows_write(environment, cx)
            && self.can_write_environment_settings(environment, requirement, cx)
    }

    fn can_write_environment_settings(
        &self,
        environment: &str,
        requirement: ScopeRequirement,
        cx: &App,
    ) -> bool {
        self.environment_settings(environment)
            .is_some_and(Value::is_object)
            && self.sender_for(environment).is_some()
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .find(|candidate| candidate.id == environment)
                .is_some_and(|candidate| {
                    candidate.connected && candidate.permission.grants(requirement)
                })
    }

    /// Writes a patch built from `environment`'s own settings through that environment's sender.
    /// The caller decides whether the scope and permissions allow it.
    fn write_environment_settings_patch(
        &mut self,
        environment: &str,
        patch: Value,
        failure_title: &'static str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(previous) = self.environment_settings(environment).cloned() else {
            return false;
        };
        if environment != "primary" && !self.linked.contains_key(environment) {
            return false;
        }
        let Some(scope) = self.current_scope_key(cx) else {
            return false;
        };
        let Some(sender) = self.sender_for(environment) else {
            return false;
        };
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload: json!({"patch": patch}),
        };
        if sender.try_send(action).is_err() {
            return false;
        }
        if environment == "primary" {
            crate::settings_provider_extras::apply_patch(&mut self.settings, &patch);
            self.pending.insert(token, previous);
        } else if let Some(linked) = self.linked.get_mut(environment) {
            crate::settings_provider_extras::apply_patch(&mut linked.config.settings, &patch);
            self.linked_writes.insert(
                token,
                LinkedWrite {
                    environment: environment.to_owned(),
                    previous,
                    scope,
                    failure_title,
                },
            );
        }
        cx.notify();
        true
    }

    fn write_selected_environment_patch(
        &mut self,
        environment: &str,
        requirement: ScopeRequirement,
        patch: Value,
        failure_title: &'static str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.can_write_selected_setting(environment, requirement, cx)
            && self.write_environment_settings_patch(environment, patch, failure_title, cx)
    }

    fn environment_secret_sources(&self, environment: &str) -> Vec<SecretSource> {
        if environment == "primary" {
            self.sources.clone()
        } else {
            self.linked
                .get(environment)
                .map(|linked| linked.secret_sources.clone())
                .unwrap_or_default()
        }
    }

    fn can_write_model_preferences_for(&self, environment: &str, cx: &App) -> bool {
        self.scope_allows_write(environment, cx)
            && self.environment_settings(environment).is_some()
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .find(|candidate| candidate.id == environment)
                .is_some_and(|candidate| {
                    candidate.connected
                        && candidate.permission.grants(ScopeRequirement::SettingsWrite)
                })
    }

    fn can_manage_custom_models_for(&self, environment: &str, cx: &App) -> bool {
        self.scope_allows_write(environment, cx)
            && self.environment_settings(environment).is_some()
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .find(|candidate| candidate.id == environment)
                .is_some_and(|candidate| {
                    candidate.connected
                        && candidate
                            .permission
                            .grants(ScopeRequirement::ProvidersManage)
                })
    }

    /// Closes a source menu; returns whether there was one, so Escape stops there.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.extras_close(cx) {
            return true;
        }
        if self.runtime_menu.take().is_some() {
            cx.notify();
            return true;
        }
        if self.dialog.take().is_some() || self.confirm.take().is_some() {
            cx.notify();
            return true;
        }
        let mut closed = false;
        for row in &self.rows {
            closed |= row.field.update(cx, |field, cx| field.close_menu(cx));
        }
        for (_, field) in &self.runtime_secrets {
            closed |= field.update(cx, |field, cx| field.close_menu(cx));
        }
        for setup in &self.setup_fields {
            closed |= setup.field.update(cx, |field, cx| field.close_menu(cx));
        }
        closed
    }

    fn ctx(&self, cx: &App) -> Ctx {
        let scope = self.scope.read(cx);
        let (search, data) = (scope.search(), scope.data());
        let resolved = resolve(search, data);
        let environment_id = match &resolved {
            Scope::Unavailable(_) => None,
            Scope::Environment(id) => Some(id.clone()),
            Scope::All => Some("primary".to_owned()),
            Scope::Project(ids) => ids
                .iter()
                .find(|id| id.as_str() == "primary")
                .or_else(|| ids.first())
                .cloned(),
        };
        let environment = environment_id
            .as_ref()
            .and_then(|id| data.environments.iter().find(|entry| &entry.id == id));
        let catalog_available = environment_id.as_ref().is_some_and(|id| {
            id == "primary" || (self.linked_readable(id, cx) && self.linked.contains_key(id))
        });
        let grants = |scope| {
            catalog_available
                && environment.is_some_and(|e| e.connected && e.permission.grants(scope))
        };
        Ctx {
            environment: environment_id.clone().unwrap_or_default(),
            connected: environment.is_some_and(|e| e.connected),
            editable: environment_id.as_deref() == Some("primary")
                && grants(ScopeRequirement::ProvidersManage),
            in_project: matches!(resolved, Scope::Project(_)),
            catalog_available,
            label: environment.map(|e| e.label.clone()).unwrap_or_default(),
        }
    }

    /// The instance the editor shows: the live setup target when there is one, otherwise the
    /// selected instance, falling back to the first row when the selection has gone stale.
    fn selected_instance(&self, cx: &App) -> Option<&InstanceRow> {
        if let Some(target) = self.live_setup_target(cx) {
            return self
                .instances
                .iter()
                .find(|row| row.id == target.instance_id);
        }
        self.selected
            .as_ref()
            .and_then(|id| self.instances.iter().find(|row| &row.id == id))
            .or_else(|| self.instances.first())
    }

    /// The setup target as live for the current scope. Targets on other environments are inert;
    /// a target whose scope has moved on is no longer one of ours.
    fn live_setup_target(&self, cx: &App) -> Option<&ProviderSetupTarget> {
        let target = self.setup_target.as_ref()?;
        let search = self.scope.read(cx).search();
        (search.project.is_none() && search.machine.as_deref() == Some(target.environment.as_str()))
            .then_some(target)
    }

    /// The targeted entry point for a provider opened straight from elsewhere in the app:
    /// scope the tab to `environment` and open `instance_id`.
    pub fn open_provider_setup(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let desired = ScopeSearch {
            project: None,
            machine: Some(environment.to_owned()),
        };
        if self.scope.read(cx).search() != &desired {
            self.scope
                .update(cx, |scope, cx| scope.set_scope(desired, cx));
        }
        self.setup_target = Some(ProviderSetupTarget {
            environment: environment.to_owned(),
            instance_id: instance_id.to_owned(),
        });
        self.selected = Some(instance_id.to_owned());
        self.reseed = true;
        self.last_args = Vec::new();
        cx.notify();
    }

    fn send(&mut self, call: Call, payload: Value) -> Option<u64> {
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call,
            payload,
        };
        self.actions.try_send(action).ok().map(|()| token)
    }

    fn toast(
        &self,
        cx: &mut Context<Self>,
        title: impl Into<String>,
        description: Option<String>,
        error: bool,
    ) {
        cx.emit(Notice {
            title: title.into(),
            description,
            error,
        });
    }

    fn provider_label_for(&self, environment: &str, instance_id: &str) -> String {
        self.environment_instances(environment)
            .and_then(|instances| instances.iter().find(|instance| instance.id == instance_id))
            .map(|instance| instance.mark.display_name.clone())
            .unwrap_or_else(|| instance_id.to_owned())
    }

    fn action_editable(&self, instance: &InstanceRow, cx: &App) -> bool {
        let ctx = self.ctx(cx);
        ctx.editable && !ctx.in_project && self.driver_allowed(&instance.driver)
    }

    fn update_pending(&self, instance_id: &str) -> bool {
        self.updates
            .values()
            .any(|request| request.instance_id == instance_id)
    }

    fn update_pending_for(&self, environment: &str, instance_id: &str) -> bool {
        self.updates
            .values()
            .any(|request| request.environment == environment && request.instance_id == instance_id)
    }

    fn auth_pending(&self, instance_id: &str) -> bool {
        self.auths
            .values()
            .any(|request| request.instance_id == instance_id)
    }

    fn start_update(
        &mut self,
        instance_id: &str,
        expected_action: Option<&UpdateAction>,
        cx: &mut Context<Self>,
    ) {
        self.start_update_for("primary", instance_id, expected_action, cx);
    }

    fn update_scope_allows(&self, environment: &str, cx: &App) -> bool {
        let scope = self.scope.read(cx);
        match resolve(scope.search(), scope.data()) {
            Scope::Environment(id) => id == environment,
            Scope::All => true,
            Scope::Project(_) | Scope::Unavailable(_) => false,
        }
    }

    fn update_environment_editable(&self, environment: &str, cx: &App) -> bool {
        !self.ctx(cx).in_project
            && self.update_scope_allows(environment, cx)
            && (environment == "primary" || self.linked.contains_key(environment))
            && self.sender_for(environment).is_some()
            && self.environment_has_permission(environment, ScopeRequirement::ProvidersManage, cx)
    }

    fn start_update_for(
        &mut self,
        environment: &str,
        instance_id: &str,
        expected_action: Option<&UpdateAction>,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self
            .environment_instances(environment)
            .and_then(|instances| instances.iter().find(|row| row.id == instance_id))
            .cloned()
        else {
            return;
        };
        if !self.update_environment_editable(environment, cx)
            || !self.driver_allowed_for(environment, &instance.driver)
            || instance.update_active()
            || self.update_pending_for(environment, instance_id)
            || expected_action
                .is_some_and(|action| instance.update_action().as_ref() != Some(action))
        {
            return;
        }
        let batched = expected_action.is_none();
        let target_version = expected_action.and_then(UpdateAction::target_version);
        let payload = model::update_payload(&instance.driver, instance_id, target_version);
        let Some(sender) = self.sender_for(environment) else {
            self.report_update_failure_for(
                environment,
                instance_id,
                "The provider update command could not be started.",
                batched,
                cx,
            );
            return;
        };
        let token = self.next_token;
        self.next_token += 1;
        if sender
            .try_send(Action::Call {
                token,
                call: Call::UpdateProvider,
                payload,
            })
            .is_ok()
        {
            self.updates.insert(
                token,
                PendingProviderUpdate {
                    environment: environment.to_owned(),
                    instance_id: instance_id.to_owned(),
                    batched,
                },
            );
        } else {
            self.report_update_failure_for(
                environment,
                instance_id,
                "The provider update command could not be started.",
                batched,
                cx,
            );
        }
        cx.notify();
    }

    fn scoped_update_all_candidates(
        &self,
        cx: &App,
    ) -> Vec<(String, crate::providers::UpdateCandidate)> {
        let scope = self.scope.read(cx);
        let environments: Vec<String> = match resolve(scope.search(), scope.data()) {
            Scope::All => scope
                .data()
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
            Scope::Environment(id) => vec![id],
            Scope::Project(_) | Scope::Unavailable(_) => Vec::new(),
        };
        let mut candidates = Vec::new();
        for environment in environments {
            if !self.update_environment_editable(&environment, cx) {
                continue;
            }
            let Some(instances) = self.environment_instances(&environment) else {
                continue;
            };
            for candidate in crate::providers::update_all_candidates(instances) {
                if self.driver_allowed_for(&environment, &candidate.driver)
                    && !self.update_pending_for(&environment, &candidate.instance_id)
                {
                    candidates.push((environment.clone(), candidate));
                }
            }
        }
        candidates
    }

    fn update_all(&mut self, cx: &mut Context<Self>) {
        let ctx = self.ctx(cx);
        if ctx.in_project || self.update_all {
            return;
        }
        let candidates = self.scoped_update_all_candidates(cx);
        if candidates.is_empty() {
            return;
        }
        self.update_all = true;
        self.update_all_scope = self.current_scope_key(cx);
        self.update_all_failures.clear();
        self.update_all_total = candidates.len();
        for (environment, candidate) in candidates {
            self.start_update_for(&environment, &candidate.instance_id, None, cx);
        }
        self.finish_update_all(cx);
        cx.notify();
    }

    fn continue_auth(&mut self, instance_id: &str, elicitation_id: &str, cx: &mut Context<Self>) {
        let Some(instance) = self.instances.iter().find(|row| row.id == instance_id) else {
            return;
        };
        if !self.action_editable(instance, cx) || self.auth_pending(instance_id) {
            return;
        }
        let Some(action) = instance
            .auth
            .action
            .as_ref()
            .filter(|a| a.elicitation_id == elicitation_id)
        else {
            return;
        };
        let url = url::Url::parse(&action.url).ok().filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        });
        let Some(url) = url else {
            self.toast(
                cx,
                "Could not continue authentication",
                Some("The provider returned an invalid sign-in link.".to_owned()),
                true,
            );
            return;
        };
        let payload = model::accept_url_auth_payload(instance_id, elicitation_id);
        match self.send(Call::AcceptUrlAuth, payload) {
            Some(token) => {
                self.auths.insert(
                    token,
                    PendingUrlAuth {
                        instance_id: instance_id.to_owned(),
                        url,
                    },
                );
            }
            None => {
                self.toast(
                    cx,
                    "Could not continue authentication",
                    Some("The authentication request could not be sent.".to_owned()),
                    true,
                );
            }
        }
        cx.notify();
    }

    fn report_update_failure_for(
        &mut self,
        environment: &str,
        label: &str,
        message: &str,
        batched: bool,
        cx: &mut Context<Self>,
    ) {
        if batched {
            let environment = self.environment_label_for(environment, cx);
            self.update_all_failures
                .push(format!("{environment} · {label}: {message}"));
        } else {
            self.toast(
                cx,
                format!("Could not update {label}"),
                Some(message.to_owned()),
                true,
            );
        }
    }

    fn finish_update_all(&mut self, cx: &mut Context<Self>) {
        if !self.update_all || self.updates.values().any(|request| request.batched) {
            return;
        }
        self.update_all = false;
        let scope = self.update_all_scope.take();
        let total = self.update_all_total;
        let failures = std::mem::take(&mut self.update_all_failures);
        if scope.is_some() && scope.as_ref() != self.current_scope_key(cx).as_ref() {
            return;
        }
        if failures.is_empty() {
            self.toast(
                cx,
                if total == 1 {
                    tr("Provider updated")
                } else {
                    format!("{total} providers updated")
                },
                Some(if total == 1 {
                    tr("New sessions will use the updated provider.")
                } else {
                    tr("New sessions will use the updated providers.")
                }),
                false,
            );
        } else {
            let title = if failures.len() < total {
                format!("{} of {total} provider updates failed", failures.len())
            } else if total == 1 {
                tr("Provider update failed")
            } else {
                tr("Provider updates failed")
            };
            self.toast(cx, title, Some(failures.join("\n")), true);
        }
    }

    /// Applies `ServerProviderUpdatedPayload` so an action's final state shows at once.
    fn apply_provider_snapshot(&mut self, value: &Value, cx: &mut Context<Self>) {
        self.apply_provider_snapshot_for("primary", value, cx);
    }

    fn apply_provider_snapshot_for(
        &mut self,
        environment: &str,
        value: &Value,
        cx: &mut Context<Self>,
    ) {
        let Some(providers) = value.get("providers") else {
            return;
        };
        if environment == "primary" {
            if let Ok(instances) =
                crate::providers::instance_rows_from_snapshot(providers, &self.settings)
            {
                self.instances = instances;
                let target_missing = self.live_setup_target(cx).is_some_and(|target| {
                    !self
                        .instances
                        .iter()
                        .any(|row| row.id == target.instance_id)
                });
                if !target_missing
                    && let Some(selected) = self.selected.as_ref()
                    && !self.instances.iter().any(|row| &row.id == selected)
                {
                    self.selected = self.instances.first().map(|row| row.id.clone());
                }
                cx.notify();
            }
        } else {
            let Some(settings) = self
                .linked
                .get(environment)
                .map(|linked| linked.config.settings.clone())
            else {
                return;
            };
            if let Ok(instances) =
                crate::providers::instance_rows_from_snapshot(providers, &settings)
                && let Some(linked) = self.linked.get_mut(environment)
            {
                linked.instances = instances;
                cx.notify();
            }
        }
    }

    fn refresh_providers(&mut self, environment: &str, cx: &mut Context<Self>) {
        let Some(scope) = self.current_scope_key(cx) else {
            return;
        };
        if scope.environment != environment || !scope.connected {
            return;
        }
        if environment == "primary" {
            if self.refreshing.is_some() {
                return;
            }
            self.refreshing = self.send(Call::RefreshProviders, json!({}));
            cx.notify();
            return;
        }
        if !scope.permission.grants(ScopeRequirement::OrchestrationRead)
            || self
                .linked_refreshing
                .values()
                .any(|refresh| refresh.scope == scope)
        {
            return;
        }
        let Some(sender) = self.sender_for(environment) else {
            return;
        };
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call: Call::RefreshProviders,
            payload: json!({}),
        };
        if sender.try_send(action).is_ok() {
            self.linked_refreshing.insert(
                token,
                LinkedRead {
                    environment: environment.to_owned(),
                    scope,
                },
            );
        }
        cx.notify();
    }

    /// Stores `instance`, showing it at once.
    fn write(&mut self, instance_id: &str, instance: Value, cx: &mut Context<Self>) -> Option<u64> {
        self.write_with_patch(instance_id, instance, Default::default(), cx)
    }

    fn write_with_patch(
        &mut self,
        instance_id: &str,
        instance: Value,
        patch: serde_json::Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let scope = self.ctx(cx);
        if !scope.editable || scope.in_project {
            return None;
        }
        if let Some(row) = self.instances.iter().find(|row| row.id == instance_id)
            && let Some(locks) = self.locks(&row.driver)
        {
            let saved = self.base_of(row);
            if locks
                .config_keys
                .iter()
                .any(|key| saved["config"].get(key) != instance["config"].get(key))
                || (locks.whole_environment
                    && saved.get("environment") != instance.get("environment"))
                || locks.environment_names.iter().any(|name| {
                    model::environment_entry(&saved, name)
                        != model::environment_entry(&instance, name)
                })
            {
                self.reseed = true;
                cx.notify();
                return None;
            }
        }
        let previous = self.settings.clone();
        model::apply_instance(&mut self.settings, instance_id, &instance);
        let mut payload = model::upsert_payload(instance_id, &instance);
        if !patch.is_empty() {
            let patch = Value::Object(patch);
            crate::settings_models::apply_settings_patch(&mut self.settings, &patch);
            payload["patch"] = patch;
        }
        match self.send(Call::UpdateSettings, payload) {
            Some(token) => {
                self.pending.insert(token, previous);
                cx.notify();
                Some(token)
            }
            None => {
                self.settings = previous;
                cx.notify();
                None
            }
        }
    }

    /// The outcome of a write or of a secret check.
    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if self.scope_key != self.current_scope_key(cx) {
            self.scope_changed(cx);
        }
        if self.owns_codex_account_token(token) {
            self.on_codex_account_call(token, event, cx);
            return;
        }
        if self.on_add_call(token, &event, cx) {
            cx.notify();
            return;
        }
        if self.sessions_on_call(token, event.clone(), cx) {
            return;
        }
        if self.setup_tokens.contains_key(&token) {
            self.on_setup_call(token, event, cx);
            self.codex_account_setup_changed(cx);
            cx.notify();
            return;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if let Some(auth) = self.auths.remove(&token) {
            match &event {
                CallEvent::Done(value) => {
                    if value["accepted"].as_bool() == Some(true) {
                        if self
                            .instances
                            .iter()
                            .find(|row| row.id == auth.instance_id)
                            .is_some_and(|row| self.action_editable(row, cx))
                        {
                            cx.open_url(auth.url.as_str());
                            self.refresh_providers("primary", cx);
                        }
                    } else {
                        self.toast(
                            cx,
                            "Authentication request expired",
                            Some(tr(
                                "Refresh the provider and start the authentication flow again.",
                            )),
                            false,
                        );
                    }
                }
                CallEvent::Failed(message) => self.toast(
                    cx,
                    "Could not continue authentication",
                    Some(message.clone()),
                    true,
                ),
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if let Some(pending) = self.updates.remove(&token) {
            let label = self.provider_label_for(&pending.environment, &pending.instance_id);
            let failure = match event {
                CallEvent::Done(value) => {
                    self.apply_provider_snapshot_for(&pending.environment, &value, cx);
                    self.environment_instances(&pending.environment)
                        .and_then(|instances| {
                            instances
                                .iter()
                                .find(|instance| instance.id == pending.instance_id)
                        })
                        .and_then(|instance| instance.update_state.as_ref())
                        .filter(|update| matches!(update.status.as_str(), "failed" | "unchanged"))
                        .map(|update| {
                            update
                                .message
                                .clone()
                                .unwrap_or_else(|| tr("Provider update did not finish."))
                        })
                }
                CallEvent::Failed(message) => Some(message),
                CallEvent::Progress(_) => None,
            };
            if let Some(message) = failure {
                self.report_update_failure_for(
                    &pending.environment,
                    &label,
                    &message,
                    pending.batched,
                    cx,
                );
            }
            self.finish_update_all(cx);
            cx.notify();
            return;
        }
        if self.refreshing == Some(token) {
            self.refreshing = None;
            match &event {
                CallEvent::Done(value) => self.apply_provider_snapshot(value, cx),
                CallEvent::Failed(message) => self.toast(
                    cx,
                    "Could not refresh providers",
                    Some(message.clone()),
                    true,
                ),
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if self.extras_call(token, &event, cx) {
            return;
        }
        self.models.on_call(token, &event);
        if let Some(read) = self.linked_reads.remove(&token) {
            if self.current_scope_key(cx).as_ref() == Some(&read.scope)
                && let CallEvent::Done(value) = event
                && let Ok(catalog) = Catalog::decode(value)
            {
                self.set_environment_catalog(read.environment, catalog, cx);
            }
            cx.notify();
            return;
        }
        if let Some(refresh) = self.linked_refreshing.remove(&token) {
            if self.current_scope_key(cx).as_ref() == Some(&refresh.scope) {
                match event {
                    CallEvent::Done(value) => {
                        if let Some(linked) = self.linked.get_mut(&refresh.environment)
                            && let Some(providers) = value.get("providers")
                            && let Ok(rows) = crate::providers::instance_rows_from_snapshot(
                                providers,
                                &linked.config.settings,
                            )
                        {
                            linked.instances = rows;
                        }
                    }
                    CallEvent::Failed(message) => {
                        self.toast(cx, "Could not refresh providers", Some(message), true)
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            cx.notify();
            return;
        }
        if let Some(write) = self.linked_writes.remove(&token) {
            let current = self.current_scope_key(cx).as_ref() == Some(&write.scope);
            let remaining = self
                .linked_writes
                .iter()
                .filter(|(_, pending)| pending.environment == write.environment);
            let newer_pending = remaining
                .clone()
                .any(|(pending_token, _)| *pending_token > token);
            let has_pending = remaining.count() > 0;
            if current && let Some(linked) = self.linked.get_mut(&write.environment) {
                linked.needs_reconcile |= has_pending;
                if !newer_pending && token > linked.last_settled_write {
                    linked.last_settled_write = token;
                    match &event {
                        CallEvent::Done(settings) if settings.is_object() => {
                            linked.config.settings = settings.clone();
                        }
                        CallEvent::Failed(_) => linked.config.settings = write.previous,
                        _ => linked.needs_reconcile = true,
                    }
                }
                if !has_pending && linked.needs_reconcile {
                    self.sync_environment_providers(cx);
                }
                if let CallEvent::Failed(message) = event {
                    self.toast(cx, write.failure_title, Some(message), true);
                }
            }
            cx.notify();
            return;
        }
        if self.checks.contains_key(&token) && matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if let Some(check) = self.checks.remove(&token) {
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
            if self.can_check_secret_source(cx)
                && let Some(row) = self.rows.iter().find(|r| r.id == check.row)
            {
                row.field.update(cx, |field, cx| {
                    field.settle_check(&check.provider, &check.reference, state, cx);
                });
            }
            return;
        }
        if let Some((key, runtime)) = self.config_checks.remove(&token) {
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
            self.set_config_check(key, runtime, state, cx);
            return;
        }
        if self
            .creating
            .as_ref()
            .is_some_and(|(sent, _)| *sent == token)
        {
            let Some((_, id)) = self.creating.take() else {
                return;
            };
            match event {
                CallEvent::Failed(message) => {
                    if let Some(dialog) = &mut self.dialog {
                        dialog.busy = false;
                        dialog.error = Some(message);
                    }
                }
                CallEvent::Done(_) => self.finish_create(id, cx),
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        let Some(previous) = self.pending.remove(&token) else {
            return;
        };
        if matches!(event, CallEvent::Failed(_)) {
            self.settings = previous;
            self.reseed = true;
        }
        if self.pending.is_empty() {
            self.apply_deferred(cx);
        }
        cx.notify();
    }

    fn base_of(&self, instance: &InstanceRow) -> Value {
        model::base_instance(&self.settings, &instance.id, &instance.driver)
    }

    fn locks(&self, driver: &str) -> Option<ManagedInstanceLocks> {
        self.managed_policy
            .as_ref()
            .and_then(|policy| policy.instance_locks(driver))
    }

    fn driver_allowed(&self, driver: &str) -> bool {
        self.managed_policy
            .as_ref()
            .is_none_or(|policy| policy.driver_allowed(driver))
    }

    /// Why the enable switch cannot turn this instance on; turning it off stays the user's call.
    fn enable_lock(&self, instance: &InstanceRow) -> Option<String> {
        self.managed_policy.as_ref().and_then(|policy| {
            policy.disallowed_reason(
                &instance.driver,
                &crate::providers::driver_label(&instance.driver),
            )
        })
    }

    fn scoped_project_ids(&self, environment: &str, cx: &App) -> Vec<String> {
        let search = self.scope.read(cx).search();
        let Some(key) = search.project.as_deref() else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for entry in self
            .projects
            .get(environment)
            .into_iter()
            .flatten()
            .filter(|entry| entry.scope_key() == key && !entry.archived)
        {
            if entry.members.is_empty() {
                ids.push(entry.id.clone());
            } else {
                ids.extend(
                    entry
                        .members
                        .iter()
                        .filter(|member| !member.archived && !member.is_scratch)
                        .map(|member| member.id.clone()),
                );
            }
        }
        ids.sort();
        ids.dedup();
        ids
    }

    fn project_overrides_supported(&self, environment: &str) -> bool {
        if environment == "primary" {
            self.project_provider_overrides
        } else {
            self.linked
                .get(environment)
                .is_some_and(|linked| linked.config.project_provider_overrides)
        }
    }

    fn can_write_project_override(&self, environment: &str, cx: &App) -> bool {
        let ctx = self.ctx(cx);
        ctx.in_project
            && ctx.environment == environment
            && self.project_overrides_supported(environment)
            && !self.scoped_project_ids(environment, cx).is_empty()
            && self.environment_settings(environment).is_some()
            && self.sender_for(environment).is_some()
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .find(|candidate| candidate.id == environment)
                .is_some_and(|candidate| {
                    candidate.connected
                        && candidate.permission.grants(ScopeRequirement::SettingsWrite)
                })
    }

    /// `(override, effective, can_write)` for the project-scope enable switch.
    fn project_override_state(
        &self,
        environment: &str,
        instance: &InstanceRow,
        cx: &App,
    ) -> Option<(Option<bool>, bool, bool)> {
        if !self.project_overrides_supported(environment) || !self.ctx(cx).in_project {
            return None;
        }
        let project_ids = self.scoped_project_ids(environment, cx);
        if project_ids.is_empty() {
            return None;
        }
        let settings = self.environment_settings(environment)?;
        let value = crate::settings_provider_overrides::override_value(
            settings,
            &project_ids,
            &instance.id,
        );
        let effective = crate::settings_provider_overrides::effective_enabled(
            settings,
            &project_ids,
            &instance.id,
            instance.enabled,
            &instance.driver,
        );
        Some((
            value,
            effective,
            self.can_write_project_override(environment, cx),
        ))
    }

    fn set_project_override(
        &mut self,
        environment: &str,
        instance_id: &str,
        value: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if !self.can_write_project_override(environment, cx) {
            return;
        }
        let project_ids = self.scoped_project_ids(environment, cx);
        let Some(settings) = self.environment_settings(environment).cloned() else {
            return;
        };
        let patch =
            crate::settings_provider_overrides::patch(&settings, &project_ids, instance_id, value);
        let _ = self.write_environment_settings_patch(
            environment,
            patch,
            "Could not update provider override",
            cx,
        );
    }

    fn can_enable(&self, instance: &InstanceRow) -> bool {
        instance.driver != "grok" && (instance.enabled || self.enable_lock(instance).is_none())
    }

    fn set_enabled(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        let Some(instance) = self.instances.iter().find(|row| row.id == id).cloned() else {
            return;
        };
        if enabled && !self.can_enable(&instance) {
            return;
        }
        let mut stored = self.base_of(&instance);
        if let Some(object) = stored.as_object_mut() {
            object.insert("enabled".into(), json!(enabled));
        }
        let _ = self.write(id, stored, cx);
    }

    fn commit_name(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let typed = self.display_name.read(cx).value().trim().to_owned();
        let mut stored = self.base_of(&instance);
        let current = stored["displayName"].as_str().unwrap_or("").to_owned();
        if typed == current {
            return;
        }
        if let Some(object) = stored.as_object_mut() {
            if typed.is_empty() {
                object.remove("displayName");
            } else {
                object.insert("displayName".into(), json!(typed));
            }
        }
        let _ = self.write(&instance.id, stored, cx);
    }

    fn set_accent(&mut self, color: String, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        if !self.action_editable(&instance, cx) {
            return;
        }
        let stored = self.base_of(&instance);
        let next = model::with_accent_color(&stored, &color);
        if next == stored {
            return;
        }
        let _ = self.write(&instance.id, next, cx);
    }

    fn set_usage_access(&mut self, allowed: bool, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let mut stored = self.base_of(&instance);
        if let Some(object) = stored.as_object_mut() {
            object.insert(
                "usageAccess".into(),
                json!(if allowed { "allowed" } else { "denied" }),
            );
        }
        let _ = self.write(&instance.id, stored, cx);
    }

    fn variable(&self, row: &Row, cx: &App) -> Variable {
        let mut variable = row.base.clone();
        variable.name = row.name.read(cx).value().to_string();
        let field = row.field.read(cx);
        let content = match field.secret() {
            Some((provider, reference)) => Content::Secret {
                provider,
                reference,
            },
            None => Content::Text(field.typed(cx)),
        };
        if content == variable.content {
            return variable;
        }
        match content {
            Content::Secret {
                provider,
                reference,
            } => variable.with_secret(Some((provider, reference))),
            Content::Text(text)
                if text.is_empty() && matches!(variable.content, Content::Secret { .. }) =>
            {
                variable.with_secret(None)
            }
            Content::Text(text) => variable.with_text(text),
        }
    }

    /// Stores the rows (`publishRows`), unless one holds a bad name or nothing changed.
    fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let variables: Vec<Variable> = self.rows.iter().map(|row| self.variable(row, cx)).collect();
        let Some(published) = model::publish(&variables) else {
            return;
        };
        if published == self.last {
            return;
        }
        let mut stored = published.iter();
        for (row, variable) in self.rows.iter_mut().zip(&variables) {
            if model::valid_name(&variable.name)
                && let Some(next) = stored.next()
            {
                row.base = next.clone();
            }
        }
        let instance_value =
            model::with_variables(&self.base_of(&instance), &instance.driver, &published);
        self.last = published;
        let _ = self.write(&instance.id, instance_value, cx);
    }

    fn make_row(
        &mut self,
        variable: &Variable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let id = self.next_row;
        self.next_row += 1;
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("VARIABLE_NAME"));
        name.update(cx, |state, cx| {
            state.set_value(variable.name.clone(), window, cx)
        });
        let field = cx.new(|cx| SecretField::new(format!("provider-var-{id}"), "", window, cx));
        let sources = self.sources.clone();
        field.update(cx, |field, cx| {
            field.set_sources(&sources, cx);
            field.set_mono(true, cx);
            field.set_plain(!variable.sensitive, window, cx);
            let (secret, typed) = match &variable.content {
                Content::Secret {
                    provider,
                    reference,
                } => (Some((provider.clone(), reference.clone())), String::new()),
                Content::Text(text) => (None, text.clone()),
            };
            let configured = variable.is_redacted() && typed.is_empty() && secret.is_none();
            field.show(secret, configured, &typed, window, cx);
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &name,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::Blur | InputEvent::PressEnter { .. } => this.commit(cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &field,
                window,
                move |this, _, event: &SecretEvent, _, cx| match event {
                    SecretEvent::Commit => this.commit(cx),
                    SecretEvent::Check(provider, reference) => {
                        this.check(id, provider, reference, cx)
                    }
                    SecretEvent::Changed | SecretEvent::Submit => cx.notify(),
                },
            ),
        ];
        Row {
            id,
            name,
            field,
            base: variable.clone(),
            _subscriptions: subscriptions,
        }
    }

    fn check(&mut self, row: u64, provider: &str, reference: &str, cx: &mut Context<Self>) {
        if !self.can_check_secret_source(cx) {
            return;
        }
        self.checks.retain(|_, pending| pending.row != row);
        let payload = crate::secret_source::check_payload(provider, reference);
        match self.send(Call::CheckSecretSource, payload) {
            Some(token) => {
                self.checks.insert(
                    token,
                    VariableCheck {
                        row,
                        provider: provider.to_owned(),
                        reference: reference.to_owned(),
                    },
                );
            }
            None => {
                if let Some(row) = self.rows.iter().find(|r| r.id == row) {
                    row.field.update(cx, |field, cx| {
                        field.set_check(Check::Failed(tr("Could not reach the server.")), cx)
                    });
                }
            }
        }
    }

    fn can_check_secret_source(&self, cx: &App) -> bool {
        self.secret_check_supported
            && self.scope_allows_write("primary", cx)
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .any(|environment| {
                    environment.id == "primary"
                        && environment.connected
                        && environment
                            .permission
                            .grants(ScopeRequirement::ProvidersManage)
                        && environment
                            .permission
                            .grants(ScopeRequirement::SettingsWrite)
                })
    }

    /// Loads the selected instance's variables when it changed, or the stored ones differ from
    /// what this panel last stored.
    fn ensure_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            self.rows.clear();
            self.rows_for = None;
            self.setup_fields.clear();
            self.clear_runtime_args();
            return;
        };
        let stored_instance = self.base_of(&instance);
        let stored = model::decode_variables(&stored_instance, &instance.driver);
        let switched = self.rows_for.as_deref() != Some(instance.id.as_str()) || self.reseed;
        let stale = switched || (self.pending.is_empty() && stored != self.last);
        if !stale {
            return;
        }
        if switched {
            self.config_checks.clear();
            self.make_runtime(&instance.driver, &stored_instance, window, cx);
            self.make_setup_fields(&instance.driver, &stored_instance, window, cx);
        }
        self.reseed = false;
        self.rows_for = Some(instance.id.clone());
        self.checks.clear();
        let rows: Vec<Row> = stored
            .iter()
            .map(|variable| self.make_row(variable, window, cx))
            .collect();
        self.rows = rows;
        self.last = stored;
        let label = stored_instance["displayName"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        self.display_name
            .update(cx, |state, cx| state.set_value(label, window, cx));
        let accent = stored_instance["accentColor"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        self.accent
            .update(cx, |picker, cx| picker.set_value(&accent, window, cx));
    }

    fn make_runtime(
        &mut self,
        driver: &str,
        stored: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.runtime.clear();
        self.runtime_secrets.clear();
        self.runtime_rejected = None;
        self.runtime_menu = None;
        let mut subscriptions = Vec::new();
        for spec in model::runtime_fields(driver) {
            let key = spec.key;
            if spec.secret {
                let field = cx
                    .new(|cx| SecretField::new(format!("provider-runtime-{key}"), "", window, cx));
                let saved = model::runtime_secret_saved(stored, key);
                field.update(cx, |field, cx| {
                    field.set_sources(&self.sources, cx);
                    field.set_mono(true, cx);
                    field.set_placeholder(spec.placeholder);
                    field.load(&saved, window, cx);
                });
                subscriptions.push(cx.subscribe_in(
                    &field,
                    window,
                    move |this, _, event: &SecretEvent, window, cx| match event {
                        SecretEvent::Commit => this.commit_runtime_secret(key, window, cx),
                        SecretEvent::Check(provider, reference) => {
                            this.check_config_secret(key, true, provider, reference, cx)
                        }
                        SecretEvent::Changed | SecretEvent::Submit => cx.notify(),
                    },
                ));
                self.runtime_secrets.push((key, field));
                continue;
            }
            if spec.control == model::Control::Select {
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(spec.placeholder));
            let value = model::runtime_value(stored, spec.key);
            input.update(cx, |state, cx| state.set_value(value, window, cx));
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        this.commit_runtime(key, cx)
                    }
                    _ => {}
                },
            ));
            self.runtime.push((key, input));
        }
        self._runtime_subscriptions = subscriptions;
    }

    /// Whether the stored instance is a local ACP Registry instance with literal arguments.
    fn acp_local_for(stored: &Value, driver: &str) -> bool {
        if driver != model::ACP_REGISTRY_DRIVER {
            return false;
        }
        model::runtime_fields(driver)
            .iter()
            .find(|spec| spec.key == "source")
            .is_some_and(|source| model::runtime_select_value(stored, source) == "local")
    }

    /// Whether the instance's `commandArgs` config key is locked by the environment's policy.
    fn argument_locked(&self, environment: &str, instance: &InstanceRow) -> bool {
        self.environment_policy(environment)
            .and_then(|policy| policy.instance_locks(&instance.driver))
            .is_some_and(|locks| locks.config_keys.contains("commandArgs"))
    }

    fn clear_runtime_args(&mut self) {
        self.runtime_args.clear();
        self._runtime_args_subscriptions.clear();
        self.runtime_args_scope = None;
        self.last_args = Vec::new();
    }

    fn runtime_arg_values(&self, cx: &App) -> Vec<String> {
        self.runtime_args
            .iter()
            .map(|input| input.read(cx).value().to_string())
            .collect()
    }

    /// Rebuilds the argument inputs when the scope or the stored arguments changed.
    fn sync_argument_inputs(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.environment_settings(environment).cloned() else {
            self.clear_runtime_args();
            return;
        };
        let stored = model::base_instance(&settings, &instance.id, &instance.driver);
        let stored_args = model::command_args(&stored);
        let scope_matches = self.runtime_args_scope.as_ref()
            == Some(&(environment.to_owned(), instance.id.clone()));
        if scope_matches && self.last_args == stored_args {
            return;
        }
        self.make_runtime_args(environment, instance, window, cx);
    }

    /// Builds the argument inputs for one local ACP Registry instance. Inputs are only created
    /// when the arguments are editable; the stored arguments are shown as a preview otherwise.
    fn make_runtime_args(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_runtime_args();
        self.runtime_args_scope = Some((environment.to_owned(), instance.id.clone()));
        let Some(settings) = self.environment_settings(environment).cloned() else {
            self.runtime_args_scope = None;
            return;
        };
        let stored = model::base_instance(&settings, &instance.id, &instance.driver);
        let stored_args = model::command_args(&stored);
        self.last_args = stored_args.clone();
        if !Self::acp_local_for(&stored, &instance.driver) {
            return;
        }
        if self.argument_locked(environment, instance) {
            return;
        }
        for (index, arg) in stored_args.iter().enumerate() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Argument"));
            input.update(cx, |state, cx| state.set_value(arg.clone(), window, cx));
            let env = environment.to_owned();
            let id = instance.id.clone();
            let subscription =
                cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, _, cx| {
                    match event {
                        InputEvent::Blur | InputEvent::PressEnter { .. } => {
                            this.commit_runtime_arg_at(&env, &id, index, cx);
                        }
                        _ => {}
                    }
                });
            self._runtime_args_subscriptions.push(subscription);
            self.runtime_args.push(input);
        }
    }

    /// The environment the current scope point at and the instance the inputs were built for;
    /// a reply outside that pair is dropped.
    fn argument_scope_matches(&self, environment: &str, instance_id: &str, cx: &App) -> bool {
        if self.runtime_args_scope.as_ref()
            != Some(&(environment.to_owned(), instance_id.to_owned()))
        {
            return false;
        }
        self.current_scope_key(cx)
            .map(|key| key.environment)
            .as_deref()
            == Some(environment)
    }

    fn argument_editable(&self, environment: &str, cx: &App) -> bool {
        if environment == "primary" {
            let ctx = self.ctx(cx);
            ctx.editable && !ctx.in_project
        } else {
            self.can_manage_custom_models_for(environment, cx)
        }
    }

    fn commit_runtime_arg_at(
        &mut self,
        environment: &str,
        instance_id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.argument_scope_matches(environment, instance_id, cx) {
            return false;
        }
        let Some(instance) = self
            .environment_instances(environment)
            .and_then(|rows| rows.iter().find(|row| row.id == instance_id))
            .cloned()
        else {
            return false;
        };
        let Some(settings) = self.environment_settings(environment).cloned() else {
            return false;
        };
        let stored = model::base_instance(&settings, instance_id, &instance.driver);
        if !Self::acp_local_for(&stored, &instance.driver) {
            return false;
        }
        if self.argument_locked(environment, &instance) {
            return false;
        }
        let new_args = self.runtime_arg_values(cx);
        if index >= new_args.len() {
            return false;
        }
        if new_args == model::command_args(&stored) {
            return true;
        }
        if !self.argument_editable(environment, cx) {
            return false;
        }
        let next = model::with_command_args(&stored, &new_args);
        let token = if environment == "primary" {
            self.write(instance_id, next, cx)
        } else {
            self.write_linked_instance(environment, instance_id, next, Default::default(), cx)
        };
        if token.is_some() {
            self.last_args = new_args;
            true
        } else {
            false
        }
    }

    fn add_runtime_arg(
        &mut self,
        environment: &str,
        instance_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.argument_scope_matches(environment, instance_id, cx) {
            return;
        }
        let Some(instance) = self
            .environment_instances(environment)
            .and_then(|rows| rows.iter().find(|row| row.id == instance_id))
            .cloned()
        else {
            return;
        };
        let Some(settings) = self.environment_settings(environment).cloned() else {
            return;
        };
        let stored = model::base_instance(&settings, instance_id, &instance.driver);
        if !Self::acp_local_for(&stored, &instance.driver) {
            return;
        }
        if self.argument_locked(environment, &instance) {
            return;
        }
        if !self.argument_editable(environment, cx) {
            return;
        }
        self.sync_argument_inputs(environment, &instance, window, cx);
        let mut new_args = self.runtime_arg_values(cx);
        new_args.push(String::new());
        let next = model::with_command_args(&stored, &new_args);
        let token = if environment == "primary" {
            self.write(instance_id, next, cx)
        } else {
            self.write_linked_instance(environment, instance_id, next, Default::default(), cx)
        };
        if token.is_none() {
            return;
        }
        self.last_args = new_args.clone();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Argument"));
        let env = environment.to_owned();
        let id = instance_id.to_owned();
        let index = new_args.len() - 1;
        self._runtime_args_subscriptions.push(cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    this.commit_runtime_arg_at(&env, &id, index, cx);
                }
                _ => {}
            },
        ));
        self.runtime_args.push(input);
        cx.notify();
    }

    fn remove_runtime_arg(
        &mut self,
        environment: &str,
        instance_id: &str,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.argument_scope_matches(environment, instance_id, cx) {
            return;
        }
        let Some(instance) = self
            .environment_instances(environment)
            .and_then(|rows| rows.iter().find(|row| row.id == instance_id))
            .cloned()
        else {
            return;
        };
        let Some(settings) = self.environment_settings(environment).cloned() else {
            return;
        };
        let stored = model::base_instance(&settings, instance_id, &instance.driver);
        if !Self::acp_local_for(&stored, &instance.driver) {
            return;
        }
        if self.argument_locked(environment, &instance) {
            return;
        }
        if !self.argument_editable(environment, cx) {
            return;
        }
        self.sync_argument_inputs(environment, &instance, window, cx);
        let mut new_args = self.runtime_arg_values(cx);
        if index >= new_args.len() {
            return;
        }
        new_args.remove(index);
        let next = model::with_command_args(&stored, &new_args);
        let token = if environment == "primary" {
            self.write(instance_id, next, cx)
        } else {
            self.write_linked_instance(environment, instance_id, next, Default::default(), cx)
        };
        if token.is_none() {
            return;
        }
        self.make_runtime_args(environment, &instance, window, cx);
        cx.notify();
    }

    /// The literal-arguments row for a local ACP Registry instance: inputs and a remove per
    /// argument, a preview of the stored arguments when locked.
    fn arguments_row(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(settings) = self.environment_settings(environment).cloned() else {
            return None;
        };
        let stored = model::base_instance(&settings, &instance.id, &instance.driver);
        if !Self::acp_local_for(&stored, &instance.driver) {
            self.clear_runtime_args();
            return None;
        }
        let locked = self.argument_locked(environment, instance);
        let theme = Tokens::of(cx);
        let disabled = !editable || locked;
        let mut description = v_flex()
            .gap_1()
            .child(tr("One literal argument per row, in launch order."));
        if locked {
            self.clear_runtime_args();
            let reason = self
                .environment_policy(environment)
                .and_then(|policy| policy.instance_locks(&instance.driver))
                .map(|locks| locks.reason)
                .unwrap_or_default();
            description = description.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(reason),
            );
            let preview = v_flex()
                .gap_1()
                .children(model::command_args(&stored).into_iter().map(|arg| {
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(arg)
                        .into_any_element()
                }))
                .into_any_element();
            return Some(
                row_with_preview(
                    tr("Arguments"),
                    description,
                    None,
                    div().into_any_element(),
                    preview,
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        self.sync_argument_inputs(environment, instance, window, cx);
        let mut input_rows = Vec::new();
        for (index, input) in self.runtime_args.iter().enumerate() {
            let input = input.clone();
            let remove_id = format!("provider-arg-{index}-remove");
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            input_rows.push(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(224.))
                            .child(sm_field(&input, true, false, disabled, window, cx)),
                    )
                    .child(
                        icon_button(
                            SharedString::from(remove_id.clone()),
                            Variant::GhostDestructive,
                            !disabled,
                            cx,
                        )
                        .size(px(20.))
                        .tooltip(tooltip(tr("Remove argument")))
                        .child(Icon::new(Icons::X).size(px(12.)))
                        .debug_selector(move || remove_id.clone())
                        .on_click(move |_, window, cx| {
                            let env = env.clone();
                            let id = id.clone();
                            view.update(cx, |this, cx| {
                                this.remove_runtime_arg(&env, &id, index, window, cx);
                            });
                        })
                        .into_any_element(),
                    )
                    .into_any_element(),
            );
        }
        let add_env = environment.to_owned();
        let add_id = instance.id.clone();
        let view = cx.entity();
        let add = xs_button("provider-arg-add", Variant::Outline, !disabled, cx)
            .tooltip(tooltip(tr("Add argument")))
            .child(Icon::new(Icons::Plus).size(px(12.)))
            .debug_selector(|| "provider-arg-add".to_owned())
            .on_click(move |_, window, cx| {
                let env = add_env.clone();
                let id = add_id.clone();
                view.update(cx, |this, cx| {
                    this.add_runtime_arg(&env, &id, window, cx);
                });
            })
            .into_any_element();
        let control = v_flex()
            .gap_1()
            .children(input_rows)
            .child(h_flex().w(px(288.)).justify_end().child(add))
            .into_any_element();
        Some(row(tr("Arguments"), description, None, control, self.wide, cx).into_any_element())
    }

    fn make_setup_fields(
        &mut self,
        driver: &str,
        stored: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.setup_fields.clear();
        for spec in model::environment_fields(driver) {
            let name = spec.name;
            let field =
                cx.new(|cx| SecretField::new(format!("provider-env-{name}"), "", window, cx));
            let saved = model::environment_field_saved(stored, name);
            field.update(cx, |field, cx| {
                field.set_sources(&self.sources, cx);
                field.set_mono(true, cx);
                field.set_placeholder(spec.placeholder);
                field.load(&saved, window, cx);
            });
            let subscription = cx.subscribe_in(
                &field,
                window,
                move |this, _, event: &SecretEvent, window, cx| match event {
                    SecretEvent::Commit => this.commit_setup_field(name, window, cx),
                    SecretEvent::Check(provider, reference) => {
                        this.check_config_secret(name, false, provider, reference, cx)
                    }
                    SecretEvent::Changed | SecretEvent::Submit => cx.notify(),
                },
            );
            self.setup_fields.push(SetupField {
                spec: *spec,
                field,
                _subscription: subscription,
            });
        }
    }

    fn commit_runtime(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let Some(spec) = model::runtime_fields(&instance.driver)
            .iter()
            .find(|spec| spec.key == key)
        else {
            return;
        };
        let Some(input) = self
            .runtime
            .iter()
            .find(|(field, _)| *field == key)
            .map(|(_, input)| input.clone())
        else {
            return;
        };
        let raw = input.read(cx).value().to_string();
        let typed = raw.trim().to_owned();
        let stored = self.base_of(&instance);
        let clears = spec.clear_when_empty && typed.is_empty();
        if !clears && spec.accepts.is_some_and(|accepts| !accepts(&raw)) {
            self.runtime_rejected = Some(key);
            cx.notify();
            return;
        }
        self.runtime_rejected = None;
        if model::runtime_value(&stored, key) == typed {
            return;
        }
        let _ = self.write(
            &instance.id,
            model::with_runtime_field(&stored, spec, &typed),
            cx,
        );
    }

    fn commit_runtime_secret(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let Some(field) = self
            .runtime_secrets
            .iter()
            .find(|(field_key, _)| *field_key == key)
            .map(|(_, field)| field.clone())
        else {
            return;
        };
        let submission = field.read(cx).submission(cx);
        let stored = self.base_of(&instance);
        if model::runtime_secret_matches(&stored, key, &submission) {
            return;
        }
        let next = model::with_runtime_secret(&stored, key, submission);
        let saved = model::runtime_secret_saved(&next, key);
        if let Some(field) = self
            .runtime_secrets
            .iter()
            .find(|(field_key, _)| *field_key == key)
            .map(|(_, field)| field.clone())
        {
            field.update(cx, |field, cx| field.load(&saved, window, cx));
        }
        let _ = self.write(&instance.id, next, cx);
    }

    fn clear_runtime_secret(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let stored = self.base_of(&instance);
        if model::runtime_secret_matches(&stored, key, &None) {
            return;
        }
        if let Some(field) = self
            .runtime_secrets
            .iter()
            .find(|(field_key, _)| *field_key == key)
            .map(|(_, field)| field.clone())
        {
            field.update(cx, |field, cx| field.clear(window, cx));
        }
        let _ = self.write(
            &instance.id,
            model::with_runtime_secret(&stored, key, None),
            cx,
        );
    }

    fn commit_setup_field(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let Some(setup) = self
            .setup_fields
            .iter()
            .find(|setup| setup.spec.name == name)
        else {
            return;
        };
        let submission = setup.field.read(cx).submission(cx);
        let stored = self.base_of(&instance);
        if model::environment_field_matches(&stored, name, &submission) {
            return;
        }
        let next = model::with_environment_field(&stored, &setup.spec, submission);
        let saved = model::environment_field_saved(&next, name);
        if let Some(field) = self
            .setup_fields
            .iter()
            .find(|setup| setup.spec.name == name)
            .map(|setup| setup.field.clone())
        {
            field.update(cx, |field, cx| field.load(&saved, window, cx));
        }
        let _ = self.write(&instance.id, next, cx);
    }

    fn clear_setup_field(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let Some(setup) = self
            .setup_fields
            .iter()
            .find(|setup| setup.spec.name == name)
        else {
            return;
        };
        let stored = self.base_of(&instance);
        if model::environment_entry(&stored, name).is_none() {
            return;
        }
        let next = model::with_environment_field(&stored, &setup.spec, None);
        if let Some(setup) = self
            .setup_fields
            .iter()
            .find(|setup| setup.spec.name == name)
        {
            setup.field.update(cx, |field, cx| field.clear(window, cx));
        }
        let _ = self.write(&instance.id, next, cx);
    }

    fn check_config_secret(
        &mut self,
        key: &'static str,
        runtime: bool,
        provider: &str,
        reference: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.can_check_secret_source(cx) {
            return;
        }
        let payload = crate::secret_source::check_payload(provider, reference);
        match self.send(Call::CheckSecretSource, payload) {
            Some(token) => {
                self.config_checks.insert(token, (key, runtime));
            }
            None => {
                let state = Check::Failed(tr("Could not reach the server."));
                self.set_config_check(key, runtime, state, cx);
            }
        }
    }

    fn set_config_check(
        &self,
        key: &'static str,
        runtime: bool,
        state: Check,
        cx: &mut Context<Self>,
    ) {
        if runtime {
            if let Some(field) = self
                .runtime_secrets
                .iter()
                .find(|(field_key, _)| *field_key == key)
                .map(|(_, field)| field.clone())
            {
                field.update(cx, |field, cx| field.set_check(state, cx));
            }
        } else if let Some(setup) = self
            .setup_fields
            .iter()
            .find(|setup| setup.spec.name == key)
        {
            setup
                .field
                .update(cx, |field, cx| field.set_check(state, cx));
        }
    }

    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let scope = self.ctx(cx);
        if !scope.editable || scope.in_project {
            return;
        }
        self.confirm = None;
        let previous = self.settings.clone();
        model::forget_instance(&mut self.settings, id);
        match self.send(Call::UpdateSettings, model::remove_payload(id)) {
            Some(token) => {
                self.pending.insert(token, previous);
                if self.selected.as_deref() == Some(id) {
                    self.selected = None;
                }
            }
            None => self.settings = previous,
        }
        cx.notify();
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.setup_target.is_some() {
            self.setup_target = None;
        }
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        let changed = self
            .selected_instance(cx)
            .is_none_or(|instance| instance.id != id);
        self.selected = Some(id);
        if changed {
            self.models.reset();
        }
        cx.notify();
    }

    fn add_variable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.make_row(&Variable::blank(), window, cx);
        let focus = row.name.read(cx).focus_handle(cx);
        self.rows.push(row);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn remove_variable(&mut self, id: u64, cx: &mut Context<Self>) {
        self.rows.retain(|row| row.id != id);
        self.commit(cx);
        cx.notify();
    }

    fn toggle_sensitive(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.rows.iter().position(|row| row.id == id) else {
            return;
        };
        let current = self.variable(&self.rows[index], cx);
        if current.is_redacted() {
            return;
        }
        let next = current.clone().with_sensitive(!current.sensitive);
        let plain = !next.sensitive;
        self.rows[index].base = next;
        self.rows[index]
            .field
            .update(cx, |field, cx| field.set_plain(plain, window, cx));
        self.commit(cx);
        cx.notify();
    }

    fn status_line(instance: &InstanceRow) -> String {
        Self::editor_status(instance)
    }

    /// `inlineStatusDetail`: a compatibility state replaces the server's own detail.
    fn inline_detail(instance: &InstanceRow) -> Option<String> {
        if instance.enabled
            && let Some(compatibility) = instance.compatibility_advisory.as_ref()
        {
            match compatibility.status.as_str() {
                "broken" => return Some(tr("Incompatible")),
                "unsupported" => return Some(tr("Unsupported")),
                "graceful" => return Some(tr("Limited support")),
                _ => {}
            }
        }
        let (_, detail) = instance.status_summary();
        detail
    }

    /// The list row's summary: only warning/error rows carry the detail inline.
    fn list_status(instance: &InstanceRow) -> String {
        if let Some(update) = instance.update_state.as_ref()
            && matches!(update.status.as_str(), "queued" | "running")
        {
            let progress = update
                .message
                .as_deref()
                .filter(|message| !message.is_empty())
                .unwrap_or("Starting update");
            return format!("Updating \u{b7} {progress}");
        }
        let (headline, detail) = instance.status_summary();
        let needs_attention = matches!(instance.status_key(), "warning" | "error");
        if !needs_attention {
            return headline;
        }
        match Self::inline_detail(instance)
            .or(detail)
            .filter(|detail| !detail.is_empty())
        {
            Some(detail) => format!("{headline} \u{b7} {detail}"),
            None => headline,
        }
    }

    /// The editor's status row, which also names the authenticated account.
    fn editor_status(instance: &InstanceRow) -> String {
        let email = instance.auth.email.as_deref().map(str::trim).unwrap_or("");
        let mut parts = Vec::new();
        if instance.enabled && instance.auth.status == "authenticated" && !email.is_empty() {
            parts.push(format!("Authenticated as {email}"));
            if let Some(label) = instance.auth_label() {
                parts.push(label);
            }
        } else {
            let (headline, _) = instance.status_summary();
            parts.push(headline);
        }
        if let Some(detail) = Self::inline_detail(instance).filter(|detail| !detail.is_empty()) {
            parts.push(detail);
        }
        parts.join(" \u{b7} ")
    }

    fn status_color(instance: &InstanceRow) -> Option<u32> {
        if instance
            .update_state
            .as_ref()
            .is_some_and(|update| matches!(update.status.as_str(), "queued" | "running"))
        {
            return None;
        }
        match instance.status_key() {
            "error" => Some(0xef4444),
            "warning" => Some(0xeab308),
            _ => None,
        }
    }

    fn badge_chip(label: String, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        div()
            .flex_shrink_0()
            .px(px(6.))
            .py(px(1.))
            .rounded(px(4.))
            .border_1()
            .border_color(theme.border)
            .text_size(px(10.))
            .line_height(px(14.))
            .text_color(theme.muted_foreground)
            .child(label)
            .into_any_element()
    }

    fn advisory_chip(advisory: &Advisory, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let color = if advisory.strong {
            theme.destructive
        } else {
            theme.muted_foreground
        };
        div()
            .flex_shrink_0()
            .text_size(px(10.))
            .line_height(px(14.))
            .text_color(color)
            .child(advisory.title.clone())
            .into_any_element()
    }
}

impl ProvidersPanel {
    fn list_row(
        &self,
        instance: &InstanceRow,
        selected: bool,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let id = instance.id.clone();
        let name = instance.mark.display_name.clone();
        let project = self.project_override_state(&self.ctx(cx).environment, instance, cx);
        let enabled = project
            .as_ref()
            .map(|(_, effective, _)| *effective)
            .unwrap_or(instance.enabled);
        let can_enable = self.can_enable(instance);
        let toggle = {
            let (view, id) = (view.clone(), id.clone());
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let id = id.clone();
                view.update(cx, |this, cx| this.set_enabled(&id, !enabled, cx))
            })
        };
        let control = if let Some((override_value, effective, can_write)) = project {
            let can_turn_on = instance.driver != "grok" && (effective || can_enable);
            let writable = can_write && can_turn_on;
            let environment = self.ctx(cx).environment;
            let toggle = {
                let view = view.clone();
                let id = instance.id.clone();
                Rc::new(move |_: &mut Window, cx: &mut App| {
                    view.update(cx, |this, cx| {
                        this.set_project_override(&environment, &id, Some(!effective), cx)
                    })
                })
            };
            let reset = (override_value.is_some() && can_write).then(|| {
                icon_button(
                    format!("provider-override-reset-{id}"),
                    Variant::GhostMuted,
                    true,
                    cx,
                )
                .size(px(20.))
                .tooltip(tooltip(tr("Reset to the device setting")))
                .debug_selector({
                    let id = id.clone();
                    move || format!("provider-override-reset-{id}")
                })
                .child(Icon::new(Icons::Undo2).size(px(12.)))
                .on_click({
                    let environment = self.ctx(cx).environment;
                    let id = instance.id.clone();
                    let view = view.clone();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.set_project_override(&environment, &id, None, cx)
                        })
                    }
                })
                .into_any_element()
            });
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .child(div().text_xs().text_color(theme.muted_foreground).child(
                    if override_value.is_some() {
                        "Project"
                    } else {
                        "Device"
                    },
                ))
                .children(reset)
                .child(
                    div()
                        .when(!writable, |control| control.opacity(0.64))
                        .child(switch(
                            SharedString::from(format!("provider-enabled-{id}")),
                            effective,
                            if writable {
                                toggle
                            } else {
                                Rc::new(|_: &mut Window, _: &mut App| {})
                            },
                            window,
                            cx,
                        )),
                )
                .into_any_element()
        } else {
            let switch_enabled = editable && can_enable;
            div()
                .flex_shrink_0()
                .when(!switch_enabled, |control| control.opacity(0.64))
                .child(switch(
                    SharedString::from(format!("provider-enabled-{id}")),
                    enabled,
                    if switch_enabled {
                        toggle
                    } else {
                        Rc::new(|_: &mut Window, _: &mut App| {})
                    },
                    window,
                    cx,
                ))
                .into_any_element()
        };
        let version = instance.version_label().map(|version| {
            div()
                .flex_shrink_0()
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .child(version)
                .into_any_element()
        });
        let advisory = instance.advisory();
        let advisory_chip = advisory
            .as_ref()
            .map(|advisory| Self::advisory_chip(advisory, cx));
        let status_color = Self::status_color(instance);
        let update_control = (editable
            && self.driver_allowed(&instance.driver)
            && !instance.update_active()
            && !self.update_pending(&instance.id))
        .then(|| instance.update_action())
        .flatten()
        .map(|action| {
            let view = cx.entity();
            let instance_id = instance.id.clone();
            icon_button(
                SharedString::from(format!("provider-row-update-{}", instance.id)),
                Variant::GhostMuted,
                true,
                cx,
            )
            .size(px(20.))
            .tooltip(tooltip(action.label()))
            .debug_selector({
                let id = instance.id.clone();
                move || format!("provider-row-update-{id}")
            })
            .child(Icon::new(Icons::CircleArrowUp).size(px(12.)))
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.start_update(&instance_id, Some(&action), cx)
                });
            })
            .into_any_element()
        });
        h_flex()
            .id(SharedString::from(format!("provider-row-{id}")))
            .min_h(px(72.))
            .items_center()
            .gap_3()
            .px_3()
            .py_3()
            .cursor_pointer()
            .when(selected, |row| row.bg(theme.foreground.opacity(0.06)))
            .hover(move |row| row.bg(theme.foreground.opacity(0.04)))
            .on_click({
                let id = id.clone();
                move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| this.select(id, cx))
                }
            })
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .items_start()
                    .gap_3()
                    .when(!enabled && !selected, |left| left.opacity(0.6))
                    .child(
                        div()
                            .pt(px(2.))
                            .child(provider_mark(&instance.mark, 1., cx)),
                    )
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
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(name),
                                    )
                                    .children(version)
                                    .children(advisory_chip),
                            )
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_start()
                                    .gap(px(6.))
                                    .children(status_color.map(|color| {
                                        div()
                                            .mt(px(5.))
                                            .size(px(6.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(gpui::rgb(color))
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .line_height(px(16.))
                                            .text_color(theme.muted_foreground)
                                            .child(Self::list_status(instance)),
                                    ),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .children(update_control)
                    .child(control),
            )
            .into_any_element()
    }

    fn variable_row(
        &self,
        row: &Row,
        editable: bool,
        locked: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editable = editable && locked.is_none();
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let variable = self.variable(row, cx);
        let redacted = variable.is_redacted();
        let invalid = !variable.name.trim().is_empty() && !model::valid_name(&variable.name);
        let row_id = row.id;
        let sensitive = variable.sensitive;
        let reference = row.field.read(cx).is_reference();
        let shown = if variable.name.trim().is_empty() {
            "variable".to_owned()
        } else {
            variable.name.trim().to_owned()
        };
        let remove = icon_button(
            SharedString::from(format!("provider-var-remove-{row_id}")),
            Variant::GhostDestructive,
            editable,
            cx,
        )
        .size(px(20.))
        .tooltip(tooltip(format!("Remove environment variable {shown}")))
        .child(Icon::new(Icons::X).size(px(12.)))
        .on_click({
            let view = view.clone();
            move |_, _, cx| view.update(cx, |this, cx| this.remove_variable(row_id, cx))
        });
        let lock = (!reference).then(|| {
            let enabled = editable && !redacted;
            let button = icon_button(
                SharedString::from(format!("provider-var-sensitive-{row_id}")),
                Variant::GhostMuted,
                enabled,
                cx,
            )
            .size(px(20.))
            .tooltip(tooltip(if sensitive {
                "Sensitive, stored separately"
            } else {
                "Plain text"
            }))
            .child(
                Icon::new(if sensitive {
                    Icons::Lock
                } else {
                    Icons::LockOpen
                })
                .size(px(12.)),
            );
            if enabled {
                let view = view.clone();
                button
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.toggle_sensitive(row_id, window, cx))
                    })
                    .into_any_element()
            } else {
                button.into_any_element()
            }
        });
        let can_check = self.can_check_secret_source(cx);
        let (select, value) = row.field.update(cx, |field, cx| {
            field.set_disabled(!editable, cx);
            field.set_check_access(self.secret_check_supported, can_check, cx);
            let select = field.has_source().then(|| field.select(cx));
            (select, field.value_element(lock, window, cx))
        });
        v_flex()
            .gap_2()
            .p_2()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(sm_field(
                        &row.name,
                        true,
                        invalid,
                        !editable || redacted,
                        window,
                        cx,
                    )))
                    .children(select)
                    .child(remove),
            )
            .child(value)
            .children(locked.map(|reason| {
                div()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.muted_foreground)
                    .child(reason)
                    .into_any_element()
            }))
            .into_any_element()
    }

    fn variables(&self, editable: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let locks = self
            .selected_instance(cx)
            .and_then(|instance| self.locks(&instance.driver));
        let whole_locked = locks.as_ref().is_some_and(|locks| locks.whole_environment);
        let any_redacted = self
            .rows
            .iter()
            .any(|row| self.variable(row, cx).is_redacted());
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .map(|row| {
                let name = self.variable(row, cx).name.trim().to_owned();
                let locked = locks.as_ref().and_then(|locks| {
                    (locks.whole_environment || locks.environment_names.contains(&name))
                        .then(|| locks.reason.clone())
                });
                self.variable_row(row, editable && !whole_locked, locked, window, cx)
            })
            .collect();
        let can_add = editable && !whole_locked;
        let add = button("provider-var-add", Variant::Outline, can_add, cx)
            .h(px(24.))
            .px(px(7.))
            .gap(px(4.))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(Icon::new(Icons::Plus).size(px(12.)))
            .child(tr("Add variable"))
            .when(can_add, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.add_variable(window, cx)))
            });
        v_flex()
            .gap_3()
            .px_4()
            .py_3()
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap_4()
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(tr("Variables")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .line_height(px(16.))
                                    .text_color(theme.muted_foreground)
                                    .child(tr(
                                        "API keys, base URLs, and other per-instance CLI settings.",
                                    )),
                            ),
                    )
                    .child(add),
            )
            .children(rows)
            .child(note(
                if any_redacted {
                    format!("{SENSITIVE_NOTE}{REDACTED_NOTE}")
                } else {
                    SENSITIVE_NOTE.to_owned()
                },
                cx,
            ))
            .into_any_element()
    }

    fn linked_editor(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editable = self.can_manage_custom_models_for(environment, cx);
        self.ensure_setup_session(environment, instance, cx);
        let models = self.models_section_for(environment, instance, editable, window, cx);
        let setup = self
            .codex_account_section(environment, instance, editable, window, cx)
            .or_else(|| self.setup_section(environment, instance, editable, false, window, cx));
        let runtime = self.managed_codex_runtime(environment, instance, cx);
        let sessions = self.sessions_sections(environment, instance, window, cx);
        let mut sections = Vec::new();
        if let Some(args_row) = self.arguments_row(environment, instance, editable, window, cx) {
            sections
                .push(section(tr("Runtime"), flat_group(vec![args_row], cx)).into_any_element());
        }
        v_flex()
            .gap_6()
            .children(setup)
            .children(runtime)
            .children(self.grok_account_note(instance, editable, cx))
            .children(sections)
            .children(sessions)
            .child(section(tr("Models"), models))
            .into_any_element()
    }

    fn grok_account_note(
        &self,
        instance: &InstanceRow,
        editable: bool,
        cx: &App,
    ) -> Option<AnyElement> {
        (editable
            && instance.driver == "cursor"
            && instance.setup.as_ref().is_some_and(|setup| {
                !setup.can_authenticate && !setup.can_install
            }))
        .then(|| {
            div()
                .debug_selector(|| "provider-grok-account-note".to_owned())
                .child(row(
                    tr("Grok Build account"),
                    tr("Using CURSOR_API_KEY. Remove it from this provider's environment to use browser sign-in."),
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                ))
                .into_any_element()
        })
    }

    fn editor(
        &mut self,
        instance: &InstanceRow,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wide = self.wide;
        let theme = Tokens::of(cx);
        self.accent
            .update(cx, |picker, cx| picker.set_disabled(!editable, cx));
        let display = h_flex()
            .w(px(288.))
            .items_center()
            .gap_2()
            .child(self.accent.clone())
            .child(div().flex_1().child(sm_field(
                &self.display_name,
                false,
                false,
                !editable,
                window,
                cx,
            )));
        let locks = self.locks(&instance.driver);
        let stored = self.base_of(instance);
        let mut identity = Vec::new();
        let status_control = Self::status_color(instance)
            .map(|color| {
                div()
                    .size(px(7.))
                    .rounded_full()
                    .bg(gpui::rgb(color))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());
        identity.push(
            row(
                tr("Status"),
                Self::status_line(instance),
                None,
                status_control,
                wide,
                cx,
            )
            .into_any_element(),
        );
        if let Some(restart) = instance.restart_notice() {
            identity.push(
                row(
                    tr("Restart required"),
                    restart,
                    None,
                    div().into_any_element(),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        let action_editable = editable && self.driver_allowed(&instance.driver);
        let updating = self.update_pending(&instance.id);
        if action_editable && let Some(action) = instance.update_action() {
            let active = updating || instance.update_active();
            let detail = if active {
                instance
                    .update_status_line()
                    .map(|(message, _)| message)
                    .unwrap_or_else(|| tr("Starting update"))
            } else {
                instance
                    .update_status_line()
                    .map(|(message, _)| message)
                    .unwrap_or_default()
            };
            let view = cx.entity();
            let instance_id = instance.id.clone();
            let label = if active {
                tr("Updating")
            } else {
                action.label()
            };
            let control = button(
                SharedString::from(format!("provider-update-{}", instance.id)),
                Variant::Outline,
                !active,
                cx,
            )
            .h(px(24.))
            .px(px(7.))
            .gap(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .when(active, |button| {
                button.child(spinner(12., theme.muted_foreground))
            })
            .when(!active, |button| {
                button.child(Icon::new(Icons::CircleArrowUp).size(px(12.)))
            })
            .child(label)
            .debug_selector({
                let id = instance.id.clone();
                move || format!("provider-update-{id}")
            })
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.start_update(&instance_id, Some(&action), cx)
                });
            })
            .into_any_element();
            identity.push(row(tr("Update"), detail, None, control, wide, cx).into_any_element());
        }
        if action_editable && let Some(action) = instance.auth.action.clone() {
            let authenticating = self.auth_pending(&instance.id);
            let detail = if action.message.is_empty() {
                action.url.clone()
            } else {
                format!("{}\n{}", action.message, action.url)
            };
            let view = cx.entity();
            let instance_id = instance.id.clone();
            let elicitation_id = action.elicitation_id;
            let control = button(
                SharedString::from(format!("provider-auth-{}", instance.id)),
                Variant::Outline,
                action_editable && !authenticating,
                cx,
            )
            .h(px(24.))
            .px(px(7.))
            .gap(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(Icon::new(Icons::ExternalLink).size(px(12.)))
            .child(if authenticating {
                tr("Continuing…")
            } else {
                tr("Continue authentication")
            })
            .debug_selector({
                let id = instance.id.clone();
                move || format!("provider-auth-{id}")
            })
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.continue_auth(&instance_id, &elicitation_id, cx)
                });
            })
            .into_any_element();
            identity.push(
                row(tr("Authentication"), detail, None, control, wide, cx).into_any_element(),
            );
        }
        identity.extend(self.grok_account_note(instance, editable, cx));
        if let Some(reason) = self.enable_lock(instance) {
            identity.push(
                row(
                    tr("Enablement"),
                    SharedString::from(reason),
                    None,
                    div().into_any_element(),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        if let Some(advisory) = instance.advisory() {
            let copy = advisory.update_command.clone().map(|command| {
                button("provider-copy-update", Variant::Outline, editable, cx)
                    .h(px(24.))
                    .px(px(7.))
                    .text_size(px(12.))
                    .child(tr("Copy update command"))
                    .on_click(move |_, _, cx| {
                        cx.write_clipboard(
                            gpui::ClipboardKind::Standard,
                            ClipboardItem::new_string(command.clone()),
                        );
                    })
                    .into_any_element()
            });
            identity.push(
                row(
                    SharedString::from(advisory.title),
                    SharedString::from(advisory.detail),
                    None,
                    copy.unwrap_or_else(|| div().into_any_element()),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        identity.push(
            row(
                tr("Display name"),
                "",
                None,
                display.into_any_element(),
                wide,
                cx,
            )
            .into_any_element(),
        );
        if model::reads_usage(&instance.driver) {
            let allowed = stored["usageAccess"].as_str() == Some("allowed");
            let view = cx.entity();
            let toggle = Rc::new(move |_: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| this.set_usage_access(!allowed, cx))
            });
            identity.push(
                row(
                    tr("Usage access"),
                    Self::usage_description(&instance.driver),
                    None,
                    div()
                        .when(!editable, |control| control.opacity(0.64))
                        .child(switch(
                            SharedString::from(format!("provider-usage-{}", instance.id)),
                            allowed,
                            if editable {
                                toggle
                            } else {
                                Rc::new(|_: &mut Window, _: &mut App| {})
                            },
                            window,
                            cx,
                        ))
                        .into_any_element(),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        let identity = flat_group(identity, cx);
        let mut environment_rows: Vec<AnyElement> = Vec::new();
        if let Some(locks) = locks.as_ref().filter(|locks| locks.whole_environment) {
            environment_rows.push(note(locks.reason.clone(), cx).into_any_element());
        }
        environment_rows.push(self.variables(editable, window, cx));
        let environment = flat_group(environment_rows, cx);
        let default_slot = instance.id == instance.driver;
        let stored = self
            .settings
            .get("providerInstances")
            .and_then(|instances| instances.get(&instance.id))
            .is_some();
        let action = (!default_slot || stored).then(|| {
            let id = instance.id.clone();
            let view = cx.entity();
            let (name, tip, icon, variant) = if default_slot {
                (
                    "provider-reset",
                    "Reset provider settings".to_owned(),
                    Icons::RotateCcw,
                    Variant::GhostMuted,
                )
            } else {
                (
                    "provider-delete",
                    format!("Delete instance {id}"),
                    Icons::Trash,
                    Variant::GhostDestructive,
                )
            };
            icon_button(name, variant, editable, cx)
                .size(px(20.))
                .tooltip(tooltip(tip))
                .child(Icon::new(icon).size(px(14.)))
                .on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.confirm = Some(Confirm {
                            id,
                            action: ConfirmAction::Instance {
                                reset: default_slot,
                            },
                        });
                        cx.notify();
                    })
                })
                .into_any_element()
        });
        self.ensure_setup_session("primary", instance, cx);
        let setup = self
            .codex_account_section("primary", instance, editable, window, cx)
            .or_else(|| self.setup_section("primary", instance, editable, true, window, cx));
        let runtime = self.runtime_section(instance, editable, locks.as_ref(), window, cx);
        let models = self.models_section(instance, editable, window, cx);
        let sessions = self.sessions_sections("primary", instance, window, cx);
        let title = h_flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(div().truncate().child(instance.mark.display_name.clone()))
            .children(instance.badge().map(|badge| Self::badge_chip(badge, cx)))
            .children(instance.version_label().map(|version| {
                div()
                    .text_xs()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(version)
                    .into_any_element()
            }))
            .children(
                instance
                    .advisory()
                    .map(|advisory| Self::advisory_chip(&advisory, cx)),
            );
        v_flex()
            .gap_6()
            .child(section_with_action(title, action, identity))
            .children(setup)
            .children(runtime)
            .child(section(tr("Environment"), environment))
            .children(sessions)
            .child(section(tr("Models"), models))
            .into_any_element()
    }

    fn usage_description(driver: &str) -> &'static str {
        match driver {
            "claudeAgent" => {
                "Reads its session history, and its sign-in to match limits to your account and ask Anthropic for your reset credits."
            }
            "opencode" => {
                "Reads its usage database, and its Go key to ask OpenCode for your Go limits."
            }
            "antigravity" => {
                "Reads its conversation history, and its sign-in to ask Google for your limits."
            }
            "cursor" => {
                "Asks Grok Build for your account's usage, using the API key you gave T3 Code."
            }
            _ => "Reads its session history.",
        }
    }

    fn runtime_section(
        &mut self,
        instance: &InstanceRow,
        editable: bool,
        locks: Option<&ManagedInstanceLocks>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let wide = self.wide;
        let driver = instance.driver.as_str();
        if !model::has_settings_form(driver) {
            let detail = instance.unavailable_reason.clone().unwrap_or_else(|| {
                format!(
                    "This instance uses {driver}, which is not available in this build. Its configuration is preserved."
                )
            });
            let driver_row = row(
                tr("Driver"),
                detail,
                None,
                div().into_any_element(),
                wide,
                cx,
            );
            return Some(
                section(
                    tr("Runtime"),
                    flat_group(vec![driver_row.into_any_element()], cx),
                )
                .into_any_element(),
            );
        }
        let stored = self.base_of(instance);
        let managed =
            driver == "codex" && stored["config"]["setupMode"].as_str() == Some("managed");
        let specs = model::runtime_fields(driver);
        let acp_local = driver == "acpRegistry"
            && specs
                .iter()
                .find(|spec| spec.key == "source")
                .is_some_and(|source| model::runtime_select_value(&stored, source) == "local");
        if specs.is_empty() && !managed {
            return None;
        }
        let mut fields = Vec::new();
        if managed {
            fields = self.managed_codex_runtime_rows("primary", instance, cx);
            return Some(section(tr("Runtime"), flat_group(fields, cx)).into_any_element());
        }
        for spec in specs {
            if !self.runtime_field_visible(instance, spec) {
                continue;
            }
            let (label, description, placeholder) = if acp_local && spec.key == "commandPath" {
                (
                    "Executable",
                    "Executable name or path on this environment.",
                    "e.g. dsh",
                )
            } else {
                (spec.label, spec.description, spec.placeholder)
            };
            let locked = locks.and_then(|locks| {
                locks
                    .config_keys
                    .contains(spec.key)
                    .then(|| locks.reason.clone())
            });
            let disabled = !editable || locked.is_some();
            let mut description_row = v_flex().gap_1().child(description);
            if let Some(reason) = locked.clone() {
                description_row = description_row.child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(reason),
                );
            }
            if self.runtime_rejected == Some(spec.key) {
                description_row = description_row.child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).destructive)
                        .child(tr("Enter a valid value. It was not saved.")),
                );
            }
            let control = if spec.secret {
                let field = self
                    .runtime_secrets
                    .iter()
                    .find(|(key, _)| *key == spec.key)
                    .map(|(_, field)| field.clone());
                let Some(field) = field else {
                    continue;
                };
                let configured =
                    crate::secret_source::is_set(&model::runtime_secret_saved(&stored, spec.key));
                let clear = (configured && !disabled).then(|| {
                    let view = cx.entity();
                    let key = spec.key;
                    icon_button(
                        SharedString::from(format!("provider-runtime-clear-{key}")),
                        Variant::GhostDestructive,
                        true,
                        cx,
                    )
                    .size(px(20.))
                    .tooltip(tooltip(format!("Clear {label}")))
                    .child(Icon::new(Icons::X).size(px(12.)))
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.clear_runtime_secret(key, window, cx))
                    })
                    .into_any_element()
                });
                field.update(cx, |field, cx| {
                    field.set_disabled(disabled, cx);
                    field.set_check_access(
                        self.secret_check_supported,
                        self.can_check_secret_source(cx),
                        cx,
                    );
                    field.value_element(clear, window, cx)
                })
            } else if spec.control == model::Control::Select {
                self.select_control(spec, &stored, disabled, window, cx)
            } else {
                let Some(input) = self
                    .runtime
                    .iter()
                    .find(|(key, _)| *key == spec.key)
                    .map(|(_, input)| input.clone())
                else {
                    continue;
                };
                let invalid = self.runtime_rejected == Some(spec.key);
                if acp_local && spec.key == "commandPath" {
                    input.update(cx, |state, cx| {
                        state.set_placeholder(placeholder, window, cx)
                    });
                }
                div()
                    .w(px(224.))
                    .child(sm_field(
                        &input,
                        spec.key != "autoCompactWindow",
                        invalid,
                        disabled,
                        window,
                        cx,
                    ))
                    .into_any_element()
            };
            fields.push(
                row(
                    label,
                    description_row,
                    None,
                    h_flex()
                        .w(px(288.))
                        .justify_end()
                        .child(control)
                        .into_any_element(),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        if !managed {
            if let Some(args_row) = self.arguments_row("primary", instance, editable, window, cx) {
                fields.push(args_row);
            }
        }
        Some(section(tr("Runtime"), flat_group(fields, cx)).into_any_element())
    }

    fn runtime_field_visible(&self, instance: &InstanceRow, spec: &model::RuntimeField) -> bool {
        let stored = self.base_of(instance);
        model::runtime_field_visible(&instance.driver, &stored, spec)
    }

    fn read_only_value(&self, value: &str, placeholder: &str, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let text = if value.is_empty() { placeholder } else { value };
        div()
            .w(px(224.))
            .min_h(px(28.))
            .px(px(9.))
            .py(px(5.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.input)
            .bg(theme.input.opacity(0.32))
            .opacity(0.64)
            .text_size(px(14.))
            .text_color(if value.is_empty() {
                theme.muted_foreground
            } else {
                theme.foreground
            })
            .child(text.to_owned())
            .into_any_element()
    }

    fn select_control(
        &self,
        spec: &'static model::RuntimeField,
        stored: &Value,
        disabled: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let current = model::runtime_select_value(stored, spec);
        let label = spec
            .options
            .iter()
            .find(|option| option.value == current)
            .map_or(current.as_str(), |option| option.label);
        let trigger = h_flex()
            .w(px(224.))
            .min_h(px(28.))
            .items_center()
            .justify_between()
            .gap_2()
            .px(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.input)
            .bg(theme.background)
            .text_size(px(14.))
            .when(disabled, |trigger| trigger.opacity(0.64))
            .child(div().min_w_0().truncate().child(label.to_owned()))
            .child(
                Icon::new(Icons::ChevronDown)
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            );
        if disabled {
            return trigger.into_any_element();
        }
        let view = cx.entity();
        let key = spec.key;
        let open = self.runtime_menu == Some(key);
        let options = spec.options;
        Popover::new(SharedString::from(format!("provider-runtime-{key}")))
            .anchor(Anchor::TopLeft)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change({
                let view = view.clone();
                move |opened, _, cx| {
                    view.update(cx, |this, cx| {
                        this.runtime_menu = opened.then_some(key);
                        cx.notify();
                    })
                }
            })
            .trigger(PopTrigger::new(trigger))
            .content(move |_, _, cx| {
                let theme = Tokens::of(cx);
                popup_shell(cx).children(options.iter().map(|option| {
                    let view = view.clone();
                    let current = current.clone();
                    let chosen = option.value == current;
                    div()
                        .id(SharedString::from(format!(
                            "provider-runtime-{key}-{}",
                            option.value
                        )))
                        .min_h(px(28.))
                        .flex()
                        .items_center()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .text_sm()
                        .cursor_pointer()
                        .when(chosen, |item| item.bg(theme.foreground.opacity(0.08)))
                        .hover(|item| item.bg(theme.accent).text_color(theme.accent_foreground))
                        .child(option.label)
                        .on_click(move |_, _, cx| {
                            let value = option.value;
                            view.update(cx, |this, cx| {
                                this.runtime_menu = None;
                                this.pick_runtime(key, value, cx);
                            })
                        })
                }))
            })
            .into_any_element()
    }

    fn pick_runtime(&mut self, key: &'static str, value: &str, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance(cx).cloned() else {
            return;
        };
        let Some(spec) = model::runtime_fields(&instance.driver)
            .iter()
            .find(|spec| spec.key == key)
        else {
            return;
        };
        let stored = self.base_of(&instance);
        if model::runtime_select_value(&stored, spec) == value {
            return;
        }
        let _ = self.write(
            &instance.id,
            model::with_runtime_field(&stored, spec, value),
            cx,
        );
    }
}

impl ProvidersPanel {
    fn environment_label_for(&self, environment: &str, cx: &App) -> String {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|entry| entry.id == environment)
            .map(|entry| entry.label.clone())
            .unwrap_or_else(|| environment.to_owned())
    }

    fn confirm_allowed(&self, confirm: &Confirm, cx: &App) -> bool {
        match &confirm.action {
            ConfirmAction::Instance { .. } => self.ctx(cx).editable,
            ConfirmAction::RemoveRuntime {
                environment,
                instance_id,
            }
            | ConfirmAction::SignOut {
                environment,
                instance_id,
            } => self
                .environment_instances(environment)
                .and_then(|instances| instances.iter().find(|row| row.id == *instance_id))
                .is_some_and(|instance| self.setup_action_allowed(environment, instance, cx)),
            ConfirmAction::DeleteNativeSession { environment, .. } => self
                .environment_has_permission(
                    environment,
                    ScopeRequirement::OrchestrationOperate,
                    cx,
                ),
            ConfirmAction::DisableAcpProvider { environment, .. } => {
                self.environment_has_permission(environment, ScopeRequirement::ProvidersManage, cx)
            }
        }
    }

    fn confirm_view(
        &self,
        view: &Entity<Self>,
        confirm: &Confirm,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let (spec, action) = match &confirm.action {
            ConfirmAction::Instance { reset } => {
                let name = self
                    .instances
                    .iter()
                    .find(|instance| instance.id == confirm.id)
                    .map_or_else(|| confirm.id.clone(), |i| i.mark.display_name.clone());
                let question = if *reset {
                    format!("Reset the {name} provider to its defaults?")
                } else {
                    format!("Remove the {name} provider instance?")
                };
                (
                    ConfirmSpec::from_message(
                        "provider-remove",
                        &format!(
                            "{question}\nIts saved settings, including any custom binary path, will be removed."
                        ),
                    )
                    .destructive(),
                    ConfirmAction::Instance { reset: *reset },
                )
            }
            ConfirmAction::RemoveRuntime {
                environment,
                instance_id,
            } => {
                let name = self
                    .environment_instances(environment)
                    .and_then(|instances| instances.iter().find(|row| row.id == *instance_id))
                    .map_or_else(|| instance_id.clone(), |row| row.mark.display_name.clone());
                let label = self.environment_label_for(environment, cx);
                (
                    ConfirmSpec::from_message(
                        "provider-install-remove",
                        &format!(
                            "Remove the downloaded {name} runtime from {label}? Google sign-in and thread history are kept."
                        ),
                    )
                    .destructive()
                    .confirm_label("Remove runtime"),
                    ConfirmAction::RemoveRuntime {
                        environment: environment.clone(),
                        instance_id: instance_id.clone(),
                    },
                )
            }
            ConfirmAction::SignOut {
                environment,
                instance_id,
            } => {
                let name = self
                    .environment_instances(environment)
                    .and_then(|instances| instances.iter().find(|row| row.id == *instance_id))
                    .map_or_else(|| instance_id.clone(), |row| row.mark.display_name.clone());
                let label = self.environment_label_for(environment, cx);
                (
                    ConfirmSpec::from_message(
                        "provider-auth-logout",
                        &format!(
                            "Sign out of {name} on {label}? This stops running threads that share this sign-in. Thread history is kept."
                        ),
                    ),
                    ConfirmAction::SignOut {
                        environment: environment.clone(),
                        instance_id: instance_id.clone(),
                    },
                )
            }
            ConfirmAction::DeleteNativeSession { title, .. } => (
                ConfirmSpec::from_message(
                    "acp-session-delete",
                    &format!("Permanently delete native ACP session \"{title}\"?"),
                )
                .destructive()
                .confirm_label(tr("Delete")),
                confirm.action.clone(),
            ),
            ConfirmAction::DisableAcpProvider { provider_id, .. } => (
                ConfirmSpec::from_message(
                    "acp-provider-disable",
                    &format!("Disable ACP provider \"{provider_id}\"?"),
                )
                .destructive()
                .confirm_label(tr("Disable")),
                confirm.action.clone(),
            ),
        };
        let (go, dismiss) = (view.clone(), view.clone());
        let id = confirm.id.clone();
        confirm_dialog(
            spec,
            move |_, cx| {
                let id = id.clone();
                let action = match &action {
                    ConfirmAction::Instance { reset } => ConfirmAction::Instance { reset: *reset },
                    ConfirmAction::RemoveRuntime {
                        environment,
                        instance_id,
                    } => ConfirmAction::RemoveRuntime {
                        environment: environment.clone(),
                        instance_id: instance_id.clone(),
                    },
                    ConfirmAction::SignOut {
                        environment,
                        instance_id,
                    } => ConfirmAction::SignOut {
                        environment: environment.clone(),
                        instance_id: instance_id.clone(),
                    },
                    ConfirmAction::DeleteNativeSession {
                        environment,
                        instance_id,
                        project_id,
                        session_id,
                        title,
                    } => ConfirmAction::DeleteNativeSession {
                        environment: environment.clone(),
                        instance_id: instance_id.clone(),
                        project_id: project_id.clone(),
                        session_id: session_id.clone(),
                        title: title.clone(),
                    },
                    ConfirmAction::DisableAcpProvider {
                        environment,
                        instance_id,
                        project_id,
                        provider_id,
                    } => ConfirmAction::DisableAcpProvider {
                        environment: environment.clone(),
                        instance_id: instance_id.clone(),
                        project_id: project_id.clone(),
                        provider_id: provider_id.clone(),
                    },
                };
                go.update(cx, |this, cx| {
                    this.confirm = None;
                    match action {
                        ConfirmAction::Instance { .. } => this.remove(&id, cx),
                        ConfirmAction::RemoveRuntime {
                            environment,
                            instance_id,
                        } => this.remove_install(&environment, &instance_id, cx),
                        ConfirmAction::SignOut {
                            environment,
                            instance_id,
                        } => this.logout_auth(&environment, &instance_id, cx),
                        ConfirmAction::DeleteNativeSession {
                            environment,
                            instance_id,
                            project_id,
                            session_id,
                            ..
                        } => this.delete_session_confirmed(
                            &environment,
                            &instance_id,
                            &project_id,
                            &session_id,
                            cx,
                        ),
                        ConfirmAction::DisableAcpProvider {
                            environment,
                            instance_id,
                            project_id,
                            provider_id,
                        } => this.disable_provider_confirmed(
                            &environment,
                            &instance_id,
                            &project_id,
                            &provider_id,
                            cx,
                        ),
                    }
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

    /// The Add provider dialog or the removal confirmation, over a backdrop.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ctx = self.ctx(cx);
        if ctx.in_project {
            self.close_add_dialog(cx);
            if matches!(
                self.confirm.as_ref().map(|confirm| &confirm.action),
                Some(
                    ConfirmAction::DeleteNativeSession { .. }
                        | ConfirmAction::DisableAcpProvider { .. }
                )
            ) && let Some(confirm) = self.confirm.take()
                && self.confirm_allowed(&confirm, cx)
            {
                let element = self.confirm_view(&cx.entity(), &confirm, window, cx);
                self.confirm = Some(confirm);
                return Some(element);
            }
            self.confirm = None;
            return None;
        }
        if let Some(overlay) = self.codex_account_overlay(window, cx) {
            return Some(overlay);
        }
        if let Some(confirm) = self.confirm.take()
            && self.confirm_allowed(&confirm, cx)
        {
            let element = self.confirm_view(&cx.entity(), &confirm, window, cx);
            self.confirm = Some(confirm);
            return Some(element);
        }
        if !ctx.editable {
            self.close_add_dialog(cx);
        }
        if self.dialog.is_none() {
            return self.extras_overlay(&ctx.label, window, cx);
        }
        self.add_dialog_view(window, cx)
    }
}

impl Render for ProvidersPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::settings::sync_placeholder(&self.add_id, "Instance ID", window, cx);
        crate::ui::settings::sync_placeholder(&self.display_name, "Instance label", window, cx);
        let ctx = self.ctx(cx);
        let note_line = |text: &'static str| div().px_4().child(note(text, cx));
        if !ctx.connected {
            return note_line("Connect an environment to manage its providers.").into_any_element();
        }
        if !ctx.catalog_available {
            return note_line("Provider settings are unavailable for this scope.")
                .into_any_element();
        }
        let environment = ctx.environment.clone();
        let linked = !environment.is_empty() && environment != "primary";
        let editable = ctx.editable && !ctx.in_project;
        let usage_editable =
            self.can_write_selected_setting(&environment, ScopeRequirement::ProvidersManage, cx);
        let settings_editable =
            self.can_write_selected_setting(&environment, ScopeRequirement::SettingsWrite, cx);
        let idle_editable = self.idle_write_targets(cx).is_ok();
        let instances = if linked {
            self.environment_instances(&environment)
                .unwrap_or_default()
                .to_vec()
        } else {
            self.instances.clone()
        };
        let missing_target = self
            .live_setup_target(cx)
            .is_some_and(|target| !instances.iter().any(|row| row.id == target.instance_id));
        let missing_note = missing_target.then(|| {
            div()
                .debug_selector(|| "provider-missing-target".to_owned())
                .child(note(
                    tr("This provider instance is no longer available on this device."),
                    cx,
                ))
                .into_any_element()
        });
        if instances.is_empty() {
            let empty = match missing_note {
                Some(note_element) => div().px_4().child(note_element).into_any_element(),
                None => div()
                    .px_4()
                    .child(note(tr("No providers configured."), cx))
                    .into_any_element(),
            };
            let sections = self.sections(
                &environment,
                usage_editable,
                settings_editable,
                idle_editable,
                window,
                cx,
            );
            return v_flex()
                .gap_8()
                .child(empty)
                .child(sections)
                .into_any_element();
        }
        if !linked {
            self.ensure_rows(window, cx);
        }
        let theme = Tokens::of(cx);
        let selected = if linked {
            self.selected_instance_for(&environment, cx).cloned()
        } else {
            self.selected_instance(cx).cloned()
        };
        let selected_id = selected.as_ref().map(|instance| instance.id.clone());
        let list = v_flex().children(instances.iter().enumerate().map(|(index, instance)| {
            let chosen = selected_id.as_deref() == Some(instance.id.as_str());
            v_flex()
                .when(index > 0, |item| {
                    item.border_t_1().border_color(theme.border.opacity(0.5))
                })
                .child(self.list_row(instance, chosen, editable && !linked, window, cx))
        }));
        let editor = selected.map(|instance| {
            if linked {
                self.linked_editor(&environment, &instance, window, cx)
            } else {
                self.editor(&instance, editable, window, cx)
            }
        });
        let notice = ctx.in_project.then(|| {
            let text = if self.project_overrides_supported(&environment) {
                "Enablement can be overridden for this project. Select an environment for other provider settings."
            } else {
                "Environment-wide setting. Select an environment to change it."
            };
            div().px_4().child(note(text, cx))
        });
        let can_add = !linked
            && editable
            && (model::DRIVERS
                .iter()
                .any(|driver| self.driver_allowed(driver))
                || self.driver_allowed(model::ACP_REGISTRY_DRIVER));
        let add_row = can_add.then(|| {
            h_flex()
                .id("provider-add")
                .w_full()
                .items_center()
                .gap_3()
                .px_3()
                .py_3()
                .border_t_1()
                .border_color(theme.border.opacity(0.5))
                .text_sm()
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .hover(move |row| {
                    row.bg(theme.muted.opacity(0.25))
                        .text_color(theme.foreground)
                })
                .child(Icon::new(Icons::Plus).size(px(16.)).flex_shrink_0())
                .child(tr("Add provider"))
                .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx)))
        });
        let split = self.split;
        let height = split.then(|| {
            let available = f32::from(window.viewport_size().height) - 176.;
            available.clamp(512., 704.)
        });
        let list = v_flex().child(list).children(add_row);
        let list_pane = div()
            .id("provider-list-scroll")
            .bg(theme.muted.opacity(0.1))
            .border_color(theme.border.opacity(0.6))
            .when(split, |pane| {
                pane.w(px(LIST_WIDTH))
                    .flex_shrink_0()
                    .h_full()
                    .min_h_0()
                    .border_r_1()
                    .overflow_y_scroll()
            })
            .when(!split, |pane| pane.border_b_1())
            .child(list);
        let detail = match editor {
            Some(editor) => div()
                .id("provider-detail-scroll")
                .min_w_0()
                .when(split, |pane| {
                    pane.flex_1().h_full().min_h_0().overflow_y_scroll()
                })
                .child(div().py_4().child(editor))
                .into_any_element(),
            None => match missing_note {
                Some(note_element) => div()
                    .min_w_0()
                    .flex_1()
                    .p_6()
                    .child(note_element)
                    .into_any_element(),
                None => div()
                    .min_w_0()
                    .flex_1()
                    .p_6()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr("No providers configured."))
                    .into_any_element(),
            },
        };
        let panes = card(cx)
            .overflow_hidden()
            .when(split, |card| card.flex_row().h(px(height.unwrap_or(512.))))
            .when(!split, |card| card.flex_col())
            .child(list_pane)
            .child(detail);
        let plus = icon_button("provider-add-icon", Variant::GhostMuted, can_add, cx)
            .size(px(24.))
            .debug_selector(|| "provider-add-icon".to_owned())
            .tooltip(tooltip(tr("Add provider")))
            .child(Icon::new(Icons::Plus).size(px(16.)))
            .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx)));
        let busy = if linked {
            self.linked_refreshing
                .values()
                .any(|refresh| refresh.scope.environment == environment)
        } else {
            self.refreshing.is_some()
        };
        let checked = instances
            .iter()
            .filter_map(|instance| instance.checked_at.as_deref())
            .filter_map(crate::usage::parse_timestamp)
            .max();
        let refresh_label = if busy {
            tr("Refreshing providers")
        } else if let Some(checked) = checked {
            format!(
                "Checked {}",
                crate::pull_request::relative_age(checked, crate::auth::now_ms() as i64)
            )
        } else {
            "Refresh providers".to_owned()
        };
        let update_all = {
            let candidates = self.scoped_update_all_candidates(cx);
            let updating = self.update_all;
            (!ctx.in_project && (!candidates.is_empty() || updating)).then(|| {
                let names = candidates
                    .iter()
                    .map(|(environment, candidate)| {
                        format!(
                            "{}: {}",
                            self.environment_label_for(environment, cx),
                            self.provider_label_for(environment, &candidate.instance_id)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                button("provider-update-all", Variant::GhostMuted, !updating, cx)
                    .h(px(24.))
                    .px(px(7.))
                    .gap(px(6.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .when(!names.is_empty(), |button| {
                        button.tooltip(tooltip(format!("Update {names}")))
                    })
                    .child(Icon::new(Icons::CircleArrowUp).size(px(14.)))
                    .child(if updating {
                        tr("Updating…")
                    } else {
                        tr("Update all")
                    })
                    .debug_selector(|| "provider-update-all".to_owned())
                    .on_click(cx.listener(|this, _, _, cx| this.update_all(cx)))
                    .into_any_element()
            })
        };
        let refresh_environment = environment.clone();
        let refresh = button("provider-refresh", Variant::GhostMuted, !busy, cx)
            .h(px(24.))
            .px(px(7.))
            .gap(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .tooltip(tooltip(tr("Refresh provider status")))
            .debug_selector(|| "provider-refresh".to_owned())
            .child(Icon::new(Icons::RefreshCw).size(px(14.)))
            .child(refresh_label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.refresh_providers(&refresh_environment, cx);
            }));
        let header_actions = h_flex()
            .items_center()
            .gap_1()
            .children(update_all)
            .child(refresh)
            .into_any_element();
        let title = h_flex()
            .items_center()
            .gap_1()
            .child(tr("Providers"))
            .children(can_add.then_some(plus));
        let sections = self.sections(
            &environment,
            usage_editable,
            settings_editable,
            idle_editable,
            window,
            cx,
        );
        let limited = (ctx.connected && !ctx.in_project && !linked && !ctx.editable).then(|| {
            let detail = format!(
                "This session can view {}'s providers but can't change their settings.",
                ctx.label
            );
            section(
                tr("Providers"),
                flat_group(
                    vec![
                        row(
                            tr("Limited permissions"),
                            SharedString::from(detail),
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
        });
        v_flex()
            .gap_8()
            .child(
                v_flex()
                    .gap_4()
                    .children(notice)
                    .children(limited)
                    .child(section_with_action(title, Some(header_actions), panes)),
            )
            .child(sections)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::projects::MachineKind;
    use crate::providers::Catalog;
    use crate::settings_labs::{Environment, ScopeData};
    use gpui::{Entity, VisualTestContext};

    pub(super) fn environment(id: &str, permission: PermissionState) -> Environment {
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

    pub(super) fn scope(permission: PermissionState) -> ScopeData {
        ScopeData {
            ready: true,
            environments: vec![environment("primary", permission)],
            projects: Vec::new(),
        }
    }

    pub(super) fn open(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<ProvidersPanel>,
        async_channel::Receiver<Action>,
        VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut scope = ScopeBar::new(window, cx);
                scope.set_data(data, cx);
                scope
            });
            ProvidersPanel::new(actions, scope, window, cx)
        });
        (panel, calls, cx)
    }

    struct ProvidersHost(Entity<ProvidersPanel>);

    impl Render for ProvidersHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.0.update(cx, |panel, cx| panel.overlay(window, cx));
            div()
                .relative()
                .size_full()
                .child(self.0.clone())
                .children(overlay)
        }
    }

    pub(super) fn open_with_overlay(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<ProvidersPanel>,
        async_channel::Receiver<Action>,
        VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut scope = ScopeBar::new(window, cx);
                scope.set_data(data, cx);
                scope
            });
            let panel = cx.new(|cx| ProvidersPanel::new(actions, scope, window, cx));
            ProvidersHost(panel)
        });
        let panel = cx.update(|_, cx| host.read(cx).0.clone());
        cx.simulate_resize(gpui::size(px(1200.), px(1400.)));
        (panel, calls, cx)
    }

    pub(super) fn seed(
        panel: &Entity<ProvidersPanel>,
        cx: &mut VisualTestContext,
        providers: Value,
        settings: Value,
        managed_policy: Option<Value>,
    ) {
        let catalog = Catalog::decode(json!({
            "providers": providers,
            "settings": settings,
            "managedPolicy": managed_policy,
        }))
        .expect("provider config");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.settings = settings;
                panel.instances = catalog.instance_rows();
                panel.managed_policy = catalog.managed_policy;
                panel.selected = panel.instances.first().map(|row| row.id.clone());
                cx.notify();
            });
        });
    }

    pub(super) fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    pub(super) fn click(cx: &mut VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    #[track_caller]
    pub(super) fn expect_call(calls: &async_channel::Receiver<Action>) -> (u64, Call, Value) {
        match calls.try_recv() {
            Ok(Action::Call {
                token,
                call,
                payload,
            }) => (token, call, payload),
            other => panic!(
                "expected a call at {}, got {other:?}",
                std::panic::Location::caller()
            ),
        }
    }

    fn notices(
        panel: &Entity<ProvidersPanel>,
        cx: &mut VisualTestContext,
    ) -> async_channel::Receiver<(String, Option<String>, bool)> {
        let (sender, receiver) = async_channel::unbounded();
        cx.update(|_, cx| {
            cx.subscribe(panel, move |_, notice: &Notice, _| {
                sender
                    .send_blocking((
                        notice.title.clone(),
                        notice.description.clone(),
                        notice.error,
                    ))
                    .ok();
            })
            .detach();
        });
        receiver
    }

    pub(super) fn provider(
        instance: &str,
        driver: &str,
        display_name: &str,
        advisory: Value,
    ) -> Value {
        json!({
            "instanceId": instance,
            "driver": driver,
            "displayName": display_name,
            "status": "ready",
            "enabled": true,
            "installed": true,
            "version": "1.0.0",
            "versionAdvisory": advisory,
            "models": []
        })
    }

    fn behind(command: &str) -> Value {
        json!({
            "status": "behind_latest",
            "latestVersion": "2.0.0",
            "updateCommand": command,
            "canUpdate": true
        })
    }

    fn updated(instance: &str, driver: &str, display_name: &str, state: Value) -> Value {
        let mut provider = provider(instance, driver, display_name, behind("npm i -g codex"));
        provider["updateState"] = state;
        provider
    }

    pub(super) fn permissions(scopes: &[ScopeRequirement]) -> PermissionState {
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
            scopes
                .iter()
                .map(|scope| scope.as_str().to_owned())
                .collect(),
        ))
    }

    #[gpui::test]
    fn grok_account_note_follows_the_server_authentication_capability(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, _calls, ref mut cx) =
            open(cx, scope(permissions(&[ScopeRequirement::ProvidersManage])));
        let mut grok = provider("cursor", "cursor", "Grok Build", Value::Null);
        grok["setup"] = json!({"canAuthenticate": false, "canInstall": false});
        seed(&panel, cx, json!([grok.clone()]), json!({}), None);
        draw(cx);
        assert!(cx.debug_bounds("provider-grok-account-note").is_some());

        grok["setup"]["canAuthenticate"] = json!(true);
        seed(&panel, cx, json!([grok]), json!({}), None);
        draw(cx);
        assert!(cx.debug_bounds("provider-grok-account-note").is_none());
    }

    #[gpui::test]
    fn variable_secret_checks_follow_capability_permission_and_current_reference(
        cx: &mut gpui::TestAppContext,
    ) {
        let granted = permissions(&[
            ScopeRequirement::SettingsWrite,
            ScopeRequirement::ProvidersManage,
        ]);
        let (panel, calls, ref mut cx) = open(cx, scope(granted));
        cx.update(|window, cx| {
            window.resize(gpui::size(px(800.), px(1400.)));
            panel.update(cx, |panel, cx| panel.set_container(720., cx));
        });
        let apply_config = |supported, cx: &mut VisualTestContext| {
            let catalog = Catalog::decode(json!({
                "providers": [provider("codex", "codex", "Codex", Value::Null)],
                "environment": {"capabilities": {"secretSourceCheck": supported}},
                "secretReferences": true,
                "settings": {
                    "secretProviders": {"archive": {"kind": "openbao", "label": "Fixture vault"}},
                    "providerInstances": {"codex": {"driver": "codex", "environment": [{
                        "name": "BUILD_CREDENTIAL",
                        "value": "",
                        "secret": {"provider": "archive", "reference": "fixture/build#key"},
                        "sensitive": true,
                    }]}}
                }
            }))
            .expect("provider config");
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.set_data(
                        catalog.secrets().clone(),
                        catalog.instance_rows(),
                        catalog.source_control().secret_sources().to_vec(),
                        (Vec::new(), Vec::new()),
                        cx,
                    );
                });
            });
            draw(cx);
        };
        const CHECK: &str = "provider-var-0-check";
        apply_config(false, cx);
        assert!(cx.debug_bounds("provider-var-0-source").is_some());
        assert!(cx.debug_bounds(CHECK).is_none());

        apply_config(true, cx);
        click(cx, CHECK);
        let (old, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::CheckSecretSource);
        assert_eq!(
            payload,
            json!({"source": {"provider": "archive", "reference": "fixture/build#key"}})
        );

        cx.update(|window, cx| {
            panel.read(cx).rows[0]
                .field
                .clone()
                .update(cx, |field, cx| {
                    field.show(
                        Some(("archive".into(), "fixture/deploy#key".into())),
                        false,
                        "",
                        window,
                        cx,
                    );
                });
        });
        click(cx, CHECK);
        let (current, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::CheckSecretSource);
        assert_eq!(payload["source"]["reference"], "fixture/deploy#key");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(old, CallEvent::Done(json!({"_tag": "Resolved"})), cx);
            });
        });
        click(cx, CHECK);
        assert!(calls.try_recv().is_err());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(current, CallEvent::Done(json!({"_tag": "Resolved"})), cx);
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission(
                        "primary",
                        PermissionState::granted(ScopeRequirement::ProvidersManage),
                        cx,
                    );
                });
            });
        });
        draw(cx);
        let check = cx.update(|_, cx| format!("provider-var-{}-check", panel.read(cx).rows[0].id));
        click(cx, Box::leak(check.into_boxed_str()));
        assert!(calls.try_recv().is_err());
    }

    pub(super) fn scope_data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn provider_config(settings: Value, models: Value) -> Value {
        json!({
            "providers": [{
                "driver": "codex",
                "instanceId": "codex",
                "models": models,
                "enabled": true,
                "installed": true,
                "status": "ready"
            }],
            "settings": settings
        })
    }

    fn project_entry(key: &str, id: &str) -> crate::projects::ProjectEntry {
        crate::projects::ProjectEntry {
            key: key.to_owned(),
            id: id.to_owned(),
            member_ids: vec![id.to_owned()],
            title: key.to_owned(),
            icon: crate::projects::ProjectIcon::for_title(key),
            pinned: false,
            scratch: false,
            root: format!("/work/{id}"),
            logical_key: None,
            remote: Vec::new(),
            repository: None,
            members: Vec::new(),
            archived: false,
        }
    }

    fn acp_provider() -> Value {
        let mut provider = provider("acp", "acpRegistry", "ACP Agent", Value::Null);
        provider["nativeSessions"] = json!({
            "canList": true,
            "canLoad": true,
            "canResume": true,
            "canDelete": true
        });
        provider["configurableProviders"] = json!(true);
        provider["auth"] = json!({"status": "authenticated", "canLogout": true});
        provider["setup"] = json!({"canAuthenticate": false, "canInstall": false});
        provider["installed"] = json!(false);
        provider
    }

    fn acp_settings() -> Value {
        json!({"providerInstances": {"acp": {"driver": "acpRegistry", "enabled": true}}})
    }

    fn acp_projects(panel: &Entity<ProvidersPanel>, cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_projects(
                    HashMap::from([(
                        "primary".to_owned(),
                        vec![project_entry("app", "project-1")],
                    )]),
                    cx,
                );
            });
        });
    }

    pub(super) fn select_environment(
        panel: &Entity<ProvidersPanel>,
        cx: &mut gpui::VisualTestContext,
        id: &str,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_scope(
                        crate::settings_labs::ScopeSearch {
                            project: None,
                            machine: Some(id.to_owned()),
                        },
                        cx,
                    );
                });
                panel.scope_changed(cx);
            });
        });
    }

    fn drain(calls: &async_channel::Receiver<crate::connection::Action>) {
        while calls.try_recv().is_ok() {}
    }

    #[gpui::test]
    fn linked_models_read_their_own_catalog_without_primary_fallback(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-models-read";
        let data = scope_data(vec![
            environment(
                "primary",
                permissions(&[
                    ScopeRequirement::SettingsWrite,
                    ScopeRequirement::ProvidersManage,
                ]),
            ),
            environment(linked, permissions(&[ScopeRequirement::OrchestrationRead])),
        ]);
        let (panel, primary_calls, ref mut cx) = open(cx, data);
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let primary_settings = json!({
            "providerModelPreferences": {
                "codex": {"hiddenModels": ["primary-hidden"], "modelOrder": []}
            }
        });
        let primary_catalog = Catalog::decode(provider_config(
            primary_settings.clone(),
            json!([{"slug": "primary-model", "name": "Primary", "isCustom": false}]),
        ))
        .expect("primary catalog");
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.settings = primary_settings.clone();
                panel.instances = primary_catalog.instance_rows();
            });
        });

        select_environment(&panel, cx, linked);
        let Ok(Action::Call { token, call, .. }) = linked_calls.try_recv() else {
            panic!("linked config read should use the linked sender");
        };
        assert_eq!(call, Call::GetConfig);
        assert!(primary_calls.try_recv().is_err());
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let ctx = panel.ctx(cx);
            assert_eq!(ctx.environment, linked);
            assert!(!ctx.catalog_available);
            assert!(panel.environment_settings(linked).is_none());
            assert!(panel.environment_settings("primary").is_some());
        });

        let linked_settings = json!({
            "favorites": [{"provider": "codex", "model": "linked-a"}],
            "providerModelPreferences": {
                "codex": {"hiddenModels": ["linked-hidden"], "modelOrder": ["linked-b"]}
            }
        });
        let linked_config = provider_config(
            linked_settings,
            json!([
                {"slug": "linked-a", "name": "Linked A", "isCustom": false},
                {"slug": "linked-b", "name": "Linked B", "isCustom": false}
            ]),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(linked_config), cx);
            });
        });
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let instance = &panel.environment_instances(linked).unwrap()[0];
            let (_, _, preferences, favorites) = panel.model_data_for(linked, instance);
            assert_eq!(preferences.hidden_models, ["linked-hidden"]);
            assert_eq!(preferences.model_order, ["linked-b"]);
            assert_eq!(favorites, ["linked-a"]);
            assert_eq!(
                panel.environment_settings("primary").unwrap(),
                &primary_settings
            );
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn switching_to_linked_models_cannot_dispatch_attached_provider_actions(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-models-action-scope";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants.clone()),
                environment(linked, grants),
            ]),
        );
        let providers = json!([provider(
            "codex",
            "codex",
            "Codex",
            behind("npm i -g codex")
        )]);
        seed(&panel, cx, providers.clone(), json!({}), None);
        draw(cx);
        assert!(cx.debug_bounds("provider-update-all").is_some());

        select_environment(&panel, cx, linked);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(
                    linked.to_owned(),
                    Catalog::decode(json!({"providers": providers, "settings": {}})).unwrap(),
                    cx,
                );
                assert!(panel.can_manage_custom_models_for(linked, cx));
                panel.update_all(cx);
                panel.start_update("codex", None, cx);
                panel.refresh_providers("primary", cx);
                assert!(panel.write("codex", json!({}), cx).is_none());
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("provider-update-all").is_none());
        assert!(primary_calls.try_recv().is_err());
    }

    #[gpui::test]
    fn linked_config_responses_are_ignored_after_scope_or_permission_changes(
        cx: &mut gpui::TestAppContext,
    ) {
        let first = "linked-stale-scope";
        let second = "linked-stale-permission";
        let data = scope_data(vec![
            environment("primary", permissions(&[ScopeRequirement::SettingsWrite])),
            environment(first, permissions(&[ScopeRequirement::OrchestrationRead])),
            environment(second, permissions(&[ScopeRequirement::OrchestrationRead])),
        ]);
        let (panel, _, ref mut cx) = open(cx, data);
        let (first_actions, first_calls) = async_channel::unbounded();
        let (second_actions, second_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(first, Some(first_actions));
        crate::environments::set_sender_for_test(second, Some(second_actions));

        select_environment(&panel, cx, first);
        let Ok(Action::Call { token, .. }) = first_calls.try_recv() else {
            panic!("first config read");
        };
        select_environment(&panel, cx, second);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(provider_config(json!({}), json!([]))),
                    cx,
                );
            });
        });
        cx.update(|_, cx| {
            assert!(!panel.read(cx).linked.contains_key(first));
        });

        let Ok(Action::Call { token, .. }) = second_calls.try_recv() else {
            panic!("second config read");
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_data(
                        scope_data(vec![
                            environment("primary", permissions(&[ScopeRequirement::SettingsWrite])),
                            environment(first, permissions(&[ScopeRequirement::OrchestrationRead])),
                            environment(second, PermissionState::denied()),
                        ]),
                        cx,
                    );
                });
                panel.scope_changed(cx);
                panel.on_call(
                    token,
                    CallEvent::Done(provider_config(json!({}), json!([]))),
                    cx,
                );
            });
        });
        cx.update(|_, cx| {
            assert!(!panel.read(cx).linked.contains_key(second));
        });
        crate::environments::set_sender_for_test(first, None);
        crate::environments::set_sender_for_test(second, None);
    }

    #[gpui::test]
    fn linked_model_writes_respect_read_only_permissions(cx: &mut gpui::TestAppContext) {
        let linked = "linked-model-permissions";
        let data = scope_data(vec![
            environment("primary", permissions(&[ScopeRequirement::SettingsWrite])),
            environment(linked, permissions(&[ScopeRequirement::OrchestrationRead])),
        ]);
        let (panel, _, ref mut cx) = open(cx, data);
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let catalog = Catalog::decode(provider_config(
            json!({}),
            json!([{"slug": "a", "name": "A", "isCustom": false}]),
        ))
        .expect("linked catalog");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(linked.to_owned(), catalog, cx);
            });
        });
        select_environment(&panel, cx, linked);
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(!panel.can_write_model_preferences_for(linked, cx));
            assert!(!panel.can_manage_custom_models_for(linked, cx));
        });
        drain(&linked_calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_data(
                        scope_data(vec![
                            environment("primary", permissions(&[ScopeRequirement::SettingsWrite])),
                            environment(
                                linked,
                                permissions(&[
                                    ScopeRequirement::OrchestrationRead,
                                    ScopeRequirement::SettingsWrite,
                                ]),
                            ),
                        ]),
                        cx,
                    );
                });
                panel.scope_changed(cx);
            });
        });
        let catalog = Catalog::decode(provider_config(
            json!({}),
            json!([{"slug": "a", "name": "A", "isCustom": false}]),
        ))
        .expect("linked catalog");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(linked.to_owned(), catalog, cx);
                assert!(panel.can_write_model_preferences_for(linked, cx));
                assert!(!panel.can_manage_custom_models_for(linked, cx));
                drain(&linked_calls);
                panel.toggle_model_favorite_for(linked, "codex", "a", cx);
            });
        });
        let Ok(Action::Call { call, payload, .. }) = linked_calls.try_recv() else {
            panic!("settings write should use the linked sender");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["setModelFavorites"][0]["provider"],
            "codex"
        );
        drain(&linked_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(
                    panel
                        .write_custom_models_for(
                            linked,
                            "codex",
                            "codex",
                            &[crate::settings_models::CustomModel {
                                slug: "mine".to_owned(),
                                name: "Mine".to_owned(),
                                capabilities: None,
                            }],
                            cx,
                        )
                        .is_none()
                );
            });
        });
        assert!(linked_calls.try_recv().is_err());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_data(
                        scope_data(vec![
                            environment("primary", permissions(&[ScopeRequirement::SettingsWrite])),
                            environment(
                                linked,
                                permissions(&[
                                    ScopeRequirement::OrchestrationRead,
                                    ScopeRequirement::ProvidersManage,
                                ]),
                            ),
                        ]),
                        cx,
                    );
                });
                panel.scope_changed(cx);
            });
        });
        let catalog = Catalog::decode(provider_config(
            json!({}),
            json!([{"slug": "a", "name": "A", "isCustom": false}]),
        ))
        .expect("linked catalog");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(linked.to_owned(), catalog, cx);
                assert!(!panel.can_write_model_preferences_for(linked, cx));
                assert!(panel.can_manage_custom_models_for(linked, cx));
                drain(&linked_calls);
                assert!(
                    panel
                        .write_custom_models_for(
                            linked,
                            "codex",
                            "codex",
                            &[crate::settings_models::CustomModel {
                                slug: "mine".to_owned(),
                                name: "Mine".to_owned(),
                                capabilities: None,
                            }],
                            cx,
                        )
                        .is_some()
                );
            });
        });
        let Ok(Action::Call { call, payload, .. }) = linked_calls.try_recv() else {
            panic!("custom model write should use the linked sender");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(payload["providerInstanceMutation"]["instanceId"], "codex");
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn stale_linked_write_responses_do_not_touch_the_current_scope(cx: &mut gpui::TestAppContext) {
        let linked = "linked-stale-write";
        let data = scope_data(vec![
            environment(
                "primary",
                permissions(&[
                    ScopeRequirement::SettingsWrite,
                    ScopeRequirement::ProvidersManage,
                ]),
            ),
            environment(
                linked,
                permissions(&[
                    ScopeRequirement::OrchestrationRead,
                    ScopeRequirement::SettingsWrite,
                    ScopeRequirement::ProvidersManage,
                ]),
            ),
        ]);
        let (panel, _, ref mut cx) = open(cx, data);
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let primary_settings = json!({"favorites": [{"provider": "codex", "model": "primary"}]});
        let linked_settings = json!({"favorites": [{"provider": "codex", "model": "linked"}]});
        let catalog = Catalog::decode(provider_config(
            linked_settings,
            json!([{"slug": "a", "name": "A", "isCustom": false}]),
        ))
        .expect("linked catalog");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.settings = primary_settings.clone();
                panel.set_environment_catalog(linked.to_owned(), catalog, cx);
            });
        });
        select_environment(&panel, cx, linked);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.write_model_patch_for(
                    linked,
                    crate::settings_models::set_model_favorite("codex", "a", true),
                    cx,
                ));
            });
        });
        let Ok(Action::Call { token, .. }) = linked_calls.try_recv() else {
            panic!("linked write");
        };
        select_environment(&panel, cx, "primary");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"favorites": [
                        {"provider": "codex", "model": "server"}
                    ]})),
                    cx,
                );
            });
        });
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(!panel.linked.contains_key(linked));
            assert_eq!(panel.settings, primary_settings);
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn overlapping_linked_model_writes_reconcile_with_the_owning_server(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-model-overlap";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants.clone()),
                environment(linked, grants),
            ]),
        );
        let (actions, calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(actions));
        select_environment(&panel, cx, linked);
        let (read, call, _) = expect_call(&calls);
        assert_eq!(call, Call::GetConfig);
        let config = provider_config(json!({}), json!([]));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(read, CallEvent::Done(config.clone()), cx);
                for slug in ["first", "second"] {
                    assert!(panel.write_model_patch_for(
                        linked,
                        crate::settings_models::set_model_favorite("codex", slug, true),
                        cx,
                    ));
                }
            });
        });
        let (first, first_call, _) = expect_call(&calls);
        let (second, second_call, _) = expect_call(&calls);
        assert_eq!(first_call, Call::UpdateSettings);
        assert_eq!(second_call, Call::UpdateSettings);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(second, CallEvent::Failed("second rejected".into()), cx);
                assert!(calls.try_recv().is_err());
                panel.on_call(first, CallEvent::Failed("first rejected".into()), cx);
            });
        });
        let (reload, call, _) = expect_call(&calls);
        assert_eq!(call, Call::GetConfig);
        assert!(primary_calls.try_recv().is_err());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(reload, CallEvent::Done(config), cx);
                assert_eq!(panel.environment_settings(linked), Some(&json!({})));
            });
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn writes_check_the_owning_environment_and_managed_fields(cx: &mut gpui::TestAppContext) {
        let environment = |id: &str, permission| Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission,
        };
        let data = |primary_permission| ScopeData {
            ready: true,
            environments: vec![
                environment("primary", primary_permission),
                environment(
                    "linked",
                    PermissionState::granted(ScopeRequirement::ProvidersManage),
                ),
            ],
            projects: Vec::new(),
        };
        let initial_scope = data(PermissionState::granted(ScopeRequirement::SettingsWrite));
        let allowed_scope = data(PermissionState::granted(ScopeRequirement::ProvidersManage));
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut scope = ScopeBar::new(window, cx);
                scope.set_data(initial_scope, cx);
                scope
            });
            ProvidersPanel::new(actions, scope, window, cx)
        });
        let settings = json!({"providerInstances": {"kiro": {
            "driver": "kiro", "config": {"binaryPath": "/managed/kiro"}
        }}});
        let config = json!({
            "providers": [{
                "driver": "kiro", "instanceId": "kiro", "models": [],
                "enabled": true, "installed": true, "status": "ready"
            }],
            "settings": settings,
            "managedPolicy": {"organization": "Example", "limits": {
                "providers": {"lockedInstanceFields": {"kiro": ["config.binaryPath"]}}
            }}
        });
        let catalog = Catalog::decode(config).expect("provider config");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.instances = catalog.instance_rows();
                panel.settings = settings;
                panel.managed_policy = catalog.managed_policy;
                let saved = panel
                    .selected_instance(cx)
                    .map(|row| panel.base_of(row))
                    .unwrap();
                let mut renamed = saved.clone();
                renamed["displayName"] = json!("My provider");
                assert!(panel.write("kiro", renamed.clone(), cx).is_none());
                panel
                    .scope
                    .update(cx, |bar, cx| bar.set_data(allowed_scope, cx));
                let changed = model::with_runtime(&saved, "binaryPath", "/elsewhere/kiro");
                assert!(panel.write("kiro", changed, cx).is_none());
                assert!(calls.try_recv().is_err());
                assert!(panel.write("kiro", renamed, cx).is_some());
            });
        });
        let Ok(Action::Call { call, payload, .. }) = calls.try_recv() else {
            panic!("an allowed update reaches the attached environment");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["providerInstanceMutation"]["instance"]["config"]["binaryPath"],
            "/managed/kiro"
        );
    }

    #[gpui::test]
    fn update_all_sends_scoped_updates_and_applies_replies(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(PermissionState::granted(ScopeRequirement::ProvidersManage)),
        );
        let settings = json!({"providerInstances": {
            "codex": {"driver": "codex"},
            "claudeAgent": {"driver": "claudeAgent"}
        }});
        seed(
            &panel,
            cx,
            json!([
                provider("codex", "codex", "Codex", behind("npm i -g codex")),
                provider(
                    "claudeAgent",
                    "claudeAgent",
                    "Claude",
                    behind("npm i -g claude")
                ),
            ]),
            settings,
            None,
        );
        let notices = notices(&panel, cx);
        draw(cx);
        click(cx, "provider-update-all");

        let (codex_token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateProvider);
        assert_eq!(payload, json!({"provider": "codex", "instanceId": "codex"}));
        let (claude_token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateProvider);
        assert_eq!(
            payload,
            json!({"provider": "claudeAgent", "instanceId": "claudeAgent"})
        );
        assert_eq!(cx.update(|_, cx| panel.read(cx).updates.len()), 2);

        let codex_done = updated(
            "codex",
            "codex",
            "Codex",
            json!({"status": "succeeded", "message": "Provider updated."}),
        );
        let claude_running = provider(
            "claudeAgent",
            "claudeAgent",
            "Claude",
            behind("npm i -g claude"),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    codex_token,
                    CallEvent::Done(json!({"providers": [codex_done, claude_running]})),
                    cx,
                );
            });
        });
        assert_eq!(cx.update(|_, cx| panel.read(cx).updates.len()), 1);
        assert!(cx.update(|_, cx| panel.read(cx).update_all));

        let claude_done = updated(
            "claudeAgent",
            "claudeAgent",
            "Claude",
            json!({"status": "succeeded", "message": "Provider updated."}),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    claude_token,
                    CallEvent::Done(json!({"providers": [codex_done, claude_done]})),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).updates.is_empty()));
        assert!(!cx.update(|_, cx| panel.read(cx).update_all));
        let (title, _, error) = notices.try_recv().expect("summary toast");
        assert_eq!(title, "2 providers updated");
        assert!(!error);
    }

    #[gpui::test]
    fn update_all_counts_only_its_own_requests(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(PermissionState::granted(ScopeRequirement::ProvidersManage)),
        );
        seed(
            &panel,
            cx,
            json!([
                provider("codex", "codex", "Codex", behind("npm i -g codex")),
                provider(
                    "claudeAgent",
                    "claudeAgent",
                    "Claude",
                    behind("npm i -g claude")
                ),
            ]),
            json!({"providerInstances": {
                "codex": {"driver": "codex"},
                "claudeAgent": {"driver": "claudeAgent"},
            }}),
            None,
        );
        let notices = notices(&panel, cx);
        click(cx, "provider-update-codex");
        let (single, _, _) = expect_call(&calls);
        click(cx, "provider-update-all");
        let (batch, _, payload) = expect_call(&calls);
        assert_eq!(payload["instanceId"], "claudeAgent");
        assert!(calls.try_recv().is_err());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(batch, CallEvent::Failed("Batch failure".to_owned()), cx);
            });
        });
        assert!(!cx.update(|_, cx| panel.read(cx).update_all));
        assert!(cx.update(|_, cx| panel.read(cx).update_pending("codex")));
        let (title, details, error) = notices.try_recv().expect("update-all result");
        assert_eq!(title, "Provider update failed");
        assert_eq!(details.as_deref(), Some("primary · Claude: Batch failure"));
        assert!(error);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(single, CallEvent::Failed("Single failure".to_owned()), cx);
            });
        });
        let (title, details, error) = notices.try_recv().expect("individual result");
        assert_eq!(title, "Could not update Codex");
        assert_eq!(details.as_deref(), Some("Single failure"));
        assert!(error);
    }

    #[gpui::test]
    fn update_all_fans_out_to_linked_environments_with_scoped_results(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-update";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
        ]);
        let (panel, calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants.clone()),
                environment(linked, grants),
            ]),
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        seed(
            &panel,
            cx,
            json!([provider(
                "codex",
                "codex",
                "Codex",
                behind("npm i -g codex")
            )]),
            json!({"providerInstances": {"codex": {"driver": "codex"}}}),
            None,
        );
        let catalog = Catalog::decode(json!({
            "providers": [provider(
                "claudeAgent",
                "claudeAgent",
                "Claude",
                behind("npm i -g claude")
            )],
            "settings": {"providerInstances": {"claudeAgent": {"driver": "claudeAgent"}}}
        }))
        .expect("linked catalog");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(linked.to_owned(), catalog, cx);
            });
        });
        let notices = notices(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.update_all(cx);
            });
        });
        let (primary_token, primary_call, primary_payload) = expect_call(&calls);
        assert_eq!(primary_call, Call::UpdateProvider);
        assert_eq!(primary_payload["instanceId"], "codex");
        let (linked_token, linked_call, linked_payload) = expect_call(&linked_calls);
        assert_eq!(linked_call, Call::UpdateProvider);
        assert_eq!(linked_payload["instanceId"], "claudeAgent");

        let primary_done = updated(
            "codex",
            "codex",
            "Codex",
            json!({"status": "succeeded", "message": "Provider updated."}),
        );
        let linked_failed = updated(
            "claudeAgent",
            "claudeAgent",
            "Claude",
            json!({"status": "failed", "message": "linked boom"}),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    primary_token,
                    CallEvent::Done(json!({"providers": [primary_done]})),
                    cx,
                );
                panel.on_call(
                    linked_token,
                    CallEvent::Done(json!({"providers": [linked_failed]})),
                    cx,
                );
            });
        });
        let (title, details, error) = notices.try_recv().expect("aggregate result");
        assert_eq!(title, "1 of 2 provider updates failed");
        assert_eq!(
            details.as_deref(),
            Some("linked-update · Claude: linked boom")
        );
        assert!(error);
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn editor_updates_show_errors_and_recommended_installs(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(PermissionState::granted(ScopeRequirement::ProvidersManage)),
        );
        seed(
            &panel,
            cx,
            json!([provider(
                "codex",
                "codex",
                "Codex",
                behind("npm i -g codex")
            )]),
            json!({"providerInstances": {"codex": {"driver": "codex"}}}),
            None,
        );
        let notices = notices(&panel, cx);
        click(cx, "provider-update-codex");
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateProvider);
        assert_eq!(payload, json!({"provider": "codex", "instanceId": "codex"}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Failed("npm exploded".to_owned()), cx);
            });
        });
        let (title, description, error) = notices.try_recv().expect("error toast");
        assert_eq!(title, "Could not update Codex");
        assert_eq!(description.as_deref(), Some("npm exploded"));
        assert!(error);

        let mut recommended = provider(
            "codex",
            "codex",
            "Codex",
            json!({
                "status": "behind_latest",
                "latestVersion": "2.0.0",
                "canUpdate": true,
                "canInstallVersion": true
            }),
        );
        recommended["compatibilityAdvisory"] = json!({
            "status": "broken",
            "message": "Use v1.5.0 for full support.",
            "recommendedVersion": "1.5.0"
        });
        seed(
            &panel,
            cx,
            json!([recommended]),
            json!({"providerInstances": {"codex": {"driver": "codex"}}}),
            None,
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-update-codex").is_some());
        click(cx, "provider-update-codex");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateProvider);
        assert_eq!(
            payload,
            json!({
                "provider": "codex",
                "instanceId": "codex",
                "targetVersion": "1.5.0"
            })
        );
    }

    #[gpui::test]
    fn continue_authentication_sends_consent_and_refreshes(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(PermissionState::granted(ScopeRequirement::ProvidersManage)),
        );
        let mut acp = provider(
            "acpRegistry_antigravity",
            "acpRegistry",
            "Antigravity",
            json!({"status": "unknown"}),
        );
        acp["auth"] = json!({
            "status": "unauthenticated",
            "action": {
                "elicitationId": "google-login-1",
                "url": "https://accounts.google.com/login",
                "message": "Continue with Google"
            }
        });
        seed(
            &panel,
            cx,
            json!([acp]),
            json!({"providerInstances": {
                "acpRegistry_antigravity": {"driver": "acpRegistry", "enabled": true}
            }}),
            None,
        );
        let notices = notices(&panel, cx);
        draw(cx);
        assert!(
            cx.debug_bounds("provider-auth-acpRegistry_antigravity")
                .is_some()
        );
        click(cx, "provider-auth-acpRegistry_antigravity");
        assert!(
            cx.platform().opened_url().is_none(),
            "browser waits for server consent"
        );
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::AcceptUrlAuth);
        assert_eq!(
            payload,
            json!({
                "instanceId": "acpRegistry_antigravity",
                "elicitationId": "google-login-1"
            })
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({"accepted": false})), cx);
            });
        });
        let (title, _, error) = notices.try_recv().expect("expired notice");
        assert_eq!(title, "Authentication request expired");
        assert!(!error);

        assert!(
            cx.platform().opened_url().is_none(),
            "expired requests do not open the browser"
        );
        click(cx, "provider-auth-acpRegistry_antigravity");
        let (token, call, _) = expect_call(&calls);
        assert_eq!(call, Call::AcceptUrlAuth);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({"accepted": true})), cx);
            });
        });
        assert_eq!(
            cx.platform().opened_url().as_deref(),
            Some("https://accounts.google.com/login")
        );
        let (_, call, _) = expect_call(&calls);
        assert_eq!(call, Call::RefreshProviders);
        assert!(cx.update(|_, cx| panel.read(cx).refreshing.is_some()));
    }

    #[gpui::test]
    fn managed_policy_and_permissions_hide_update_actions(cx: &mut gpui::TestAppContext) {
        let (panel, _calls, ref mut cx) = open(
            cx,
            scope(PermissionState::granted(ScopeRequirement::ProvidersManage)),
        );
        seed(
            &panel,
            cx,
            json!([provider(
                "claudeAgent",
                "claudeAgent",
                "Claude",
                behind("npm i -g claude")
            )]),
            json!({"providerInstances": {"claudeAgent": {"driver": "claudeAgent"}}}),
            Some(json!({
                "organization": "Example",
                "limits": {"providers": {"allowedDrivers": ["codex"]}}
            })),
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-update-all").is_none());
        assert!(cx.debug_bounds("provider-update-claudeAgent").is_none());

        let (panel, _calls, ref mut cx) = open(
            cx,
            scope(PermissionState::granted(ScopeRequirement::SettingsWrite)),
        );
        seed(
            &panel,
            cx,
            json!([provider(
                "codex",
                "codex",
                "Codex",
                behind("npm i -g codex")
            )]),
            json!({"providerInstances": {"codex": {"driver": "codex"}}}),
            None,
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-update-all").is_none());
        assert!(cx.debug_bounds("provider-update-codex").is_none());
    }

    #[gpui::test]
    fn http_usage_source_keeps_kind_and_sibling_secrets_on_its_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-usage-source-kind";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants.clone()),
                environment(linked, grants),
            ]),
        );
        let linked_settings = json!({
            "usageLimitSources": {
                "cliproxy-shared": {
                    "kind": "cliproxy",
                    "url": "https://shared.test",
                    "managementKey": crate::secret_source::REDACTED,
                    "enabled": false
                },
                "http-existing": {
                    "kind": "http",
                    "label": "Existing quota",
                    "url": "https://existing.test",
                    "managementKey": {"provider": "vault", "reference": "quota#token"},
                    "enabled": true
                }
            }
        });
        seed(&panel, cx, json!([]), json!({}), None);
        let catalog = Catalog::decode(provider_config(linked_settings.clone(), json!([]))).unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(linked.to_owned(), catalog, cx);
            });
        });
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        select_environment(&panel, cx, linked);
        let notices = notices(&panel, cx);

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_http(window, cx);
                panel.fill_usage_source_for_test(
                    "https://shared.test",
                    "Shared quota",
                    "token",
                    window,
                    cx,
                );
                panel.submit_hub(cx);
            });
        });

        let (token, call, payload) = expect_call(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        let additions = payload["patch"]["usageLimitSources"].as_object().unwrap();
        assert_eq!(additions.len(), 1);
        let added = &additions["http-shared.test"];
        assert_eq!(added["kind"], "http");
        assert_eq!(added["label"], "Shared quota");
        assert_eq!(added["managementKey"], "token");
        assert!(primary_calls.try_recv().is_err());

        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let settings = panel.environment_settings(linked).unwrap();
            assert_eq!(
                settings["usageLimitSources"]["cliproxy-shared"]["managementKey"],
                crate::secret_source::REDACTED
            );
            assert_eq!(
                settings["usageLimitSources"]["cliproxy-shared"]["enabled"],
                false
            );
            assert_eq!(
                settings["usageLimitSources"]["http-existing"]["managementKey"],
                json!({"provider": "vault", "reference": "quota#token"})
            );
            assert_eq!(
                settings["usageLimitSources"]["http-shared.test"]["managementKey"],
                crate::secret_source::REDACTED
            );
        });

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Failed("rejected".into()), cx);
            });
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).environment_settings(linked).cloned()),
            Some(linked_settings.clone())
        );
        let (title, _, error) = notices.try_recv().expect("usage write failure");
        assert_eq!(title, "Could not save usage provider");
        assert!(error);
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn health_interval_uses_the_selected_environments_own_overrides(cx: &mut gpui::TestAppContext) {
        let linked = "linked-health-overrides";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants.clone()),
                environment(linked, grants),
            ]),
        );
        seed(
            &panel,
            cx,
            json!([]),
            json!({"backgroundActivity": {
                "schemaVersion": 1,
                "profile": "custom",
                "baseProfile": "balanced",
                "overrides": {
                    "automaticGitFetchInterval": 111,
                    "providerHealthRefreshInterval": 1000
                }
            }}),
            None,
        );
        let catalog = Catalog::decode(provider_config(
            json!({"backgroundActivity": {
                "schemaVersion": 1,
                "profile": "custom",
                "baseProfile": "performance",
                "overrides": {
                    "automaticGitFetchInterval": 777,
                    "providerHealthRefreshInterval": 5000,
                    "pauseWhenOnBattery": true
                }
            }}),
            json!([]),
        ))
        .unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(linked.to_owned(), catalog, cx);
            });
        });
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        select_environment(&panel, cx, linked);

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.set_health(90, window, cx));
        });
        let (_, call, payload) = expect_call(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        let activity = &payload["patch"]["backgroundActivity"];
        assert_eq!(activity["baseProfile"], "performance");
        assert_eq!(
            activity["overrides"]["automaticGitFetchInterval"],
            json!(777)
        );
        assert_eq!(
            activity["overrides"]["providerHealthRefreshInterval"],
            json!(90000)
        );
        assert_eq!(activity["overrides"]["pauseWhenOnBattery"], json!(true));
        assert!(primary_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn mixed_idle_scope_fans_out_per_environment_and_rolls_back(cx: &mut gpui::TestAppContext) {
        let linked = "linked-idle-mixed";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants.clone()),
                environment(linked, grants),
            ]),
        );
        let primary_settings = json!({"idleCompaction": "onReturn"});
        let linked_settings = json!({
            "compactIdleThreads": true,
            "backgroundActivity": {"profile": "battery-saver"}
        });
        seed(&panel, cx, json!([]), primary_settings.clone(), None);
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.sync_environment_providers(cx);
            });
        });
        let (config_token, call, _) = expect_call(&linked_calls);
        assert_eq!(call, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    config_token,
                    CallEvent::Done(provider_config(linked_settings.clone(), json!([]))),
                    cx,
                );
            });
        });
        let notices = notices(&panel, cx);

        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert_eq!(
                panel.idle_settings_targets(cx),
                vec!["primary".to_owned(), linked.to_owned()]
            );
            assert!(panel.idle_write_targets(cx).is_ok());
            let primary = panel.environment_settings("primary").unwrap();
            let remote = panel.environment_settings(linked).unwrap();
            assert!(crate::settings_provider_extras::idle_state(&[primary, remote]).mixed);
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.write_idle_mode(
                    crate::settings_provider_extras::IdleMode::BeforeCacheExpires,
                    cx,
                ));
            });
        });

        let (primary_token, primary_call, primary_payload) = expect_call(&primary_calls);
        let (linked_token, linked_call, linked_payload) = expect_call(&linked_calls);
        assert_eq!(primary_call, Call::UpdateSettings);
        assert_eq!(linked_call, Call::UpdateSettings);
        assert!(cx.update(|_, cx| panel.read(cx).linked_writes.contains_key(&linked_token)));
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert_eq!(panel.scope_key, panel.current_scope_key(cx));
            assert!(panel.linked.contains_key(linked));
            assert_eq!(
                panel
                    .linked_writes
                    .get(&linked_token)
                    .map(|write| &write.scope),
                panel.scope_key.as_ref()
            );
        });
        assert_eq!(
            primary_payload["patch"],
            json!({"idleCompaction": "beforeCacheExpires"})
        );
        assert_eq!(linked_payload["patch"], json!({"compactIdleThreads": true}));
        let background = cx.update(|_, cx| {
            panel.read(cx).environment_settings(linked).unwrap()["backgroundActivity"].clone()
        });
        assert_eq!(background, json!({"profile": "battery-saver"}));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(linked_token, CallEvent::Failed("offline".into()), cx);
            });
        });
        assert!(cx.update(|_, cx| !panel.read(cx).linked_writes.contains_key(&linked_token)));
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).environment_settings(linked).cloned()),
            Some(linked_settings.clone())
        );
        let (title, _, error) = notices.try_recv().expect("idle write failure");
        assert_eq!(title, "Could not save compact idle thread settings");
        assert!(error);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(primary_token, CallEvent::Failed("offline".into()), cx);
            });
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).settings.clone()),
            primary_settings
        );
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).environment_settings(linked).cloned()),
            Some(linked_settings.clone())
        );
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn add_wizard_creates_an_accented_configured_instance(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open_with_overlay(cx, scope(grants));
        seed(
            &panel,
            cx,
            json!([provider(
                "codex",
                "codex",
                "Codex",
                behind("npm i -g codex")
            )]),
            json!({}),
            None,
        );
        draw(cx);
        click(cx, "provider-add-icon");
        click(cx, "provider-driver-claudeAgent");
        click(cx, "provider-add-next");

        let picker = cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.add_label.update(cx, |state, cx| {
                    state.set_value("Work", window, cx);
                });
                panel.add_label_changed(window, cx);
                panel.dialog.as_ref().unwrap().accent_picker.clone()
            })
        });
        cx.update(|window, cx| {
            picker.update(cx, |picker, cx| {
                picker.set_value("#1d4ed8", window, cx);
                picker.commit_hex(window, cx);
            });
        });
        draw(cx);
        click(cx, "provider-add-next");
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let input = panel
                    .dialog
                    .as_ref()
                    .unwrap()
                    .runtime
                    .inputs
                    .iter()
                    .find(|(key, _)| *key == "binaryPath")
                    .map(|(_, input)| input.clone())
                    .unwrap();
                input.update(cx, |state, cx| state.set_value("/opt/claude", window, cx));
                panel.commit_add_runtime("binaryPath", cx);
            });
        });
        draw(cx);
        click(cx, "provider-add-confirm");

        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({
                "patch": {},
                "providerInstanceMutation": {
                    "operation": "create",
                    "instanceId": "claudeAgent_work",
                    "instance": {
                        "driver": "claudeAgent",
                        "enabled": true,
                        "displayName": "Work",
                        "accentColor": "#1d4ed8",
                        "config": {"binaryPath": "/opt/claude"},
                    },
                },
            })
        );
    }

    #[gpui::test]
    fn acp_registry_search_prepare_and_auth_use_scoped_payloads(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open_with_overlay(cx, scope(grants));
        seed(
            &panel,
            cx,
            json!([provider(
                "codex",
                "codex",
                "Codex",
                behind("npm i -g codex")
            )]),
            json!({}),
            None,
        );
        draw(cx);
        click(cx, "provider-add-icon");
        click(cx, "provider-show-more");

        let (search_token, search_call, search_payload) = expect_call(&calls);
        assert_eq!(search_call, Call::SearchAcpRegistry);
        assert_eq!(search_payload, json!({"query": "", "limit": 512}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    search_token,
                    CallEvent::Done(json!({"agents": [{
                        "id": "devin",
                        "name": "Devin",
                        "version": "1.2.3",
                        "description": "A test agent",
                        "authors": [],
                        "license": null,
                        "website": null,
                        "repository": null,
                        "icon": "https://cdn.agentclientprotocol.com/devin.svg",
                        "distribution": "binary",
                        "integrity": "sha256"
                    }]})),
                    cx,
                );
            });
        });
        draw(cx);
        let scroll_at = cx.debug_bounds("provider-add-body").unwrap().center();
        cx.simulate_event(gpui::ScrollEvent {
            position: scroll_at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-400.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        draw(cx);
        click(cx, "provider-acp-add-0");

        let (prepare_token, prepare_call, prepare_payload) = expect_call(&calls);
        assert_eq!(prepare_call, Call::PrepareAcpRegistryAgent);
        assert_eq!(prepare_payload, json!({"agentId": "devin"}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    prepare_token,
                    CallEvent::Done(json!({
                        "agentId": "devin",
                        "version": "1.2.3",
                        "distribution": "binary",
                        "prepared": true
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "provider-add-confirm");

        let (create_token, create_call, create_payload) = expect_call(&calls);
        assert_eq!(create_call, Call::UpdateSettings);
        assert_eq!(
            create_payload["providerInstanceMutation"],
            json!({
                "operation": "create",
                "instanceId": "acpRegistry_devin",
                "instance": {
                    "driver": "acpRegistry",
                    "enabled": true,
                    "displayName": "Devin",
                    "config": {
                        "agentId": "devin",
                        "distribution": "binary",
                        "registryIconUrl": "https://cdn.agentclientprotocol.com/devin.svg"
                    }
                }
            })
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(create_token, CallEvent::Done(json!({"settings": {}})), cx);
            });
        });
        draw(cx);

        let (auth_token, auth_call, auth_payload) = expect_call(&calls);
        assert_eq!(auth_call, Call::ProviderAuthSubscribe);
        assert_eq!(auth_payload, json!({"instanceId": "acpRegistry_devin"}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    auth_token,
                    CallEvent::Progress(json!({
                        "instanceId": "acpRegistry_devin",
                        "phase": "idle",
                        "flowId": null,
                        "authorizationUrl": null,
                        "expiresAt": null,
                        "message": null,
                        "methods": [{
                            "id": "agent",
                            "name": "Agent account",
                            "description": null,
                            "type": "agent"
                        }],
                        "interaction": null
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "provider-auth-start");

        let (start_token, start_call, start_payload) = expect_call(&calls);
        assert_eq!(start_call, Call::ProviderAuthStart);
        assert_eq!(
            start_payload,
            json!({
                "instanceId": "acpRegistry_devin",
                "callbackMode": "server",
                "methodId": "agent"
            })
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    start_token,
                    CallEvent::Done(json!({
                        "instanceId": "acpRegistry_devin",
                        "phase": "waiting",
                        "flowId": "flow-1",
                        "authorizationUrl": null,
                        "expiresAt": null,
                        "message": null,
                        "interaction": {
                            "type": "browser",
                            "id": "browser-1",
                            "url": "https://example.com/sign-in",
                            "requiresConsent": true,
                            "acceptsCallback": true
                        }
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        let scroll_at = cx.debug_bounds("provider-auth-body").unwrap().center();
        cx.simulate_event(gpui::ScrollEvent {
            position: scroll_at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-400.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        draw(cx);
        click(cx, "provider-auth-open");

        let (_, respond_call, respond_payload) = expect_call(&calls);
        assert_eq!(respond_call, Call::ProviderAuthRespond);
        assert_eq!(
            respond_payload,
            json!({
                "instanceId": "acpRegistry_devin",
                "flowId": "flow-1",
                "interactionId": "browser-1",
                "response": {"type": "browser", "action": "accept"}
            })
        );
    }

    #[gpui::test]
    fn acp_local_command_creates_without_an_auth_stage(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open_with_overlay(cx, scope(grants));
        seed(
            &panel,
            cx,
            json!([provider(
                "codex",
                "codex",
                "Codex",
                behind("npm i -g codex")
            )]),
            json!({}),
            None,
        );
        draw(cx);
        click(cx, "provider-add-icon");
        click(cx, "provider-show-more");
        let _ = expect_call(&calls);
        let scroll_at = cx.debug_bounds("provider-add-body").unwrap().center();
        cx.simulate_event(gpui::ScrollEvent {
            position: scroll_at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-400.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        draw(cx);
        click(cx, "provider-acp-local");

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let input = panel
                    .dialog
                    .as_ref()
                    .unwrap()
                    .runtime
                    .inputs
                    .iter()
                    .find(|(key, _)| *key == "commandPath")
                    .map(|(_, input)| input.clone())
                    .unwrap();
                input.update(cx, |state, cx| {
                    state.set_value("/usr/local/bin/dsh", window, cx);
                });
                panel.commit_add_runtime("commandPath", cx);
            });
        });
        draw(cx);
        click(cx, "provider-add-next");
        click(cx, "provider-add-confirm");

        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["providerInstanceMutation"],
            json!({
                "operation": "create",
                "instanceId": "acpRegistry_local_acp",
                "instance": {
                    "driver": "acpRegistry",
                    "enabled": true,
                    "displayName": "Local ACP",
                    "config": {
                        "source": "local",
                        "commandArgs": [],
                        "commandPath": "/usr/local/bin/dsh"
                    }
                }
            })
        );
    }

    #[gpui::test]
    fn the_instance_editor_reuses_the_accent_picker(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open_with_overlay(cx, scope(grants));
        seed(
            &panel,
            cx,
            json!([provider(
                "claudeAgent",
                "claudeAgent",
                "Claude",
                behind("npm i -g claude")
            )]),
            json!({"providerInstances": {"claudeAgent": {"driver": "claudeAgent"}}}),
            None,
        );
        draw(cx);
        let picker = cx.update(|_, cx| panel.read(cx).accent.clone());
        cx.update(|window, cx| {
            picker.update(cx, |picker, cx| {
                picker.set_value("#facc15", window, cx);
                picker.commit_hex(window, cx);
            });
        });

        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({
                "patch": {},
                "providerInstanceMutation": {
                    "operation": "upsert",
                    "instanceId": "claudeAgent",
                    "instance": {"driver": "claudeAgent", "accentColor": "#facc15"},
                },
            })
        );
    }
    fn seed_local_acp(panel: &Entity<ProvidersPanel>, cx: &mut VisualTestContext) {
        seed(
            panel,
            cx,
            json!([provider(
                "acpLocal",
                "acpRegistry",
                "Local ACP",
                Value::Null
            )]),
            json!({
                "providerInstances": {
                    "acpLocal": {
                        "driver": "acpRegistry",
                        "enabled": true,
                        "config": {
                            "source": "local",
                            "commandPath": "/bin/dsh",
                            "commandArgs": ["--flag", "arg1"]
                        }
                    }
                }
            }),
            None,
        );
    }

    #[gpui::test]
    fn providers_rows_setup_target_opens_and_reports_missing(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, _calls, ref mut cx) = open(cx, scope(grants));
        seed(
            &panel,
            cx,
            json!([
                provider("codex", "codex", "Codex", behind("npm i -g codex")),
                provider(
                    "claudeAgent",
                    "claudeAgent",
                    "Claude",
                    behind("npm i -g claude")
                ),
            ]),
            json!({
                "providerInstances": {
                    "codex": {"driver": "codex"},
                    "claudeAgent": {"driver": "claudeAgent"}
                }
            }),
            None,
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-update-codex").is_some());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_provider_setup("primary", "claudeAgent", cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("provider-update-claudeAgent").is_some());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.apply_provider_snapshot(
                    &json!({
                        "providers": [provider("codex", "codex", "Codex", behind("npm i -g codex"))],
                    }),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("provider-missing-target").is_some());
        assert!(cx.debug_bounds("provider-update-claudeAgent").is_none());
    }

    #[gpui::test]
    fn providers_rows_stale_selection_falls_back_to_first(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, _calls, ref mut cx) = open(cx, scope(grants));
        seed(
            &panel,
            cx,
            json!([
                provider("codex", "codex", "Codex", Value::Null),
                provider(
                    "claudeAgent",
                    "claudeAgent",
                    "Claude",
                    behind("npm i -g claude")
                ),
            ]),
            json!({
                "providerInstances": {
                    "codex": {"driver": "codex"},
                    "claudeAgent": {"driver": "claudeAgent"}
                }
            }),
            None,
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.selected = Some("deleted".to_owned());
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.apply_provider_snapshot(
                    &json!({
                        "providers": [provider("claudeAgent", "claudeAgent", "Claude", behind("npm i -g claude"))],
                    }),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("provider-missing-target").is_none());
        assert!(cx.debug_bounds("provider-update-claudeAgent").is_some());
    }

    #[gpui::test]
    fn providers_rows_empty_scope_shows_no_missing_note(cx: &mut gpui::TestAppContext) {
        let (panel, _calls, ref mut cx) = open(
            cx,
            scope(permissions(&[ScopeRequirement::OrchestrationRead])),
        );
        seed(&panel, cx, json!([]), json!({}), None);
        draw(cx);
        assert!(cx.debug_bounds("provider-missing-target").is_none());
    }

    #[gpui::test]
    fn providers_rows_local_acp_arguments_edit_and_write(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open(cx, scope(grants));
        seed_local_acp(&panel, cx);
        draw(cx);
        assert!(cx.debug_bounds("provider-arg-add").is_some());
        assert!(cx.debug_bounds("provider-arg-0-remove").is_some());

        click(cx, "provider-arg-add");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        let instance = &payload["providerInstanceMutation"]["instance"];
        assert_eq!(
            instance["config"]["commandArgs"],
            json!(["--flag", "arg1", ""])
        );
        assert_eq!(instance["config"]["source"], json!("local"));
        assert_eq!(instance["config"]["commandPath"], json!("/bin/dsh"));

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let input = panel.runtime_args[2].clone();
                input.update(cx, |state, cx| state.set_value("arg2", window, cx));
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.commit_runtime_arg_at("primary", "acpLocal", 2, cx));
            });
        });
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        let instance = &payload["providerInstanceMutation"]["instance"];
        assert_eq!(
            instance["config"]["commandArgs"],
            json!(["--flag", "arg1", "arg2"])
        );
        assert_eq!(instance["config"]["source"], json!("local"));
        assert_eq!(instance["config"]["commandPath"], json!("/bin/dsh"));

        click(cx, "provider-arg-0-remove");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        let instance = &payload["providerInstanceMutation"]["instance"];
        assert_eq!(instance["config"]["commandArgs"], json!(["arg1", "arg2"]));
        assert_eq!(instance["config"]["source"], json!("local"));
        assert_eq!(instance["config"]["commandPath"], json!("/bin/dsh"));
    }

    #[gpui::test]
    fn providers_rows_local_acp_arguments_preview_only_under_lock(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open(cx, scope(grants));
        let managed_policy = json!({
            "organization": "Example",
            "limits": {"providers": {"lockedInstanceFields": {"acpRegistry": ["config.commandArgs"]}}}
        });
        seed(
            &panel,
            cx,
            json!([provider(
                "acpLocal",
                "acpRegistry",
                "Local ACP",
                Value::Null
            )]),
            json!({
                "providerInstances": {
                    "acpLocal": {
                        "driver": "acpRegistry",
                        "enabled": true,
                        "config": {
                            "source": "local",
                            "commandPath": "/bin/dsh",
                            "commandArgs": ["--flag", "arg1"]
                        }
                    }
                }
            }),
            Some(managed_policy),
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-arg-add").is_none());
        assert!(cx.debug_bounds("provider-arg-0-remove").is_none());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(!panel.commit_runtime_arg_at("primary", "acpLocal", 0, cx));
            });
        });
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn providers_rows_local_acp_arguments_drop_revoked_write(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open(cx, scope(grants));
        seed_local_acp(&panel, cx);
        draw(cx);
        assert!(cx.debug_bounds("provider-arg-add").is_some());

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let input = panel.runtime_args[0].clone();
                input.update(cx, |state, cx| state.set_value("--edited", window, cx));
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission(
                        "primary",
                        PermissionState::granted(ScopeRequirement::SettingsWrite),
                        cx,
                    );
                });
                assert!(!panel.commit_runtime_arg_at("primary", "acpLocal", 0, cx));
            });
        });
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn providers_rows_local_acp_arguments_drop_stale_scope_and_instance(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-acp-stale-scope";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants),
                environment(linked, permissions(&[ScopeRequirement::OrchestrationRead])),
            ]),
        );
        seed_local_acp(&panel, cx);
        draw(cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(!panel.commit_runtime_arg_at("primary", "WRONG_ID", 0, cx));
            });
        });

        select_environment(&panel, cx, linked);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(!panel.commit_runtime_arg_at("primary", "acpLocal", 0, cx));
            });
        });
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn providers_rows_local_acp_arguments_write_through_linked_sender(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-acp-args";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants.clone()),
                environment(linked, grants),
            ]),
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));

        select_environment(&panel, cx, linked);
        let Ok(Action::Call { token, call, .. }) = linked_calls.try_recv() else {
            panic!("linked config read should use the linked sender");
        };
        assert_eq!(call, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({
                        "providers": [provider("acpLocal", "acpRegistry", "Local ACP", Value::Null)],
                        "settings": {
                            "providerInstances": {
                                "acpLocal": {
                                    "driver": "acpRegistry",
                                    "enabled": true,
                                    "config": {
                                        "source": "local",
                                        "commandPath": "/bin/dsh",
                                        "commandArgs": ["--flag"]
                                    }
                                }
                            }
                        },
                        "managedPolicy": null,
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("provider-arg-add").is_some());

        click(cx, "provider-arg-add");
        let (_, call, payload) = expect_call(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        let instance = &payload["providerInstanceMutation"]["instance"];
        assert_eq!(instance["config"]["commandArgs"], json!(["--flag", ""]));
        assert!(primary_calls.try_recv().is_err());

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let input = panel.runtime_args[1].clone();
                input.update(cx, |state, cx| state.set_value("arg2", window, cx));
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.commit_runtime_arg_at(linked, "acpLocal", 1, cx));
            });
        });
        let (_, call, payload) = expect_call(&linked_calls);
        assert_eq!(call, Call::UpdateSettings);
        let instance = &payload["providerInstanceMutation"]["instance"];
        assert_eq!(instance["config"]["commandArgs"], json!(["--flag", "arg2"]));
        assert_eq!(instance["config"]["source"], json!("local"));
        assert_eq!(instance["config"]["commandPath"], json!("/bin/dsh"));

        crate::environments::set_sender_for_test(linked, None);
    }
    fn install_state(phase: &str, operation_id: Option<&str>, can_remove: bool) -> Value {
        json!({
            "driver": "antigravity",
            "operationId": operation_id,
            "phase": phase,
            "downloadedBytes": 0,
            "totalBytes": null,
            "version": "1.0.0",
            "installedVersion": (phase == "succeeded").then_some("1.0.0"),
            "executablePath": (phase == "succeeded").then_some("/managed/agy"),
            "source": "managed",
            "canRemove": can_remove,
            "message": null
        })
    }

    fn auth_state(phase: &str, interaction: Value) -> Value {
        json!({
            "instanceId": "antigravity",
            "phase": phase,
            "flowId": "flow-1",
            "authorizationUrl": null,
            "message": null,
            "methods": [
                {"id": "google", "name": "Google", "description": null},
                {"id": "vertex", "name": "Vertex", "description": null}
            ],
            "interaction": interaction
        })
    }

    fn antigravity() -> Value {
        let mut provider = provider("antigravity", "antigravity", "Antigravity", Value::Null);
        provider["setup"] = json!({"canAuthenticate": true, "canInstall": true});
        provider["auth"] = json!({"status": "unauthenticated"});
        provider
    }

    #[gpui::test]
    fn setup_antigravity_runtime_lifecycle_and_update_required(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open_with_overlay(cx, scope(grants));
        let mut runtime = antigravity();
        runtime["installed"] = json!(false);
        seed(
            &panel,
            cx,
            json!([runtime.clone()]),
            json!({"providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}}}),
            None,
        );
        draw(cx);
        assert_eq!(expect_call(&calls).1, Call::ProviderAuthSubscribe);
        assert_eq!(expect_call(&calls).1, Call::ProviderInstallSubscribe);
        assert!(
            cx.debug_bounds("provider-install-start-antigravity")
                .is_some()
        );

        click(cx, "provider-install-start-antigravity");
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderInstallStart);
        assert_eq!(payload, json!({"instanceId": "antigravity"}));
        assert!(
            cx.debug_bounds("provider-install-start-antigravity")
                .is_some(),
            "the busy row stays painted"
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(install_state("downloading", Some("op-1"), false)),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("provider-install-cancel-antigravity")
                .is_some()
        );
        click(cx, "provider-install-cancel-antigravity");
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderInstallCancel);
        assert_eq!(
            payload,
            json!({"instanceId": "antigravity", "operationId": "op-1"})
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(install_state("cancelled", None, false)),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "provider-install-start-antigravity");
        let (token, call, _) = expect_call(&calls);
        assert_eq!(call, Call::ProviderInstallStart);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(install_state("succeeded", None, true)),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("provider-install-remove-antigravity")
                .is_some()
        );
        click(cx, "provider-install-remove-antigravity");
        click(cx, "provider-install-remove-confirm");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderInstallRemove);
        assert_eq!(payload, json!({"instanceId": "antigravity"}));

        let mut legacy = runtime;
        legacy.as_object_mut().unwrap().remove("setup");
        seed(
            &panel,
            cx,
            json!([legacy]),
            json!({"providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}}}),
            None,
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-setup-update-required").is_some());
    }

    #[gpui::test]
    fn setup_can_install_enable_and_auth_start_for_claude(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open_with_overlay(cx, scope(grants));
        let mut claude = provider("claudeAgent", "claudeAgent", "Claude", Value::Null);
        claude["setup"] = json!({"canAuthenticate": true, "canInstall": true});
        claude["installed"] = json!(false);
        claude["auth"] = json!({"status": "unauthenticated"});
        seed(
            &panel,
            cx,
            json!([claude.clone()]),
            json!({"providerInstances": {"claudeAgent": {"driver": "claudeAgent", "enabled": false}}}),
            None,
        );
        draw(cx);
        assert_eq!(expect_call(&calls).1, Call::ProviderAuthSubscribe);
        assert_eq!(expect_call(&calls).1, Call::ProviderInstallSubscribe);
        assert!(
            cx.debug_bounds("provider-setup-enable-claudeAgent")
                .is_some()
        );
        assert!(
            cx.debug_bounds("provider-install-start-claudeAgent")
                .is_some()
        );
        assert!(cx.debug_bounds("provider-auth-start-claudeAgent").is_some());
        click(cx, "provider-setup-enable-claudeAgent");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["providerInstanceMutation"]["instance"]["enabled"],
            json!(true)
        );

        claude["enabled"] = json!(true);
        seed(
            &panel,
            cx,
            json!([claude]),
            json!({"providerInstances": {"claudeAgent": {"driver": "claudeAgent", "enabled": true}}}),
            None,
        );
        let auth_token = cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel
                .setup_sessions
                .get(&setup::setup_key("primary", "claudeAgent"))
                .unwrap()
                .auth_stream
                .unwrap()
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    auth_token,
                    CallEvent::Progress(auth_state("idle", Value::Null)),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "provider-auth-start-claudeAgent");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderAuthStart);
        assert_eq!(
            payload,
            json!({"instanceId": "claudeAgent", "callbackMode": "server"})
        );
    }

    #[gpui::test]
    fn setup_auth_methods_credentials_and_redaction(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open_with_overlay(cx, scope(grants));
        let mut runtime = antigravity();
        runtime["installed"] = json!(true);
        runtime["auth"] = json!({
            "status": "authenticated",
            "email": "user@example.com",
            "type": "gemini-api-key"
        });
        seed(
            &panel,
            cx,
            json!([runtime]),
            json!({"providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}}}),
            None,
        );
        draw(cx);
        let (auth_token, _, _) = expect_call(&calls);
        assert_eq!(expect_call(&calls).1, Call::ProviderInstallSubscribe);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    auth_token,
                    CallEvent::Progress(auth_state("idle", Value::Null)),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("provider-auth-method-antigravity")
                .is_some()
        );
        click(cx, "provider-auth-method-antigravity");
        click(cx, "provider-auth-method-option-2");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    auth_token,
                    CallEvent::Progress(auth_state(
                        "waiting",
                        json!({
                            "type": "credentials",
                            "id": "credentials-1",
                            "fields": [
                                {"name": "apiKey", "label": "API key", "secret": true},
                                {"name": "project", "label": "Project", "secret": false}
                            ]
                        }),
                    )),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("provider-auth-credentials-submit-antigravity")
                .is_some()
        );
        let key = setup::setup_key("primary", "antigravity");
        let (secret_masked, plain_masked, reveal) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let session = panel.setup_sessions.get(&key).expect("setup session");
            let secret = session
                .credentials
                .iter()
                .find(|(name, _)| name == "apiKey")
                .map(|(_, input)| input.read(cx).context_menu_capabilities().is_masked())
                .expect("secret input");
            let plain = session
                .credentials
                .iter()
                .find(|(name, _)| name == "project")
                .map(|(_, input)| input.read(cx).context_menu_capabilities().is_masked())
                .expect("plain input");
            (secret, plain, session.reveal_email)
        });
        assert!(secret_masked);
        assert!(!plain_masked);
        assert!(!reveal);
        let masked_email = crate::settings_source_control::redacted("user@example.com");
        assert_ne!(masked_email, "user@example.com");
        assert_eq!(masked_email.len(), "user@example.com".len());
        assert!(masked_email.contains('@'));
        assert!(masked_email.contains('.'));

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let session = panel.setup_sessions.get(&key).unwrap();
                for (name, input) in &session.credentials {
                    let value = if name == "apiKey" {
                        "secret-key"
                    } else {
                        "proj"
                    };
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                }
            });
        });
        click(cx, "provider-auth-credentials-submit-antigravity");
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderAuthRespond);
        assert_eq!(
            payload["response"],
            json!({"type": "credentials", "values": {"apiKey": "secret-key", "project": "proj"}})
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(auth_state("idle", Value::Null)), cx);
            });
        });
        draw(cx);
        click(cx, "provider-auth-start-antigravity");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderAuthStart);
        assert_eq!(payload["methodId"], json!("vertex"));
    }

    #[gpui::test]
    fn setup_auth_terminal_callback_cancel_and_sign_out(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open_with_overlay(cx, scope(grants));
        let mut runtime = antigravity();
        runtime["installed"] = json!(true);
        runtime["auth"] = json!({"status": "unauthenticated"});
        seed(
            &panel,
            cx,
            json!([runtime]),
            json!({"providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}}}),
            None,
        );
        draw(cx);
        let (auth_token, _, _) = expect_call(&calls);
        assert_eq!(expect_call(&calls).1, Call::ProviderInstallSubscribe);
        let key = setup::setup_key("primary", "antigravity");
        let send_auth = |cx: &mut VisualTestContext, state: Value| {
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.on_call(auth_token, CallEvent::Progress(state), cx);
                });
            });
        };
        send_auth(
            cx,
            auth_state(
                "waiting",
                json!({"type": "terminal", "id": "term-1", "output": "Continue? "}),
            ),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("provider-auth-terminal-send-antigravity")
                .is_some()
        );
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let input = panel
                    .setup_sessions
                    .get(&key)
                    .unwrap()
                    .terminal
                    .clone()
                    .unwrap();
                input.update(cx, |input, cx| input.set_value("y", window, cx));
            });
        });
        click(cx, "provider-auth-terminal-send-antigravity");
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderAuthRespond);
        assert_eq!(
            payload["response"],
            json!({"type": "terminal", "data": "y", "binary": false})
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(auth_state("waiting", Value::Null)),
                    cx,
                );
            });
        });

        send_auth(
            cx,
            auth_state(
                "waiting",
                json!({
                    "type": "browser",
                    "id": "browser-1",
                    "url": "https://example.com/auth",
                    "requiresConsent": false,
                    "acceptsCallback": true
                }),
            ),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("provider-auth-callback-antigravity")
                .is_some()
        );
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let input = panel
                    .setup_sessions
                    .get(&key)
                    .unwrap()
                    .callback
                    .clone()
                    .unwrap();
                input.update(cx, |input, cx| {
                    input.set_value("http://localhost/callback?code=secret", window, cx)
                });
            });
        });
        click(cx, "provider-auth-callback-antigravity");
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderAuthComplete);
        assert_eq!(
            payload["callbackUrl"],
            json!("http://localhost/callback?code=secret")
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(auth_state("waiting", Value::Null)),
                    cx,
                );
            });
        });

        send_auth(
            cx,
            auth_state(
                "waiting",
                json!({
                    "type": "browser",
                    "id": "browser-2",
                    "url": "https://example.com/auth",
                    "requiresConsent": false
                }),
            ),
        );
        draw(cx);
        click(cx, "provider-auth-cancel-antigravity");
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderAuthCancel);
        assert_eq!(
            payload,
            json!({"instanceId": "antigravity", "flowId": "flow-1"})
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(auth_state("waiting", Value::Null)),
                    cx,
                );
            });
        });

        let mut signed_in = antigravity();
        signed_in["installed"] = json!(true);
        signed_in["auth"] = json!({"status": "authenticated", "email": "user@example.com"});
        seed(
            &panel,
            cx,
            json!([signed_in]),
            json!({"providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}}}),
            None,
        );
        send_auth(cx, auth_state("succeeded", Value::Null));
        draw(cx);
        click(cx, "provider-auth-signout-antigravity");
        click(cx, "provider-auth-logout-confirm");
        let mut saw_logout = false;
        while let Ok(Action::Call { call, payload, .. }) = calls.try_recv() {
            if call == Call::ProviderAuthLogout {
                assert_eq!(payload, json!({"instanceId": "antigravity"}));
                saw_logout = true;
            }
        }
        assert!(saw_logout);
    }

    #[gpui::test]
    fn managed_codex_reads_executable_path_from_install_state(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open(cx, scope(grants));
        let mut codex = provider("codex", "codex", "Codex", Value::Null);
        codex["setup"] = json!({"canAuthenticate": true, "canInstall": true});
        codex["runtimePaths"] = json!({"homePath": "/managed/home", "shadowHomePath": null});
        seed(
            &panel,
            cx,
            json!([codex]),
            json!({"providerInstances": {"codex": {
                "driver": "codex",
                "enabled": true,
                "config": {"setupMode": "managed"}
            }}}),
            None,
        );
        draw(cx);
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderInstallSubscribe);
        assert_eq!(payload, json!({"instanceId": "codex"}));
        let (_, auth_call, auth_payload) = expect_call(&calls);
        assert_eq!(auth_call, Call::ProviderAuthSubscribe);
        assert_eq!(auth_payload, json!({"instanceId": "codex"}));
        assert!(cx.debug_bounds("provider-codex-binary-path").is_some());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Progress(json!({
                        "driver": "codex",
                        "operationId": null,
                        "phase": "succeeded",
                        "downloadedBytes": 0,
                        "totalBytes": null,
                        "version": "1.0.0",
                        "installedVersion": "1.0.0",
                        "executablePath": "/managed/codex",
                        "source": "managed",
                        "canRemove": false,
                        "message": null
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        let key = setup::setup_key("primary", "codex");
        let executable = cx.update(|_, cx| {
            panel
                .read(cx)
                .setup_sessions
                .get(&key)
                .and_then(|session| session.install.as_ref())
                .and_then(|install| install.executable_path.clone())
        });
        assert_eq!(executable.as_deref(), Some("/managed/codex"));
    }

    #[gpui::test]
    fn linked_setup_uses_scoped_transport_and_drops_stale_replies(cx: &mut gpui::TestAppContext) {
        let linked = "linked-setup";
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope_data(vec![
                environment("primary", grants.clone()),
                environment(linked, grants),
            ]),
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        select_environment(&panel, cx, linked);
        let Ok(Action::Call { token, call, .. }) = linked_calls.try_recv() else {
            panic!("linked config read");
        };
        assert_eq!(call, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({
                        "providers": [antigravity()],
                        "settings": {"providerInstances": {
                            "antigravity": {"driver": "antigravity", "enabled": true}
                        }},
                        "managedPolicy": null
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(expect_call(&linked_calls).1, Call::ProviderAuthSubscribe);
        let (install_token, install_call, _) = expect_call(&linked_calls);
        assert_eq!(install_call, Call::ProviderInstallSubscribe);
        assert!(primary_calls.try_recv().is_err());
        let key = setup::setup_key(linked, "antigravity");
        let auth_token = cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.setup_sessions.get(&key).unwrap().auth_stream.unwrap()
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    auth_token,
                    CallEvent::Progress(auth_state(
                        "waiting",
                        json!({
                            "type": "browser",
                            "id": "browser-1",
                            "url": "https://example.com/auth",
                            "requiresConsent": true
                        }),
                    )),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "provider-auth-open-antigravity");
        let (token, call, payload) = expect_call(&linked_calls);
        assert_eq!(call, Call::ProviderAuthRespond);
        assert_eq!(
            payload["response"],
            json!({"type": "browser", "action": "accept"})
        );
        assert!(cx.platform().opened_url().is_none());
        select_environment(&panel, cx, "primary");
        assert_eq!(
            linked_calls.try_recv().unwrap(),
            Action::EndCall { token: auth_token }
        );
        assert_eq!(
            linked_calls.try_recv().unwrap(),
            Action::EndCall {
                token: install_token
            }
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(auth_state("succeeded", Value::Null)),
                    cx,
                );
            });
        });
        assert!(
            cx.platform().opened_url().is_none(),
            "stale consent never opens a browser"
        );
        assert!(cx.update(|_, cx| panel.read(cx).setup_sessions.is_empty()));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn setup_busy_ignores_duplicate_commands(cx: &mut gpui::TestAppContext) {
        let grants = permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = open(cx, scope(grants));
        let mut runtime = antigravity();
        runtime["installed"] = json!(false);
        seed(
            &panel,
            cx,
            json!([runtime]),
            json!({"providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}}}),
            None,
        );
        draw(cx);
        assert_eq!(expect_call(&calls).1, Call::ProviderAuthSubscribe);
        assert_eq!(expect_call(&calls).1, Call::ProviderInstallSubscribe);
        click(cx, "provider-install-start-antigravity");
        let (_, call, _) = expect_call(&calls);
        assert_eq!(call, Call::ProviderInstallStart);
        click(cx, "provider-install-start-antigravity");
        assert!(calls.try_recv().is_err(), "busy blocks a second install");
    }
    #[gpui::test]
    fn setup_actions_follow_permissions_and_managed_driver_policy(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(permissions(&[ScopeRequirement::OrchestrationRead])),
        );
        let mut runtime = antigravity();
        runtime["installed"] = json!(false);
        seed(
            &panel,
            cx,
            json!([runtime.clone()]),
            json!({"providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}}}),
            None,
        );
        draw(cx);
        assert!(
            calls.try_recv().is_err(),
            "read-only scope does not subscribe"
        );
        assert!(cx.debug_bounds("provider-setup-unavailable").is_some());
        assert!(
            cx.debug_bounds("provider-install-start-antigravity")
                .is_none()
        );

        let (panel, calls, ref mut cx) = open(
            cx,
            scope(permissions(&[
                ScopeRequirement::OrchestrationRead,
                ScopeRequirement::ProvidersManage,
                ScopeRequirement::SettingsWrite,
            ])),
        );
        seed(
            &panel,
            cx,
            json!([runtime]),
            json!({"providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}}}),
            Some(json!({
                "organization": "Example",
                "limits": {"providers": {"allowedDrivers": ["codex"]}}
            })),
        );
        draw(cx);
        assert_eq!(expect_call(&calls).1, Call::ProviderAuthSubscribe);
        assert_eq!(expect_call(&calls).1, Call::ProviderInstallSubscribe);
        assert!(
            cx.debug_bounds("provider-install-start-antigravity")
                .is_some()
        );
        click(cx, "provider-install-start-antigravity");
        assert!(
            calls.try_recv().is_err(),
            "managed driver policy blocks the install"
        );
    }

    #[gpui::test]
    fn project_overrides_write_the_scoped_project_and_reset_to_device(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = ScopeData {
            ready: true,
            environments: vec![environment(
                "primary",
                permissions(&[
                    ScopeRequirement::ProvidersManage,
                    ScopeRequirement::SettingsWrite,
                ]),
            )],
            projects: vec![crate::settings_labs::Project {
                key: "app".to_owned(),
                name: "App".to_owned(),
                root: "/work/project-1".to_owned(),
                icon: crate::projects::ProjectIcon::for_title("app"),
                archived: false,
                environments: vec!["primary".to_owned()],
            }],
        };
        let (panel, calls, ref mut cx) = open(cx, data);
        seed(
            &panel,
            cx,
            json!([provider("codex", "codex", "Codex", Value::Null)]),
            json!({"providerInstances": {"codex": {"driver": "codex", "enabled": true}}}),
            None,
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.project_provider_overrides = true;
                panel.set_projects(
                    HashMap::from([(
                        "primary".to_owned(),
                        vec![project_entry("app", "project-1")],
                    )]),
                    cx,
                );
                panel.scope.update(cx, |scope, cx| {
                    scope.set_scope(
                        crate::settings_labs::ScopeSearch {
                            project: Some("app".to_owned()),
                            machine: None,
                        },
                        cx,
                    );
                });
                panel.scope_changed(cx);
                panel.set_project_override("primary", "codex", Some(false), cx);
            });
        });
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["projectSettingsOverrides"]["project-1"]["providerInstances"]["codex"]
                ["enabled"],
            false
        );
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).settings.clone())["projectSettingsOverrides"]["project-1"]
                ["providerInstances"]["codex"]["enabled"],
            false
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_project_override("primary", "codex", None, cx);
            });
        });
        let (_, _, payload) = expect_call(&calls);
        assert_eq!(
            payload["patch"]["projectSettingsOverrides"]["project-1"],
            Value::Null
        );
    }

    #[gpui::test]
    fn acp_sessions_use_the_selected_project_and_protect_imported_sessions(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = open_with_overlay(
            cx,
            scope(permissions(&[
                ScopeRequirement::OrchestrationRead,
                ScopeRequirement::OrchestrationOperate,
                ScopeRequirement::ProvidersManage,
            ])),
        );
        seed(&panel, cx, json!([acp_provider()]), acp_settings(), None);
        acp_projects(&panel, cx);
        draw(cx);
        assert!(cx.debug_bounds("acp-session-list").is_some());

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.list_sessions_for_test(cx)));
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ListAcpSessions);
        assert_eq!(payload["projectId"], "project-1");
        assert!(payload.get("cursor").is_none());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({
                        "sessions": [
                            {
                                "sessionId": "native-1",
                                "cwd": "/work/project-1",
                                "additionalDirectories": [],
                                "title": "Native one",
                                "updatedAt": null,
                                "importedThreadId": null
                            }
                        ],
                        "nextCursor": "page-2",
                        "canLoad": true,
                        "canResume": true,
                        "canDelete": true
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("acp-import-native-1").is_some());
        assert!(cx.debug_bounds("acp-session-more").is_some());

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.load_more_sessions_for_test(cx)));
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ListAcpSessions);
        assert_eq!(payload["cursor"], "page-2");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({
                        "sessions": [{
                            "sessionId": "native-2",
                            "cwd": "/work/project-1",
                            "additionalDirectories": [],
                            "title": "Native two",
                            "updatedAt": null,
                            "importedThreadId": null
                        }],
                        "nextCursor": null,
                        "canLoad": true,
                        "canResume": true,
                        "canDelete": true
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("acp-import-native-2").is_some());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.import_session_for_test("native-1", cx)
            })
        });
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ImportAcpSession);
        assert_eq!(payload["projectId"], "project-1");
        assert_eq!(payload["sessionId"], "native-1");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"threadId": "thread-1", "imported": true})),
                    cx,
                );
            });
        });
        draw(cx);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.delete_session_for_test("native-1", cx)
            })
        });
        assert!(calls.try_recv().is_err());
        assert!(!cx.update(|_, cx| panel.read(cx).confirm.is_some()));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.delete_session_for_test("native-2", cx)
            })
        });
        assert!(cx.update(|_, cx| panel.read(cx).confirm.is_some()));
        let (token, call, payload) = cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.delete_session_confirmed("primary", "acp", "project-1", "native-2", cx);
            });
            expect_call(&calls)
        });
        assert_eq!(call, Call::DeleteAcpSession);
        assert_eq!(payload["sessionId"], "native-2");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({"deleted": true})), cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("acp-delete-native-2").is_none());
        assert!(cx.debug_bounds("acp-logout").is_some());

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.logout_for_test(cx)));
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::LogoutAcpRegistry);
        assert_eq!(payload["instanceId"], "acp");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({"loggedOut": true})), cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("acp-import-native-1").is_none());
    }

    #[gpui::test]
    fn acp_provider_headers_are_write_only_and_can_be_disabled(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(permissions(&[
                ScopeRequirement::OrchestrationRead,
                ScopeRequirement::ProvidersManage,
            ])),
        );
        seed(&panel, cx, json!([acp_provider()]), acp_settings(), None);
        acp_projects(&panel, cx);
        draw(cx);
        assert!(cx.debug_bounds("acp-provider-list").is_some());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.list_providers_for_test(cx)));
        let (token, call, _) = expect_call(&calls);
        assert_eq!(call, Call::ListAcpProviders);
        let providers = json!({
            "providers": [{
                "providerId": "anthropic",
                "supported": ["anthropic", "openai"],
                "required": false,
                "current": {"apiType": "openai", "baseUrl": "https://api.example.com"}
            }]
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(providers), cx)
            });
        });
        draw(cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.sessions.set_provider_inputs_for_test(
                    "anthropic",
                    "https://router.example.com",
                    r#"{"Authorization":"Bearer test-secret"}"#,
                    window,
                    cx,
                );
            });
        });
        assert!(cx.debug_bounds("acp-provider-save-anthropic").is_some());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.save_provider_for_test("anthropic", cx)
            })
        });
        let (token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::SetAcpProvider);
        assert_eq!(payload["providerId"], "anthropic");
        assert_eq!(payload["apiType"], "openai");
        assert_eq!(payload["baseUrl"], "https://router.example.com");
        assert_eq!(payload["headers"]["Authorization"], "Bearer test-secret");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({"configured": true})), cx);
            });
        });
        let (token, call, _) = expect_call(&calls);
        assert_eq!(call, Call::ListAcpProviders);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"providers": [{
                        "providerId": "anthropic",
                        "supported": ["anthropic", "openai"],
                        "required": false,
                        "current": {"apiType": "openai", "baseUrl": "https://router.example.com"}
                    }]})),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .sessions
                .provider_header_value_for_test("anthropic", cx)),
            ""
        );

        assert!(cx.debug_bounds("acp-provider-disable-anthropic").is_some());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.disable_provider_for_test("anthropic", cx)
            })
        });
        assert!(cx.update(|_, cx| panel.read(cx).confirm.is_some()));
        let (_, call, payload) = cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.disable_provider_confirmed("primary", "acp", "project-1", "anthropic", cx);
            });
            expect_call(&calls)
        });
        assert_eq!(call, Call::DisableAcpProvider);
        assert_eq!(payload["providerId"], "anthropic");
    }
}
