//! The Providers tab's instance list and scoped editor for setup, runtime, and model settings.

use super::components::{card, flat_group, row, section, section_with_action, switch};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{
    Variant, button, dialog_of, field, icon_button, labeled, note, problem,
};
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::scope_pickers::ScopeBar;
use super::secret_field::{Check, SecretEvent, SecretField, sm_field};
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::permissions::ScopeRequirement;
use crate::providers::{Advisory, InstanceRow, ManagedInstanceLocks, ManagedPolicy};
use crate::secret_source::SecretSource;
use crate::settings_labs::{Scope, resolve};
use crate::settings_providers::{self as model, Content, Variable};
use crate::settings_secrets::Config;
use crate::status::CallEvent;
use gpui::{Anchor, ClipboardItem, Subscription};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::popover::Popover;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

mod extras;
mod models;

const LIST_WIDTH: f32 = 272.;
const SPLIT_WIDTH: f32 = 768.;
const DIALOG_WIDTH: f32 = 512.;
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

/// A driver's dedicated Setup environment field, kept out of the generic Variables list.
struct SetupField {
    spec: model::EnvironmentField,
    field: Entity<SecretField>,
    _subscription: Subscription,
}

/// The Add provider dialog's state; the label and ID are inputs on the panel.
struct AddDialog {
    driver: &'static str,
    id_edited: bool,
    submitted: bool,
    busy: bool,
    error: Option<String>,
}

/// A removal or reset the confirmation asks about.
struct Confirm {
    id: String,
    reset: bool,
}

/// What the scope bar says about the environment the tab manages.
struct Ctx {
    connected: bool,
    editable: bool,
    settings_editable: bool,
    in_project: bool,
    catalog_available: bool,
    label: String,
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
    /// The newest server snapshot, applied once the in-flight writes settle.
    deferred: Option<(Config, Vec<InstanceRow>, Vec<SecretSource>)>,
    selected: Option<String>,
    /// Settings writes in flight, with the settings to fall back to.
    pending: HashMap<u64, Value>,
    /// Secret checks in flight, with the row that asked.
    checks: HashMap<u64, u64>,
    next_token: u64,
    next_row: u64,
    rows: Vec<Row>,
    rows_for: Option<String>,
    /// The variables last stored; an echo of them leaves the rows alone.
    last: Vec<Variable>,
    reseed: bool,
    display_name: Entity<InputState>,
    dialog: Option<AddDialog>,
    confirm: Option<Confirm>,
    add_label: Entity<InputState>,
    add_id: Entity<InputState>,
    /// The create call in flight, with the instance it adds.
    creating: Option<(u64, String)>,
    /// The Runtime inputs of the selected instance, by field key.
    runtime: Vec<(&'static str, Entity<InputState>)>,
    /// `SettingsSecretValue` Runtime inputs, by field key.
    runtime_secrets: Vec<(&'static str, Entity<SecretField>)>,
    runtime_rejected: Option<&'static str>,
    runtime_menu: Option<&'static str>,
    /// Dedicated environment fields of the selected instance.
    setup_fields: Vec<SetupField>,
    /// Checks for runtime and setup secret references.
    config_checks: HashMap<u64, (&'static str, bool)>,
    managed_policy: Option<ManagedPolicy>,
    extras: extras::Extras,
    models: models::Models,
    _runtime_subscriptions: Vec<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl ProvidersPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let display_name = cx.new(|cx| InputState::new(window, cx).placeholder("Instance label"));
        let add_label = cx.new(|cx| InputState::new(window, cx).placeholder("Provider label"));
        let add_id = cx.new(|cx| InputState::new(window, cx).placeholder("Instance ID"));
        let extras = extras::Extras::new(window, cx);
        let models = models::Models::new(window, cx);
        let subscriptions = vec![
            cx.observe(&scope, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &add_label,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.label_changed(window, cx),
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &add_id,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.id_changed(cx),
                    InputEvent::PressEnter { .. } => this.submit(cx),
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
        Self {
            actions,
            scope,
            wide: true,
            split: true,
            refreshing: None,
            settings: Value::Null,
            instances: Vec::new(),
            sources: Vec::new(),
            deferred: None,
            selected: None,
            pending: HashMap::new(),
            checks: HashMap::new(),
            next_token: model::TOKEN_BASE,
            next_row: 0,
            rows: Vec::new(),
            rows_for: None,
            last: Vec::new(),
            reseed: false,
            display_name,
            dialog: None,
            confirm: None,
            add_label,
            add_id,
            creating: None,
            runtime: Vec::new(),
            runtime_secrets: Vec::new(),
            runtime_rejected: None,
            runtime_menu: None,
            setup_fields: Vec::new(),
            config_checks: HashMap::new(),
            managed_policy: None,
            extras,
            models,
            _runtime_subscriptions: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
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
        if self.managed_policy != config.managed_policy {
            self.managed_policy = config.managed_policy.clone();
            cx.notify();
        }
        self.deferred = Some((config, instances, sources));
        if self.pending.is_empty() {
            self.apply_deferred(cx);
        }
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
            let previous_instance = self.selected_instance().map(|instance| instance.id.clone());
            self.settings = config.settings;
            self.instances = instances;
            if previous_instance.as_deref()
                != self
                    .selected_instance()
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
        self.dialog = None;
        self.confirm = None;
        self.selected = None;
        self.creating = None;
        self.reseed = true;
        self.extras_reload(cx);
        self.models.reset();
        cx.notify();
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
        let selected = match &resolved {
            Scope::Environment(id) => data.environments.iter().find(|e| &e.id == id),
            _ => None,
        };
        let catalog_available = match &resolved {
            Scope::All => true,
            Scope::Environment(id) => id == "primary",
            Scope::Project(ids) => ids.iter().any(|id| id == "primary"),
            Scope::Unavailable(_) => false,
        };
        let environment = selected.or_else(|| data.environments.iter().find(|e| e.id == "primary"));
        let grants = |scope| {
            catalog_available
                && environment.is_some_and(|e| e.connected && e.permission.grants(scope))
        };
        Ctx {
            connected: environment.is_some_and(|e| e.connected),
            editable: grants(ScopeRequirement::ProvidersManage),
            settings_editable: grants(ScopeRequirement::SettingsWrite),
            in_project: matches!(resolved, Scope::Project(_)),
            catalog_available,
            label: environment.map(|e| e.label.clone()).unwrap_or_default(),
        }
    }

    fn selected_instance(&self) -> Option<&InstanceRow> {
        self.selected
            .as_ref()
            .and_then(|id| self.instances.iter().find(|row| &row.id == id))
            .or_else(|| self.instances.first())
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

    /// Stores `instance`, showing it at once.
    fn write(&mut self, instance_id: &str, instance: Value, cx: &mut Context<Self>) -> Option<u64> {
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
        match self.send(
            Call::UpdateSettings,
            model::upsert_payload(instance_id, &instance),
        ) {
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
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if self.refreshing == Some(token) {
            self.refreshing = None;
            cx.notify();
            return;
        }
        if self.extras_call(token, &event, cx) {
            return;
        }
        self.models.on_call(token, &event);
        if let Some(row) = self.checks.remove(&token) {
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
            if let Some(row) = self.rows.iter().find(|r| r.id == row) {
                row.field.update(cx, |field, cx| field.set_check(state, cx));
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
                _ => {
                    self.dialog = None;
                    self.selected = Some(id);
                }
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
        let Some(instance) = self.selected_instance().cloned() else {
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

    fn set_usage_access(&mut self, allowed: bool, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance().cloned() else {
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
        let Some(instance) = self.selected_instance().cloned() else {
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
        let payload = crate::secret_source::check_payload(provider, reference);
        match self.send(Call::CheckSecretSource, payload) {
            Some(token) => {
                self.checks.insert(token, row);
            }
            None => {
                if let Some(row) = self.rows.iter().find(|r| r.id == row) {
                    row.field.update(cx, |field, cx| {
                        field.set_check(Check::Failed("Could not reach the server.".to_owned()), cx)
                    });
                }
            }
        }
    }

    /// Loads the selected instance's variables when it changed, or the stored ones differ from
    /// what this panel last stored.
    fn ensure_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance().cloned() else {
            self.rows.clear();
            self.rows_for = None;
            self.setup_fields.clear();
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
        let Some(instance) = self.selected_instance().cloned() else {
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
        let Some(instance) = self.selected_instance().cloned() else {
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
        let Some(instance) = self.selected_instance().cloned() else {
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
        let Some(instance) = self.selected_instance().cloned() else {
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
        let Some(instance) = self.selected_instance().cloned() else {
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
        let payload = crate::secret_source::check_payload(provider, reference);
        match self.send(Call::CheckSecretSource, payload) {
            Some(token) => {
                self.config_checks.insert(token, (key, runtime));
            }
            None => {
                let state = Check::Failed("Could not reach the server.".to_owned());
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

    fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(driver) = model::DRIVERS
            .iter()
            .copied()
            .find(|driver| self.driver_allowed(driver))
        else {
            return;
        };
        self.dialog = Some(AddDialog {
            driver,
            id_edited: false,
            submitted: false,
            busy: false,
            error: None,
        });
        self.pick_driver(driver, window, cx);
    }

    fn pick_driver(&mut self, driver: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.driver_allowed(driver) {
            return;
        }
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.driver = driver;
        dialog.id_edited = false;
        dialog.error = None;
        let label = crate::providers::driver_label(driver);
        self.add_label
            .update(cx, |state, cx| state.set_value(label, window, cx));
        self.sync_id(window, cx);
        cx.notify();
    }

    fn derived_id(&self, cx: &App) -> Option<String> {
        let driver = self.dialog.as_ref()?.driver;
        let label = self.add_label.read(cx).value().to_string();
        Some(model::derive_instance_id(
            driver,
            &crate::providers::driver_label(driver),
            &label,
            &model::existing_ids(&self.settings),
        ))
    }

    fn sync_id(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.derived_id(cx) {
            self.add_id
                .update(cx, |state, cx| state.set_value(id, window, cx));
        }
    }

    fn label_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.as_ref().is_some_and(|dialog| !dialog.id_edited) {
            self.sync_id(window, cx);
        }
        cx.notify();
    }

    fn id_changed(&mut self, cx: &mut Context<Self>) {
        let typed = self.add_id.read(cx).value().to_string();
        let derived = self.derived_id(cx);
        if let Some(dialog) = &mut self.dialog
            && derived.as_deref() != Some(typed.as_str())
        {
            dialog.id_edited = true;
        }
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let scope = self.ctx(cx);
        if !scope.editable
            || scope.in_project
            || self
                .dialog
                .as_ref()
                .is_some_and(|dialog| !self.driver_allowed(dialog.driver))
        {
            return;
        }
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        if dialog.busy {
            return;
        }
        dialog.submitted = true;
        let driver = dialog.driver;
        let id = self.add_id.read(cx).value().trim().to_owned();
        if model::validate_instance_id(&id, &model::existing_ids(&self.settings)).is_some() {
            cx.notify();
            return;
        }
        let label = self.add_label.read(cx).value().to_string();
        let payload = model::create_payload(&id, driver, &label);
        let sent = self.send(Call::UpdateSettings, payload);
        if let Some(dialog) = &mut self.dialog {
            match sent {
                Some(token) => {
                    dialog.busy = true;
                    dialog.error = None;
                    self.creating = Some((token, id));
                }
                None => dialog.error = Some("Could not reach the server.".to_owned()),
            }
        }
        cx.notify();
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
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        let changed = self
            .selected_instance()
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
                "broken" => return Some("Incompatible".to_owned()),
                "unsupported" => return Some("Unsupported".to_owned()),
                "graceful" => return Some("Limited support".to_owned()),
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
        let enabled = instance.enabled;
        let can_enable = self.can_enable(instance);
        let toggle = {
            let (view, id) = (view.clone(), id.clone());
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let id = id.clone();
                view.update(cx, |this, cx| this.set_enabled(&id, !enabled, cx))
            })
        };
        let switch_enabled = editable && can_enable;
        let control = div()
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
            ));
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
            .child(control)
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
        let select = row
            .field
            .read(cx)
            .has_source()
            .then(|| row.field.update(cx, |field, cx| field.select(cx)));
        let value = row
            .field
            .update(cx, |field, cx| field.value_element(lock, window, cx));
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
            .selected_instance()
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
            .child("Add variable")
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
                                    .child("Variables"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .line_height(px(16.))
                                    .text_color(theme.muted_foreground)
                                    .child(
                                        "API keys, base URLs, and other per-instance CLI settings.",
                                    ),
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

    fn editor(
        &mut self,
        instance: &InstanceRow,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wide = self.wide;
        let theme = Tokens::of(cx);
        let display = div().w(px(224.)).child(sm_field(
            &self.display_name,
            false,
            false,
            !editable,
            window,
            cx,
        ));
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
                "Status",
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
                    "Restart required",
                    restart,
                    None,
                    div().into_any_element(),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        if let Some(reason) = self.enable_lock(instance) {
            identity.push(
                row(
                    "Enablement",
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
                    .child("Copy update command")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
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
                "Display name",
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
                    "Usage access",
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
                            reset: default_slot,
                        });
                        cx.notify();
                    })
                })
                .into_any_element()
        });
        let setup = self.setup_section(instance, editable, locks.as_ref(), window, cx);
        let runtime = self.runtime_section(instance, editable, locks.as_ref(), window, cx);
        let models = self.models_section(instance, editable, window, cx);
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
            .child(section("Environment", environment))
            .child(section("Models", models))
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

    fn setup_section(
        &mut self,
        instance: &InstanceRow,
        editable: bool,
        locks: Option<&ManagedInstanceLocks>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.setup_fields.is_empty() {
            return None;
        }
        let stored = self.base_of(instance);
        let rows: Vec<AnyElement> = self
            .setup_fields
            .iter()
            .map(|setup| {
                let locked = locks.and_then(|locks| {
                    (locks.whole_environment || locks.environment_names.contains(setup.spec.name))
                        .then(|| locks.reason.clone())
                });
                let disabled = !editable || locked.is_some();
                let configured = crate::secret_source::is_set(&model::environment_field_saved(
                    &stored,
                    setup.spec.name,
                ));
                let clear = (configured && !disabled).then(|| {
                    let view = cx.entity();
                    let name = setup.spec.name;
                    icon_button(
                        SharedString::from(format!("provider-env-clear-{name}")),
                        Variant::GhostDestructive,
                        true,
                        cx,
                    )
                    .size(px(20.))
                    .tooltip(tooltip(format!("Clear {}", setup.spec.label)))
                    .child(Icon::new(Icons::X).size(px(12.)))
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.clear_setup_field(name, window, cx))
                    })
                    .into_any_element()
                });
                let control = setup.field.update(cx, |field, cx| {
                    field.set_disabled(disabled, cx);
                    field.value_element(clear, window, cx)
                });
                let mut description = v_flex().gap_1().child(setup.spec.description);
                if let Some(reason) = locked {
                    description = description.child(
                        div()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(reason),
                    );
                }
                row(
                    setup.spec.label,
                    description,
                    None,
                    h_flex()
                        .w(px(288.))
                        .justify_end()
                        .child(control)
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element()
            })
            .collect();
        Some(section("Setup", flat_group(rows, cx)).into_any_element())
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
            let driver_row = row("Driver", detail, None, div().into_any_element(), wide, cx);
            return Some(
                section(
                    "Runtime",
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
            let paths = instance.runtime_paths.clone().unwrap_or_default();
            let shadow = paths.shadow_home_path.clone();
            fields.push(
                row(
                    "Binary path",
                    "Selected by T3 Code.",
                    None,
                    self.read_only_value("", "Not installed", cx),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
            fields.push(
                row(
                    "CODEX_HOME path",
                    "Shared Codex config, sessions, and state.",
                    None,
                    self.read_only_value(&paths.home_path, "Unavailable", cx),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
            fields.push(
                row(
                    "Shadow home path",
                    shadow.as_ref().map_or(
                        "This instance uses the shared Codex home directly.",
                        |_| "Account-specific home sharing the Codex state above.",
                    ),
                    None,
                    self.read_only_value(
                        shadow.as_deref().unwrap_or(""),
                        if shadow.is_some() { "" } else { "Not used" },
                        cx,
                    ),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
            return Some(section("Runtime", flat_group(fields, cx)).into_any_element());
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
                        .child("Enter a valid value. It was not saved."),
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
        Some(section("Runtime", flat_group(fields, cx)).into_any_element())
    }

    fn runtime_field_visible(&self, instance: &InstanceRow, spec: &model::RuntimeField) -> bool {
        if instance.driver == "acpRegistry" && spec.key != "source" && spec.key != "commandPath" {
            let stored = self.base_of(instance);
            let local = model::runtime_fields(&instance.driver)
                .iter()
                .find(|candidate| candidate.key == "source")
                .is_some_and(|source| model::runtime_select_value(&stored, source) == "local");
            if local {
                return false;
            }
        }
        let Some((controller, values)) = spec.visible_when else {
            return true;
        };
        let stored = self.base_of(instance);
        let configured = if spec.secret {
            crate::secret_source::is_set(&model::runtime_secret_saved(&stored, spec.key))
        } else {
            !model::runtime_value(&stored, spec.key).is_empty()
        };
        if configured {
            return true;
        }
        let Some(controller) = model::runtime_fields(&instance.driver)
            .iter()
            .find(|candidate| candidate.key == controller)
        else {
            return true;
        };
        let current = model::runtime_select_value(&stored, controller);
        values.contains(&current.as_str())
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
        let Some(instance) = self.selected_instance().cloned() else {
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
    fn dialog_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let Some(dialog) = &self.dialog else {
            return div().into_any_element();
        };
        let (driver, busy, submitted, error) = (
            dialog.driver,
            dialog.busy,
            dialog.submitted,
            dialog.error.clone(),
        );
        let existing = model::existing_ids(&self.settings);
        let typed = self.add_id.read(cx).value().to_string();
        let id_error = model::validate_instance_id(&typed, &existing).filter(|_| submitted);
        let chips = model::DRIVERS.iter().map(|choice| {
            let chosen = *choice == driver;
            let view = view.clone();
            let choice = *choice;
            let allowed = self.driver_allowed(choice);
            button(
                SharedString::from(format!("provider-driver-{choice}")),
                if chosen {
                    Variant::Primary
                } else {
                    Variant::Outline
                },
                !busy && allowed,
                cx,
            )
            .child(crate::providers::driver_label(choice))
            .when(!allowed, |button| button.opacity(0.48))
            .on_click(move |_, window, cx| {
                view.update(cx, |this, cx| this.pick_driver(choice, window, cx))
            })
        });
        let body = vec![
            labeled("Provider", h_flex().flex_wrap().gap_2().children(chips)).into_any_element(),
            labeled(
                "Label",
                v_flex()
                    .gap(px(6.))
                    .child(field(&self.add_label, busy, window, cx))
                    .child(note("Shown in the provider list.", cx)),
            )
            .into_any_element(),
            labeled(
                "Instance ID",
                v_flex()
                    .gap(px(6.))
                    .child(field(&self.add_id, busy, window, cx))
                    .children(id_error.map(|message| problem(message, cx)))
                    .child(note(
                        "Letters, digits, '-' and '_'. It cannot change later.",
                        cx,
                    )),
            )
            .into_any_element(),
        ]
        .into_iter()
        .chain(error.map(|message| problem(message, cx).into_any_element()))
        .collect();
        let (cancel, create, dismiss) = (view.clone(), view.clone(), view.clone());
        let footer = vec![
            button("provider-add-cancel", Variant::Outline, !busy, cx)
                .child("Cancel")
                .on_click(move |_, _, cx| {
                    cancel.update(cx, |this, cx| {
                        this.dialog = None;
                        cx.notify();
                    })
                })
                .into_any_element(),
            button("provider-add-confirm", Variant::Primary, !busy, cx)
                .child(if busy { "Adding..." } else { "Add instance" })
                .on_click(move |_, _, cx| create.update(cx, |this, cx| this.submit(cx)))
                .into_any_element(),
        ];
        let _ = theme;
        dialog_of(
            "provider-add",
            DIALOG_WIDTH,
            "Add provider",
            "Add another instance of a provider, for example a second account.",
            body,
            footer,
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    if this.creating.is_none() {
                        this.dialog = None;
                        cx.notify();
                    }
                })
            },
            cx,
        )
    }

    fn confirm_view(
        &self,
        view: &Entity<Self>,
        confirm: &Confirm,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let name = self
            .instances
            .iter()
            .find(|instance| instance.id == confirm.id)
            .map_or_else(|| confirm.id.clone(), |i| i.mark.display_name.clone());
        let question = if confirm.reset {
            format!("Reset the {name} provider to its defaults?")
        } else {
            format!("Remove the {name} provider instance?")
        };
        let id = confirm.id.clone();
        let (go, dismiss) = (view.clone(), view.clone());
        confirm_dialog(
            ConfirmSpec::from_message(
                "provider-remove",
                &format!(
                    "{question}\nIts saved settings, including any custom binary path, will be removed."
                ),
            )
            .destructive(),
            move |_, cx| {
                let id = id.clone();
                go.update(cx, |this, cx| this.remove(&id, cx))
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
        if !ctx.editable || ctx.in_project {
            self.dialog = None;
            self.confirm = None;
            return None;
        }
        if let Some(confirm) = self.confirm.take() {
            let element = self.confirm_view(&cx.entity(), &confirm, window, cx);
            self.confirm = Some(confirm);
            return Some(element);
        }
        if self.dialog.is_none() {
            return self.extras_overlay(&ctx.label, window, cx);
        }
        Some(self.dialog_view(window, cx))
    }
}

impl Render for ProvidersPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ctx = self.ctx(cx);
        let note_line = |text: &'static str| div().px_4().child(note(text, cx));
        if !ctx.connected {
            return note_line("Connect an environment to manage its providers.").into_any_element();
        }
        if !ctx.catalog_available {
            return note_line("Provider settings are unavailable for this scope.")
                .into_any_element();
        }
        let editable = ctx.editable && !ctx.in_project;
        let settings_editable = ctx.settings_editable && !ctx.in_project;
        if self.instances.is_empty() {
            let sections = self.sections(editable, settings_editable, window, cx);
            let empty = div().px_4().child(note("No providers configured.", cx));
            return v_flex()
                .gap_8()
                .child(empty)
                .child(sections)
                .into_any_element();
        }
        self.ensure_rows(window, cx);
        let theme = Tokens::of(cx);
        let selected = self.selected_instance().cloned();
        let selected_id = selected.as_ref().map(|instance| instance.id.clone());
        let instances = self.instances.clone();
        let list = v_flex().children(instances.iter().enumerate().map(|(index, instance)| {
            let chosen = selected_id.as_deref() == Some(instance.id.as_str());
            v_flex()
                .when(index > 0, |item| {
                    item.border_t_1().border_color(theme.border.opacity(0.5))
                })
                .child(self.list_row(instance, chosen, editable, window, cx))
        }));
        let editor = selected.map(|instance| self.editor(&instance, editable, window, cx));
        let notice = ctx.in_project.then(|| {
            div().px_4().child(note(
                "Environment-wide setting. Select an environment to change it.",
                cx,
            ))
        });
        let can_add = editable
            && model::DRIVERS
                .iter()
                .any(|driver| self.driver_allowed(driver));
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
                .child("Add provider")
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
            None => div()
                .min_w_0()
                .flex_1()
                .p_6()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No providers configured.")
                .into_any_element(),
        };
        let panes = card(cx)
            .overflow_hidden()
            .when(split, |card| card.flex_row().h(px(height.unwrap_or(512.))))
            .when(!split, |card| card.flex_col())
            .child(list_pane)
            .child(detail);
        let plus = icon_button("provider-add-icon", Variant::GhostMuted, can_add, cx)
            .size(px(24.))
            .tooltip(tooltip("Add provider".to_owned()))
            .child(Icon::new(Icons::Plus).size(px(16.)))
            .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx)));
        let busy = self.refreshing.is_some();
        let checked = self
            .instances
            .iter()
            .filter_map(|instance| instance.checked_at.as_deref())
            .filter_map(crate::usage::parse_timestamp)
            .max();
        let refresh_label = if busy {
            "Refreshing providers".to_owned()
        } else if let Some(checked) = checked {
            format!(
                "Checked {}",
                crate::pull_request::relative_age(checked, crate::auth::now_ms() as i64)
            )
        } else {
            "Refresh providers".to_owned()
        };
        let refresh = button("provider-refresh", Variant::GhostMuted, !busy, cx)
            .h(px(24.))
            .px(px(7.))
            .gap(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .tooltip(tooltip("Refresh provider status".to_owned()))
            .child(Icon::new(Icons::RefreshCw).size(px(14.)))
            .child(refresh_label)
            .on_click(cx.listener(|this, _, _, cx| {
                this.refreshing = this.send(Call::RefreshProviders, json!({}));
                cx.notify();
            }));
        let title = h_flex()
            .items_center()
            .gap_1()
            .child("Providers")
            .children(can_add.then_some(plus));
        let sections = self.sections(editable, settings_editable, window, cx);
        let limited = (ctx.connected && !ctx.in_project && !ctx.editable).then(|| {
            let detail = format!(
                "This session can view {}'s providers but can't change their settings.",
                ctx.label
            );
            section(
                "Providers",
                flat_group(
                    vec![
                        row(
                            "Limited permissions",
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
                    .child(section_with_action(
                        title,
                        Some(refresh.into_any_element()),
                        panes,
                    )),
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
        let (panel, cx) = cx.add_window_view(|window, cx| {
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
                    .selected_instance()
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
}
