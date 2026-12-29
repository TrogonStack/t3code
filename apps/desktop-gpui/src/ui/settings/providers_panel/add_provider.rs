use super::accent::AccentPicker;
use super::components::row;
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::secret_field::{Check, SecretEvent, SecretField, sm_field};
use super::tokens::Tokens;
use super::wizard::{wizard_footer, wizard_header, wizard_popup_with_scroll_body, wizard_steps};
use super::*;
use crate::localization::settings_text as tr;
use crate::providers::Mark;
use crate::settings_providers::{
    ACP_REGISTRY_DRIVER, AuthInteraction, AuthState, FIRST_CLASS_ACP_AGENTS,
};
use gpui::{Anchor, Subscription};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegistryMode {
    Search,
    Manual,
    Local,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AcpAgent {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    pub distribution: String,
    pub integrity: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcpSearchResult {
    #[serde(default)]
    agents: Vec<AcpAgent>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcpPrepareResult {
    agent_id: String,
    version: String,
    distribution: String,
    prepared: bool,
}

#[derive(Default)]
pub(super) struct DraftRuntime {
    pub(super) inputs: Vec<(&'static str, Entity<InputState>)>,
    secrets: Vec<(&'static str, Entity<SecretField>)>,
    subscriptions: Vec<Subscription>,
    rejected: Option<&'static str>,
    menu: Option<&'static str>,
}

struct AuthStage {
    instance_id: String,
    subscription: Option<u64>,
    command: Option<(u64, AuthCommand)>,
    state: Option<AuthState>,
    error: Option<String>,
    selected_method: Option<String>,
    credentials: Vec<(String, Entity<InputState>)>,
    terminal: Option<Entity<InputState>>,
    callback: Option<Entity<InputState>>,
    inputs_for: String,
    subscriptions: Vec<Subscription>,
}

#[derive(Clone)]
enum AuthCommand {
    Start,
    Respond { open_url: Option<String> },
    Complete,
    Cancel,
}

pub(super) struct AddDialog {
    pub(super) driver: &'static str,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
    pub(super) request_auth: bool,
    scope: ScopeKey,
    step: usize,
    id_edited: bool,
    submitted: bool,
    pub(super) accent_picker: Entity<AccentPicker>,
    pub(super) runtime: DraftRuntime,
    accent: String,
    config: Value,
    runtime_dirty: bool,
    pending_identity: Option<(String, String)>,
    show_more: bool,
    registry_mode: RegistryMode,
    registry_query: Entity<InputState>,
    registry_search: Option<u64>,
    registry_loading: bool,
    registry_error: Option<String>,
    registry_agents: Vec<AcpAgent>,
    selected_agent: Option<AcpAgent>,
    prepare: Option<(u64, AcpAgent)>,
    auth: Option<AuthStage>,
    checks: std::collections::HashMap<u64, &'static str>,
    _registry_subscription: Subscription,
}

impl ProvidersPanel {
    pub(super) fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.scope_allows_write("primary", cx) {
            return;
        }
        let Some(scope) = self.current_scope_key(cx) else {
            return;
        };
        if scope.environment != "primary"
            || !scope.connected
            || !scope.permission.grants(ScopeRequirement::ProvidersManage)
            || scope.in_project
        {
            return;
        }
        let regular = model::DRIVERS
            .iter()
            .copied()
            .find(|driver| self.driver_allowed(driver));
        let acp_allowed = self.driver_allowed(ACP_REGISTRY_DRIVER);
        let Some(driver) = regular.or(acp_allowed.then_some(ACP_REGISTRY_DRIVER)) else {
            return;
        };
        let accent_view = cx.entity();
        let accent_picker = cx.new(|cx| {
            AccentPicker::new(
                "provider-add-accent",
                crate::providers::driver_label(driver),
                Rc::new(move |value, _, cx| {
                    accent_view.update(cx, |this, cx| this.add_accent_changed(value, cx));
                }),
                window,
                cx,
            )
        });
        let registry_query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search agents..."));
        let registry_subscription = cx.subscribe_in(
            &registry_query,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.search_registry(cx),
                InputEvent::Change => {
                    if let Some(dialog) = &mut this.dialog {
                        dialog.registry_error = None;
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        self.dialog = Some(AddDialog {
            driver,
            busy: false,
            error: None,
            request_auth: false,
            scope,
            step: 0,
            id_edited: false,
            submitted: false,
            accent: String::new(),
            accent_picker,
            config: json!({"driver": driver}),
            runtime: DraftRuntime::default(),
            runtime_dirty: false,
            pending_identity: None,
            show_more: false,
            registry_mode: RegistryMode::Search,
            registry_query,
            registry_search: None,
            registry_loading: false,
            registry_error: None,
            registry_agents: Vec::new(),
            selected_agent: None,
            prepare: None,
            auth: None,
            checks: std::collections::HashMap::new(),
            _registry_subscription: registry_subscription,
        });
        self.pick_driver(driver, window, cx);
        if driver == ACP_REGISTRY_DRIVER {
            if let Some(dialog) = &mut self.dialog {
                dialog.show_more = true;
            }
            self.search_registry(cx);
        }
    }

    pub(super) fn close_add_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        self.creating = None;
        for token in dialog
            .auth
            .as_ref()
            .and_then(|auth| auth.subscription)
            .into_iter()
            .chain(
                dialog
                    .auth
                    .as_ref()
                    .and_then(|auth| auth.command.as_ref().map(|c| c.0)),
            )
            .chain(dialog.registry_search)
            .chain(dialog.prepare.as_ref().map(|prepare| prepare.0))
            .chain(dialog.checks.into_keys())
        {
            let _ = self.actions.try_send(Action::EndCall { token });
        }
        cx.notify();
    }

    fn add_scope_current(&self, cx: &App) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|dialog| Some(&dialog.scope) == self.current_scope_key(cx).as_ref())
    }

    fn add_accent_changed(&mut self, color: String, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.dialog {
            dialog.accent = color;
            cx.notify();
        }
    }

    fn pick_driver(&mut self, driver: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.driver_allowed(driver) {
            return;
        }
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.driver = driver;
        dialog.step = 0;
        dialog.id_edited = false;
        dialog.submitted = false;
        dialog.error = None;
        dialog.selected_agent = None;
        dialog.registry_mode = RegistryMode::Search;
        dialog.config = json!({"driver": driver});
        dialog.accent.clear();
        dialog.accent_picker.update(cx, |picker, cx| {
            picker.set_value("", window, cx);
        });
        let label = crate::providers::driver_label(driver);
        self.add_label
            .update(cx, |state, cx| state.set_value(label, window, cx));
        self.sync_add_id(window, cx);
        self.make_add_runtime(window, cx);
        cx.notify();
    }

    fn pick_manual_acp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.driver_allowed(ACP_REGISTRY_DRIVER) {
            return;
        }
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.driver = ACP_REGISTRY_DRIVER;
        dialog.registry_mode = RegistryMode::Manual;
        dialog.selected_agent = None;
        dialog.submitted = false;
        dialog.config = json!({"driver": ACP_REGISTRY_DRIVER});
        dialog.step = 0;
        self.add_label
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.sync_add_id(window, cx);
        self.make_add_runtime(window, cx);
        cx.notify();
    }

    fn pick_local_acp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.driver_allowed(ACP_REGISTRY_DRIVER) {
            return;
        }
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.driver = ACP_REGISTRY_DRIVER;
        dialog.registry_mode = RegistryMode::Local;
        dialog.selected_agent = None;
        dialog.submitted = false;
        dialog.config = json!({
            "driver": ACP_REGISTRY_DRIVER,
            "config": {"source": "local", "commandArgs": []},
        });
        dialog.step = 0;
        self.add_label
            .update(cx, |state, cx| state.set_value("Local ACP", window, cx));
        self.sync_add_id(window, cx);
        self.make_add_runtime(window, cx);
        cx.notify();
    }

    fn derived_add_id(&self, cx: &App) -> Option<String> {
        let dialog = self.dialog.as_ref()?;
        let label = self.add_label.read(cx).value().to_string();
        let existing = model::existing_ids(&self.settings);
        if dialog.driver == ACP_REGISTRY_DRIVER {
            if label.trim().is_empty() || label == "ACP Registry" {
                return Some(model::derive_instance_id(
                    "acpRegistry_custom",
                    "",
                    "",
                    &existing,
                ));
            }
            return Some(model::derive_instance_id(
                ACP_REGISTRY_DRIVER,
                "ACP Registry",
                &label,
                &existing,
            ));
        }
        Some(model::derive_instance_id(
            dialog.driver,
            &crate::providers::driver_label(dialog.driver),
            &label,
            &existing,
        ))
    }

    fn sync_add_id(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.derived_add_id(cx) {
            self.add_id
                .update(cx, |state, cx| state.set_value(id, window, cx));
        }
    }

    pub(super) fn add_label_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.as_ref().is_some_and(|dialog| !dialog.id_edited) {
            self.sync_add_id(window, cx);
        }
        cx.notify();
    }

    pub(super) fn add_id_changed(&mut self, cx: &mut Context<Self>) {
        let typed = self.add_id.read(cx).value().to_string();
        let derived = self.derived_add_id(cx);
        if let Some(dialog) = &mut self.dialog
            && derived.as_deref() != Some(typed.as_str())
        {
            dialog.id_edited = true;
        }
        cx.notify();
    }

    pub(super) fn submit_add(&mut self, sign_in: bool, cx: &mut Context<Self>) {
        let scope = self.ctx(cx);
        self.flush_add_runtime(cx);
        let Some(dialog) = &self.dialog else {
            return;
        };
        if dialog.busy
            || !scope.editable
            || scope.in_project
            || !self.add_scope_current(cx)
            || !self.driver_allowed(dialog.driver)
        {
            return;
        }
        let driver = dialog.driver;
        let local_acp =
            driver == ACP_REGISTRY_DRIVER && dialog.registry_mode == RegistryMode::Local;
        let selection_error = self.add_selection_error(cx);
        let id = self.add_id.read(cx).value().trim().to_owned();
        if let Some(dialog) = &mut self.dialog {
            dialog.submitted = true;
            dialog.error = None;
            if selection_error.is_some() {
                dialog.step = 0;
            }
        }
        if model::validate_instance_id(&id, &model::existing_ids(&self.settings)).is_some()
            || selection_error.is_some()
        {
            cx.notify();
            return;
        }
        let label = self.add_label.read(cx).value().to_string();
        let instance = {
            let dialog = self.dialog.as_ref().expect("dialog checked above");
            let environment = dialog
                .config
                .get("environment")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            model::new_instance(driver, &label, &dialog.accent, &dialog.config, &environment)
        };
        let payload = model::create_instance_payload(&id, &instance);
        let sent = self.send(Call::UpdateSettings, payload);
        if let Some(dialog) = &mut self.dialog {
            match sent {
                Some(token) => {
                    dialog.busy = true;
                    dialog.request_auth = sign_in || (driver == ACP_REGISTRY_DRIVER && !local_acp);
                    self.creating = Some((token, id));
                }
                None => dialog.error = Some(tr("Could not reach the server.")),
            }
        }
        cx.notify();
    }

    fn make_add_runtime(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let driver = dialog.driver;
        let stored = dialog.config.clone();
        let sources = self.sources.clone();
        let mut runtime = DraftRuntime::default();
        for spec in model::runtime_fields(driver) {
            let key = spec.key;
            if spec.secret {
                let field = cx.new(|cx| {
                    SecretField::new(format!("provider-add-runtime-{key}"), "", window, cx)
                });
                let saved = model::runtime_secret_saved(&stored, key);
                field.update(cx, |field, cx| {
                    field.set_sources(&sources, cx);
                    field.set_mono(true, cx);
                    field.set_placeholder(spec.placeholder);
                    field.load(&saved, window, cx);
                });
                runtime.subscriptions.push(cx.subscribe_in(
                    &field,
                    window,
                    move |this, _, event: &SecretEvent, window, cx| match event {
                        SecretEvent::Commit => this.commit_add_runtime_secret(key, window, cx),
                        SecretEvent::Check(provider, reference) => {
                            this.check_add_secret(key, provider, reference, cx)
                        }
                        SecretEvent::Changed | SecretEvent::Submit => cx.notify(),
                    },
                ));
                runtime.secrets.push((key, field));
                continue;
            }
            if spec.control == model::Control::Select {
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(spec.placeholder));
            let value = model::runtime_value(&stored, spec.key);
            input.update(cx, |state, cx| state.set_value(value, window, cx));
            runtime.subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        this.commit_add_runtime(key, cx)
                    }
                    _ => {}
                },
            ));
            runtime.inputs.push((key, input));
        }
        dialog.runtime = runtime;
    }

    pub(super) fn commit_add_runtime(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        let Some(spec) = model::runtime_fields(dialog.driver)
            .iter()
            .find(|spec| spec.key == key)
        else {
            return;
        };
        let Some(input) = dialog
            .runtime
            .inputs
            .iter()
            .find(|(field, _)| *field == key)
            .map(|(_, input)| input.clone())
        else {
            return;
        };
        let raw = input.read(cx).value().to_string();
        let typed = raw.trim().to_owned();
        let clears = spec.clear_when_empty && typed.is_empty();
        if !clears && spec.accepts.is_some_and(|accepts| !accepts(&raw)) {
            if let Some(dialog) = &mut self.dialog {
                dialog.runtime.rejected = Some(key);
            }
            cx.notify();
            return;
        }
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.runtime.rejected = None;
        if model::runtime_value(&dialog.config, key) == typed {
            return;
        }
        dialog.config = model::with_runtime_field(&dialog.config, spec, &typed);
        cx.notify();
    }

    fn flush_add_runtime(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        let driver = dialog.driver;
        let mut config = dialog.config.clone();
        let inputs = dialog.runtime.inputs.clone();
        let secrets = dialog.runtime.secrets.clone();
        let mut rejected = None;
        for (key, input) in inputs {
            let Some(spec) = model::runtime_fields(driver)
                .iter()
                .find(|spec| spec.key == key)
            else {
                continue;
            };
            if !model::runtime_field_visible(driver, &config, spec) {
                continue;
            }
            let raw = input.read(cx).value().to_string();
            let typed = raw.trim().to_owned();
            let clears = spec.clear_when_empty && typed.is_empty();
            if !clears && spec.accepts.is_some_and(|accepts| !accepts(&raw)) {
                rejected = Some(key);
                continue;
            }
            config = model::with_runtime_field(&config, spec, &typed);
        }
        for (key, field) in secrets {
            let Some(spec) = model::runtime_fields(driver)
                .iter()
                .find(|spec| spec.key == key)
            else {
                continue;
            };
            if !model::runtime_field_visible(driver, &config, spec) {
                continue;
            }
            let submission = field.read(cx).submission(cx);
            config = model::with_runtime_secret(&config, key, submission);
        }
        if let Some(dialog) = &mut self.dialog {
            dialog.config = config;
            dialog.runtime.rejected = rejected;
        }
    }

    fn commit_add_runtime_secret(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        let Some(field) = dialog
            .runtime
            .secrets
            .iter()
            .find(|(field_key, _)| *field_key == key)
            .map(|(_, field)| field.clone())
        else {
            return;
        };
        let submission = field.read(cx).submission(cx);
        if model::runtime_secret_matches(&dialog.config, key, &submission) {
            return;
        }
        let next = model::with_runtime_secret(&dialog.config, key, submission);
        let saved = model::runtime_secret_saved(&next, key);
        if let Some(dialog) = &mut self.dialog {
            dialog.config = next;
        }
        field.update(cx, |field, cx| field.load(&saved, window, cx));
        cx.notify();
    }

    fn clear_add_runtime_secret(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        if model::runtime_secret_matches(&dialog.config, key, &None) {
            return;
        }
        let next = model::with_runtime_secret(&dialog.config, key, None);
        if let Some(dialog) = &mut self.dialog {
            dialog.config = next;
        }
        if let Some(field) = self
            .dialog
            .as_ref()
            .and_then(|dialog| {
                dialog
                    .runtime
                    .secrets
                    .iter()
                    .find(|(field_key, _)| *field_key == key)
            })
            .map(|(_, field)| field.clone())
        {
            field.update(cx, |field, cx| field.clear(window, cx));
        }
        cx.notify();
    }

    fn check_add_secret(
        &mut self,
        key: &'static str,
        provider: &str,
        reference: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.add_scope_current(cx) {
            return;
        }
        let payload = crate::secret_source::check_payload(provider, reference);
        match self.send(Call::CheckSecretSource, payload) {
            Some(token) => {
                if let Some(dialog) = &mut self.dialog {
                    dialog.checks.insert(token, key);
                }
            }
            None => self.set_add_secret_check(
                key,
                Check::Failed(tr("Could not reach the server.").into()),
                cx,
            ),
        }
    }

    fn set_add_secret_check(&self, key: &'static str, state: Check, cx: &mut Context<Self>) {
        let Some(field) = self
            .dialog
            .as_ref()
            .and_then(|dialog| {
                dialog
                    .runtime
                    .secrets
                    .iter()
                    .find(|(field_key, _)| *field_key == key)
            })
            .map(|(_, field)| field.clone())
        else {
            return;
        };
        field.update(cx, |field, cx| field.set_check(state, cx));
    }

    fn pick_add_runtime(
        &mut self,
        key: &'static str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        let Some(spec) = model::runtime_fields(dialog.driver)
            .iter()
            .find(|spec| spec.key == key)
        else {
            return;
        };
        if model::runtime_select_value(&dialog.config, spec) == value {
            return;
        }
        let next = model::with_runtime_field(&dialog.config, spec, value);
        if let Some(dialog) = &mut self.dialog {
            dialog.config = next;
            dialog.runtime.menu = None;
            if dialog.driver == ACP_REGISTRY_DRIVER && key == "source" {
                dialog.registry_mode = if value == "local" {
                    RegistryMode::Local
                } else {
                    RegistryMode::Manual
                };
            }
        }
        if key == "source" {
            self.make_add_runtime(window, cx);
        }
        cx.notify();
    }

    fn add_selection_error(&self, _cx: &App) -> Option<String> {
        let dialog = self.dialog.as_ref()?;
        if dialog.driver != ACP_REGISTRY_DRIVER {
            return None;
        }
        if dialog.registry_mode == RegistryMode::Local {
            return model::runtime_value(&dialog.config, "commandPath")
                .is_empty()
                .then(|| tr("Executable is required."));
        }
        let selected = dialog.selected_agent.is_some()
            || (dialog.registry_mode == RegistryMode::Manual
                && !model::runtime_value(&dialog.config, "agentId").is_empty());
        (!selected).then(|| tr("Select an ACP or configure one manually."))
    }

    fn set_add_step(&mut self, step: usize, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        if dialog.busy {
            return;
        }
        dialog.step = step;
        dialog.error = None;
        cx.notify();
    }

    fn navigate_add(&mut self, requested: usize, cx: &mut Context<Self>) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        if dialog.busy {
            return;
        }
        let current = dialog.step;
        let last = self.add_step_labels().len().saturating_sub(1);
        let target = requested.min(last);
        if target > current {
            if let Some(error) = self.add_selection_error(cx) {
                if let Some(dialog) = &mut self.dialog {
                    dialog.submitted = true;
                    dialog.error = Some(error);
                    dialog.step = 0;
                }
                cx.notify();
                return;
            }
            let id = self.add_id.read(cx).value().trim().to_owned();
            if let Some(error) =
                model::validate_instance_id(&id, &model::existing_ids(&self.settings))
            {
                if let Some(dialog) = &mut self.dialog {
                    dialog.submitted = true;
                    dialog.error = Some(error);
                    dialog.step = 1;
                }
                cx.notify();
                return;
            }
        }
        let last_editable = if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.driver == ACP_REGISTRY_DRIVER)
        {
            1
        } else {
            2
        };
        if target > last_editable {
            self.submit_add(false, cx);
            return;
        }
        self.set_add_step(target, cx);
    }

    fn start_auth_stage(&mut self, id: String, cx: &mut Context<Self>) {
        let last_step = self.add_step_labels().len().saturating_sub(1);
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.step = last_step;
        dialog.auth = Some(AuthStage {
            instance_id: id,
            subscription: None,
            command: None,
            state: None,
            error: None,
            selected_method: None,
            credentials: Vec::new(),
            terminal: None,
            callback: None,
            inputs_for: String::new(),
            subscriptions: Vec::new(),
        });
        self.subscribe_auth(cx);
        cx.notify();
    }

    fn subscribe_auth(&mut self, cx: &mut Context<Self>) {
        if !self.add_scope_current(cx) {
            return;
        }
        let Some(instance_id) = self
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.auth.as_ref())
            .map(|auth| auth.instance_id.clone())
        else {
            return;
        };
        match self.send(
            Call::ProviderAuthSubscribe,
            json!({"instanceId": instance_id}),
        ) {
            Some(token) => {
                if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
                    auth.subscription = Some(token);
                }
            }
            None => {
                if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
                    auth.error = Some(tr("Could not reach the server."));
                }
            }
        }
    }

    fn start_auth_method(&mut self, method_id: Option<String>, cx: &mut Context<Self>) {
        if !self.add_scope_current(cx) {
            return;
        }
        let Some(auth) = self.dialog.as_ref().and_then(|dialog| dialog.auth.as_ref()) else {
            return;
        };
        if auth.command.is_some() {
            return;
        }
        let instance_id = auth.instance_id.clone();
        let mut payload = json!({"instanceId": instance_id, "callbackMode": "server"});
        if let Some(method_id) = method_id {
            payload["methodId"] = json!(method_id);
        }
        let selected_method = payload["methodId"].as_str().map(str::to_owned);
        match self.send(Call::ProviderAuthStart, payload) {
            Some(token) => {
                if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
                    auth.command = Some((token, AuthCommand::Start));
                    auth.error = None;
                    auth.selected_method = selected_method;
                }
            }
            None => {
                if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
                    auth.error = Some(tr("Could not reach the server."));
                }
            }
        }
        cx.notify();
    }

    fn auth_interaction_url(auth: &AuthStage) -> Option<String> {
        let state = auth.state.as_ref()?;
        state.url().map(str::to_owned)
    }

    fn valid_auth_url(url: &str) -> bool {
        url::Url::parse(url).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
    }

    fn open_auth_url(&mut self, copy: bool, cx: &mut Context<Self>) {
        if !self.add_scope_current(cx) {
            return;
        }
        let Some(auth) = self.dialog.as_ref().and_then(|dialog| dialog.auth.as_ref()) else {
            return;
        };
        if auth.command.is_some() {
            return;
        }
        let Some(url) = Self::auth_interaction_url(auth) else {
            return;
        };
        if !Self::valid_auth_url(&url) {
            if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
                auth.error = Some(tr(
                    "This sign-in link is not a web address, so it was not opened.",
                ));
            }
            cx.notify();
            return;
        }
        let consent = auth.state.as_ref().is_some_and(|state| {
            matches!(
                &state.interaction,
                Some(AuthInteraction::Browser {
                    requires_consent: true,
                    ..
                })
            )
        });
        if copy {
            cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                ClipboardItem::new_string(url.clone()),
            );
        }
        if consent {
            let Some(state) = auth.state.as_ref() else {
                return;
            };
            let (Some(flow_id), Some(interaction)) = (&state.flow_id, state.interaction.as_ref())
            else {
                return;
            };
            let payload = json!({
                "instanceId": auth.instance_id,
                "flowId": flow_id,
                "interactionId": interaction.id(),
                "response": {"type": "browser", "action": "accept"},
            });
            match self.send(Call::ProviderAuthRespond, payload) {
                Some(token) => {
                    if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut())
                    {
                        auth.command = Some((
                            token,
                            AuthCommand::Respond {
                                open_url: (!copy).then_some(url),
                            },
                        ));
                    }
                }
                None => {
                    if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut())
                    {
                        auth.error = Some(tr("Could not reach the server."));
                    }
                }
            }
        } else if !copy {
            cx.open_url(&url);
        }
        cx.notify();
    }

    fn complete_auth_callback(&mut self, cx: &mut Context<Self>) {
        let Some(auth) = self.dialog.as_ref().and_then(|dialog| dialog.auth.as_ref()) else {
            return;
        };
        let Some(state) = auth.state.as_ref() else {
            return;
        };
        let (Some(flow_id), Some(callback)) = (&state.flow_id, auth.callback.as_ref()) else {
            return;
        };
        let callback_url = callback.read(cx).value().trim().to_owned();
        if callback_url.is_empty() {
            return;
        }
        let payload = json!({
            "instanceId": auth.instance_id,
            "flowId": flow_id,
            "callbackUrl": callback_url,
        });
        self.send_auth_command(AuthCommand::Complete, payload, cx);
    }

    fn submit_auth_credentials(&mut self, cx: &mut Context<Self>) {
        let Some(auth) = self.dialog.as_ref().and_then(|dialog| dialog.auth.as_ref()) else {
            return;
        };
        let Some(state) = auth.state.as_ref() else {
            return;
        };
        let (Some(flow_id), Some(interaction)) = (&state.flow_id, state.interaction.as_ref())
        else {
            return;
        };
        if !matches!(interaction, AuthInteraction::Credentials { .. }) {
            return;
        }
        let mut values = serde_json::Map::new();
        for (name, input) in &auth.credentials {
            values.insert(name.clone(), json!(input.read(cx).value().to_string()));
        }
        let payload = json!({
            "instanceId": auth.instance_id,
            "flowId": flow_id,
            "interactionId": interaction.id(),
            "response": {"type": "credentials", "values": values},
        });
        self.send_auth_command(AuthCommand::Respond { open_url: None }, payload, cx);
    }

    fn submit_auth_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(auth) = self.dialog.as_ref().and_then(|dialog| dialog.auth.as_ref()) else {
            return;
        };
        let Some(state) = auth.state.as_ref() else {
            return;
        };
        let (Some(flow_id), Some(interaction)) = (&state.flow_id, state.interaction.as_ref())
        else {
            return;
        };
        if !matches!(interaction, AuthInteraction::Terminal { .. }) {
            return;
        }
        let Some(input) = auth.terminal.as_ref() else {
            return;
        };
        let data = input.read(cx).value().to_string();
        if data.is_empty() {
            return;
        }
        let payload = json!({
            "instanceId": auth.instance_id,
            "flowId": flow_id,
            "interactionId": interaction.id(),
            "response": {"type": "terminal", "data": data, "binary": false},
        });
        self.send_auth_command(AuthCommand::Respond { open_url: None }, payload, cx);
    }

    fn cancel_auth(&mut self, cx: &mut Context<Self>) {
        let Some(auth) = self.dialog.as_ref().and_then(|dialog| dialog.auth.as_ref()) else {
            return;
        };
        let Some(flow_id) = auth.state.as_ref().and_then(|state| state.flow_id.clone()) else {
            return;
        };
        let payload = json!({"instanceId": auth.instance_id, "flowId": flow_id});
        self.send_auth_command(AuthCommand::Cancel, payload, cx);
    }

    fn send_auth_command(&mut self, command: AuthCommand, payload: Value, cx: &mut Context<Self>) {
        if !self.add_scope_current(cx)
            || self
                .dialog
                .as_ref()
                .and_then(|dialog| dialog.auth.as_ref())
                .is_none_or(|auth| auth.command.is_some())
        {
            return;
        }
        let call = match command {
            AuthCommand::Start => Call::ProviderAuthStart,
            AuthCommand::Respond { .. } => Call::ProviderAuthRespond,
            AuthCommand::Complete => Call::ProviderAuthComplete,
            AuthCommand::Cancel => Call::ProviderAuthCancel,
        };
        match self.send(call, payload) {
            Some(token) => {
                if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
                    auth.command = Some((token, command));
                    auth.error = None;
                }
            }
            None => {
                if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
                    auth.error = Some(tr("Could not reach the server."));
                }
            }
        }
        cx.notify();
    }

    fn auth_inputs_key(state: Option<&AuthState>) -> String {
        let Some(state) = state else {
            return String::new();
        };
        match state.interaction.as_ref() {
            Some(AuthInteraction::Browser { id, .. }) => format!("browser:{id}"),
            Some(AuthInteraction::DeviceCode { id, .. }) => format!("device:{id}"),
            Some(AuthInteraction::Terminal { id, .. }) => format!("terminal:{id}"),
            Some(AuthInteraction::Credentials { id, .. }) => format!("credentials:{id}"),
            None => format!("none:{:?}", state.authorization_url),
        }
    }

    fn ensure_auth_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.dialog else {
            return;
        };
        let Some(auth) = dialog.auth.as_ref() else {
            return;
        };
        let key = Self::auth_inputs_key(auth.state.as_ref());
        if auth.inputs_for == key {
            return;
        }
        let interaction = auth
            .state
            .as_ref()
            .and_then(|state| state.interaction.clone());
        let mut credentials = Vec::new();
        let mut terminal = None;
        let mut callback = None;
        let mut subscriptions = Vec::new();
        match interaction.as_ref() {
            Some(AuthInteraction::Credentials { fields, .. }) => {
                for field in fields {
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder(&field.label));
                    if field.secret {
                        input.update(cx, |state, cx| state.set_masked(true, window, cx));
                    }
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        |_, _, event: &InputEvent, _, cx| {
                            if matches!(event, InputEvent::Change) {
                                cx.notify();
                            }
                        },
                    ));
                    credentials.push((field.name.clone(), input));
                }
            }
            Some(AuthInteraction::Terminal { .. }) => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a response"));
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    |this, _, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.submit_auth_terminal(cx);
                        }
                    },
                ));
                terminal = Some(input);
            }
            _ => {
                let show_callback = auth.state.as_ref().is_some_and(|state| {
                    state.url().is_some()
                        && match state.interaction.as_ref() {
                            Some(AuthInteraction::Browser {
                                accepts_callback, ..
                            }) => *accepts_callback == Some(true),
                            None => true,
                            _ => false,
                        }
                });
                if show_callback {
                    let input =
                        cx.new(|cx| InputState::new(window, cx).placeholder("Callback URL"));
                    input.update(cx, |state, cx| state.set_masked(true, window, cx));
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        |this, _, event: &InputEvent, _, cx| {
                            if matches!(event, InputEvent::PressEnter { .. }) {
                                this.complete_auth_callback(cx);
                            }
                        },
                    ));
                    callback = Some(input);
                }
            }
        }
        if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
            auth.credentials = credentials;
            auth.terminal = terminal;
            auth.callback = callback;
            auth.inputs_for = key;
            auth.subscriptions = subscriptions;
        }
    }

    fn auth_call(&mut self, token: u64, event: &CallEvent, cx: &mut Context<Self>) -> bool {
        let subscription = self
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.auth.as_ref())
            .and_then(|auth| auth.subscription);
        if subscription == Some(token) {
            match event {
                CallEvent::Progress(value) => {
                    if let Ok(state) = serde_json::from_value::<AuthState>(value.clone()) {
                        let succeeded = state.phase == "succeeded";
                        if let Some(auth) =
                            self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut())
                        {
                            auth.state = Some(state);
                            auth.error = None;
                        }
                        if succeeded {
                            self.refresh_providers("primary", cx);
                        }
                    }
                }
                CallEvent::Done(_) => {
                    if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut())
                    {
                        auth.subscription = None;
                    }
                }
                CallEvent::Failed(message) => {
                    if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut())
                    {
                        auth.subscription = None;
                        auth.error = Some(message.clone());
                    }
                }
            }
            return true;
        }
        let command = self
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.auth.as_ref())
            .and_then(|auth| auth.command.as_ref())
            .filter(|(pending, _)| *pending == token)
            .map(|(_, command)| command.clone());
        let Some(command) = command else {
            return false;
        };
        if matches!(event, CallEvent::Progress(_)) {
            return true;
        }
        if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
            auth.command = None;
        }
        match event {
            CallEvent::Done(value) => {
                if let Ok(state) = serde_json::from_value::<AuthState>(value.clone()) {
                    if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut())
                    {
                        auth.state = Some(state);
                        auth.error = None;
                    }
                }
                if let AuthCommand::Respond {
                    open_url: Some(url),
                } = command
                {
                    cx.open_url(&url);
                }
            }
            CallEvent::Failed(message) => {
                if let Some(auth) = self.dialog.as_mut().and_then(|dialog| dialog.auth.as_mut()) {
                    auth.error = Some(message.clone());
                }
            }
            CallEvent::Progress(_) => {}
        }
        true
    }

    pub(super) fn on_add_call(
        &mut self,
        token: u64,
        event: &CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.registry_call(token, event, cx) || self.auth_call(token, event, cx) {
            return true;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return self
                .dialog
                .as_ref()
                .is_some_and(|dialog| dialog.checks.contains_key(&token));
        }
        let Some(key) = self
            .dialog
            .as_mut()
            .and_then(|dialog| dialog.checks.remove(&token))
        else {
            return false;
        };
        let state = match event {
            CallEvent::Done(value) if value["_tag"] == "Resolved" => Check::Resolved,
            CallEvent::Done(value) => Check::Failed(
                value["detail"]
                    .as_str()
                    .unwrap_or("The secret could not be resolved.")
                    .to_owned(),
            ),
            CallEvent::Failed(message) => Check::Failed(message.clone()),
            CallEvent::Progress(_) => return true,
        };
        self.set_add_secret_check(key, state, cx);
        true
    }

    fn toggle_more(&mut self, cx: &mut Context<Self>) {
        let (search, allowed) = {
            let Some(dialog) = &mut self.dialog else {
                return;
            };
            dialog.show_more = !dialog.show_more;
            (
                dialog.show_more
                    && dialog.registry_agents.is_empty()
                    && dialog.registry_search.is_none(),
                self.driver_allowed(ACP_REGISTRY_DRIVER),
            )
        };
        let search = search && allowed;
        if search {
            self.search_registry(cx);
        }
        cx.notify();
    }

    fn search_registry(&mut self, cx: &mut Context<Self>) {
        if !self.add_scope_current(cx) || !self.driver_allowed(ACP_REGISTRY_DRIVER) {
            return;
        }
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.registry_search.is_some())
        {
            return;
        }
        let Some(query) = self
            .dialog
            .as_ref()
            .map(|dialog| dialog.registry_query.read(cx).value().trim().to_owned())
        else {
            return;
        };
        let payload = if query.is_empty() {
            json!({"query": "", "limit": 512})
        } else {
            json!({"query": query})
        };
        let sent = self.send(Call::SearchAcpRegistry, payload);
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        match sent {
            Some(token) => {
                dialog.registry_search = Some(token);
                dialog.registry_loading = true;
                dialog.registry_error = None;
            }
            None => dialog.registry_error = Some(tr("Could not reach the server.")),
        }
        cx.notify();
    }

    fn prepare_agent(&mut self, agent: AcpAgent, cx: &mut Context<Self>) {
        if !self.add_scope_current(cx) || !self.driver_allowed(ACP_REGISTRY_DRIVER) {
            return;
        }
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.prepare.is_some())
        {
            return;
        }
        let sent = self.send(Call::PrepareAcpRegistryAgent, json!({"agentId": agent.id}));
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        match sent {
            Some(token) => {
                dialog.prepare = Some((token, agent));
                dialog.registry_error = None;
            }
            None => dialog.registry_error = Some(tr("Could not reach the server.")),
        }
        cx.notify();
    }

    fn registry_call(&mut self, token: u64, event: &CallEvent, cx: &mut Context<Self>) -> bool {
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.registry_search == Some(token))
        {
            if let Some(dialog) = &mut self.dialog {
                dialog.registry_search = None;
                dialog.registry_loading = false;
            }
            match event {
                CallEvent::Done(value) => {
                    match serde_json::from_value::<AcpSearchResult>(value.clone()) {
                        Ok(result) => {
                            if let Some(dialog) = &mut self.dialog {
                                dialog.registry_agents = result.agents;
                                dialog.registry_error = None;
                            }
                        }
                        Err(error) => {
                            if let Some(dialog) = &mut self.dialog {
                                dialog.registry_error = Some(format!(
                                    "The registry returned an invalid response: {error}"
                                ));
                            }
                        }
                    }
                }
                CallEvent::Failed(message) => {
                    if let Some(dialog) = &mut self.dialog {
                        dialog.registry_error = Some(message.clone());
                    }
                }
                CallEvent::Progress(_) => {}
            }
            return true;
        }
        let prepared = self
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.prepare.as_ref())
            .filter(|(pending, _)| *pending == token)
            .map(|(_, agent)| agent.clone());
        let Some(agent) = prepared else {
            return false;
        };
        if let Some(dialog) = &mut self.dialog {
            dialog.prepare = None;
        }
        match event {
            CallEvent::Done(value) => {
                match serde_json::from_value::<AcpPrepareResult>(value.clone()) {
                    Ok(result) if result.prepared => {
                        self.select_prepared_agent(agent, result, cx);
                    }
                    Ok(_) => {
                        if let Some(dialog) = &mut self.dialog {
                            dialog.registry_error = Some(tr("The ACP could not be prepared."));
                        }
                    }
                    Err(error) => {
                        if let Some(dialog) = &mut self.dialog {
                            dialog.registry_error =
                                Some(format!("The ACP could not be prepared: {error}"));
                        }
                    }
                }
            }
            CallEvent::Failed(message) => {
                if let Some(dialog) = &mut self.dialog {
                    dialog.registry_error = Some(message.clone());
                }
            }
            CallEvent::Progress(_) => {}
        }
        true
    }

    fn select_prepared_agent(
        &mut self,
        mut agent: AcpAgent,
        prepared: AcpPrepareResult,
        cx: &mut Context<Self>,
    ) {
        agent.version = prepared.version;
        agent.distribution = prepared.distribution;
        let mut config = json!({
            "agentId": prepared.agent_id,
            "distribution": agent.distribution,
        });
        if let Some(icon) = agent
            .icon
            .as_deref()
            .and_then(model::official_acp_registry_icon_url)
        {
            config["registryIconUrl"] = json!(icon);
        }
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.driver = ACP_REGISTRY_DRIVER;
        dialog.selected_agent = Some(agent.clone());
        dialog.registry_mode = RegistryMode::Search;
        dialog.config = json!({"driver": ACP_REGISTRY_DRIVER, "config": config});
        dialog.step = 1;
        dialog.id_edited = true;
        dialog.submitted = false;
        dialog.error = None;
        dialog.accent.clear();
        let existing = model::existing_ids(&self.settings);
        let next_id = if agent.name == "ACP Registry" {
            model::derive_instance_id("acpRegistry_custom", "", "", &existing)
        } else {
            model::derive_instance_id(ACP_REGISTRY_DRIVER, "ACP Registry", &agent.name, &existing)
        };
        dialog.pending_identity = Some((agent.name.clone(), next_id));
        dialog.runtime_dirty = true;
        cx.notify();
    }

    fn ensure_add_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self
            .dialog
            .as_mut()
            .and_then(|dialog| dialog.pending_identity.take());
        if let Some((label, id)) = pending {
            self.add_label
                .update(cx, |state, cx| state.set_value(label, window, cx));
            self.add_id
                .update(cx, |state, cx| state.set_value(id, window, cx));
            if let Some(dialog) = &self.dialog {
                dialog
                    .accent_picker
                    .update(cx, |picker, cx| picker.set_value("", window, cx));
            }
        }
        let rebuild = self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.runtime_dirty);
        if rebuild {
            if let Some(dialog) = &mut self.dialog {
                dialog.runtime_dirty = false;
            }
            self.make_add_runtime(window, cx);
        }
        let disabled = self.dialog.as_ref().is_some_and(|dialog| dialog.busy);
        if let Some(dialog) = &self.dialog {
            dialog
                .accent_picker
                .update(cx, |picker, cx| picker.set_disabled(disabled, cx));
        }
    }

    pub(super) fn finish_create(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        dialog.busy = false;
        if dialog.request_auth {
            self.start_auth_stage(id, cx);
        } else {
            self.close_add_dialog(cx);
            self.selected = Some(id);
        }
        cx.notify();
    }

    fn add_step_labels(&self) -> &'static [&'static str] {
        const PROVIDER: [&str; 3] = ["Provider", "Identity", "Config"];
        const ACP: [&str; 3] = ["Provider", "Identity", "Sign in"];
        const LOCAL: [&str; 2] = ["Provider", "Identity"];
        match self.dialog.as_ref() {
            Some(dialog) if dialog.driver == ACP_REGISTRY_DRIVER => {
                if dialog.registry_mode == RegistryMode::Local {
                    &LOCAL
                } else {
                    &ACP
                }
            }
            _ => &PROVIDER,
        }
    }

    fn wizard_driver_label(driver: &str) -> &'static str {
        match driver {
            "codex" => "Codex",
            "claudeAgent" => "Claude",
            "cursor" => "Grok Build",
            "opencode" => "OpenCode",
            "antigravity" => "Antigravity",
            "muse" => "Muse Code",
            "pi" => "Pi",
            "fx" => "fx",
            "kiro" => "Kiro",
            ACP_REGISTRY_DRIVER => "ACP Registry",
            _ => "Provider",
        }
    }

    fn driver_card(&self, driver: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.driver == driver);
        let busy = self.dialog.as_ref().is_some_and(|dialog| dialog.busy);
        let allowed = self.driver_allowed(driver);
        let label = Self::wizard_driver_label(driver);
        let mark = Mark {
            driver: driver.to_owned(),
            display_name: label.to_owned(),
            badge: None,
        };
        let theme = Tokens::of(cx);
        let view = cx.entity();
        div()
            .id(SharedString::from(format!("provider-driver-{driver}")))
            .w(px(260.))
            .h(px(52.))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(8.))
            .border_1()
            .border_color(if chosen {
                theme.primary
            } else if theme.dark {
                gpui::white().opacity(0.08)
            } else {
                gpui::black().opacity(0.08)
            })
            .bg(if chosen {
                theme.primary.opacity(if theme.dark { 0.15 } else { 0.08 })
            } else {
                theme.card
            })
            .when(allowed && !busy, |card| {
                card.cursor_pointer()
                    .hover(|style| style.bg(theme.accent.opacity(0.35)))
            })
            .when(!allowed, |card| card.opacity(0.48))
            .debug_selector(move || format!("provider-driver-{driver}"))
            .child(crate::ui::provider_mark(&mark, 1., cx))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(div().truncate().text_sm().child(label)),
            )
            .when(driver == "kiro", |card| {
                card.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr("Early Access")),
                )
            })
            .when(chosen, |card| {
                card.child(
                    Icon::new(IconName::Check)
                        .size(px(14.))
                        .text_color(theme.primary),
                )
            })
            .when(allowed && !busy, |card| {
                card.on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.pick_driver(driver, window, cx));
                })
            })
            .into_any_element()
    }

    fn provider_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (show_more, driver, busy) = self
            .dialog
            .as_ref()
            .map(|dialog| (dialog.show_more, dialog.driver, dialog.busy))
            .unwrap_or_default();
        let featured = model::FEATURED_DRIVERS
            .iter()
            .filter(|driver| self.driver_allowed(driver))
            .map(|driver| self.driver_card(driver, cx));
        let mut body = v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("Provider")),
            )
            .child(h_flex().flex_wrap().gap_2().children(featured));
        if show_more {
            body = body.child(
                h_flex().flex_wrap().gap_2().children(
                    model::MORE_DRIVERS
                        .iter()
                        .filter(|driver| self.driver_allowed(driver))
                        .map(|driver| self.driver_card(driver, cx)),
                ),
            );
        }
        let toggle = button("provider-show-more", Variant::GhostMuted, !busy, cx)
            .child(if show_more {
                tr("Show less")
            } else {
                tr("Show more")
            })
            .debug_selector(|| "provider-show-more".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_more(cx)));
        body = body.child(h_flex().child(toggle));
        if driver == "codex"
            && self.driver_allowed("codex")
            && self
                .locks("codex")
                .is_none_or(|locks| !locks.config_keys.iter().any(|key| key == "setupMode"))
        {
            body = body.child(
                button("provider-add-codex-account", Variant::GhostMuted, !busy, cx)
                    .child(tr("Connect a ChatGPT account instead"))
                    .debug_selector(|| "provider-add-codex-account".to_owned())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_codex_account_dialog(window, cx)
                    })),
            );
        }
        if show_more && self.driver_allowed(ACP_REGISTRY_DRIVER) {
            body = body.child(self.acp_registry_section(window, cx));
        }
        if driver == ACP_REGISTRY_DRIVER
            && self.dialog.as_ref().is_some_and(|dialog| dialog.submitted)
            && let Some(error) = self.add_selection_error(cx)
        {
            body = body.child(problem(error, cx));
        }
        body.into_any_element()
    }

    fn acp_registry_section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((mode, query, preparing, registry_error, loading, agents)) =
            self.dialog.as_ref().map(|dialog| {
                (
                    dialog.registry_mode,
                    dialog.registry_query.clone(),
                    dialog.prepare.is_some(),
                    dialog.registry_error.clone(),
                    dialog.registry_loading,
                    dialog.registry_agents.clone(),
                )
            })
        else {
            return div().into_any_element();
        };
        let mut body = v_flex().gap_3().child(
            h_flex()
                .items_center()
                .gap_3()
                .child(div().flex_1().h(px(1.)).bg(Tokens::of(cx).border))
                .child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(tr("Or choose from ACP Registry")),
                )
                .child(div().flex_1().h(px(1.)).bg(Tokens::of(cx).border)),
        );
        if mode != RegistryMode::Search {
            let title = if mode == RegistryMode::Local {
                "Local ACP command"
            } else {
                "Enter manually"
            };
            body = body
                .child(
                    h_flex()
                        .items_start()
                        .justify_between()
                        .gap_3()
                        .child(
                            v_flex().gap_1().child(div().text_sm().child(title)).child(
                                div()
                                    .text_xs()
                                    .text_color(Tokens::of(cx).muted_foreground)
                                    .child(if mode == RegistryMode::Local {
                                        tr("Run an installed ACP executable on this environment.")
                                    } else {
                                        tr("Enter an official registry ID and any local overrides.")
                                    }),
                            ),
                        )
                        .child(
                            button("provider-acp-search-mode", Variant::GhostMuted, true, cx)
                                .child(tr("Search registry"))
                                .debug_selector(|| "provider-acp-search-mode".to_owned())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(dialog) = &mut this.dialog {
                                        dialog.registry_mode = RegistryMode::Search;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(self.add_runtime_form(window, cx));
            return body.into_any_element();
        }
        body = body.child(
            h_flex()
                .gap_2()
                .child(div().flex_1().child(field(&query, preparing, window, cx)))
                .child(
                    button("provider-acp-search", Variant::Outline, !preparing, cx)
                        .child(tr("Search"))
                        .debug_selector(|| "provider-acp-search".to_owned())
                        .on_click(cx.listener(|this, _, _, cx| this.search_registry(cx))),
                )
                .child(
                    button("provider-acp-manual", Variant::GhostMuted, !preparing, cx)
                        .child(tr("Enter manually"))
                        .debug_selector(|| "provider-acp-manual".to_owned())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.pick_manual_acp(window, cx)),
                        ),
                )
                .child(
                    button("provider-acp-local", Variant::Outline, !preparing, cx)
                        .child(tr("Local ACP command"))
                        .debug_selector(|| "provider-acp-local".to_owned())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.pick_local_acp(window, cx)),
                        ),
                ),
        );
        if let Some(error) = &registry_error {
            body = body.child(problem(error.clone(), cx));
        }
        if loading {
            body = body.child(
                h_flex()
                    .min_h(px(64.))
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(spinner(14., Tokens::of(cx).muted_foreground))
                    .child(
                        div()
                            .text_sm()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(tr("Searching the registry...")),
                    ),
            );
        } else if agents.is_empty() {
            body = body.child(
                div()
                    .min_h(px(64.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(tr("No compatible agents found")),
            );
        } else {
            let agents = agents
                .iter()
                .filter(|agent| !FIRST_CLASS_ACP_AGENTS.contains(&agent.id.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            body = body.child(
                v_flex().gap_1().children(
                    agents
                        .into_iter()
                        .enumerate()
                        .map(|(index, agent)| self.acp_agent_row(index, agent, window, cx)),
                ),
            );
        }
        body.into_any_element()
    }

    fn acp_agent_row(
        &self,
        index: usize,
        agent: AcpAgent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let configured = model::acp_registry_agent_configured(&self.settings, &agent.id);
        let preparing = self
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.prepare.as_ref())
            .is_some_and(|(_, pending)| pending.id == agent.id);
        let view = cx.entity();
        let label = format!(
            "{} · v{} · {}",
            agent.name, agent.version, agent.distribution
        );
        h_flex()
            .id(SharedString::from(format!("provider-acp-agent-{index}")))
            .min_h(px(44.))
            .items_center()
            .gap_3()
            .px_2()
            .rounded(px(6.))
            .hover(|style| style.bg(Tokens::of(cx).accent.opacity(0.25)))
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(div().truncate().text_sm().child(label))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(agent.description.clone()),
                    ),
            )
            .child(
                button(
                    SharedString::from(format!("provider-acp-add-{index}")),
                    Variant::Outline,
                    !configured && !preparing,
                    cx,
                )
                .child(tr(if configured {
                    "Added"
                } else if preparing {
                    "Preparing..."
                } else {
                    "Add"
                }))
                .debug_selector(move || format!("provider-acp-add-{index}"))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.prepare_agent(agent.clone(), cx));
                }),
            )
            .into_any_element()
    }

    fn add_runtime_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(dialog) = &self.dialog else {
            return div().into_any_element();
        };
        let driver = dialog.driver;
        let stored = dialog.config.clone();
        let specs = model::runtime_fields(driver);
        let locks = self.locks(driver);
        let mut rows = Vec::new();
        for spec in specs {
            if !model::runtime_field_visible(driver, &stored, spec) {
                continue;
            }
            let acp_local = driver == ACP_REGISTRY_DRIVER
                && model::runtime_fields(driver)
                    .iter()
                    .find(|candidate| candidate.key == "source")
                    .is_some_and(|source| model::runtime_select_value(&stored, source) == "local");
            let (label, description, placeholder) = if acp_local && spec.key == "commandPath" {
                (
                    "Executable",
                    "Executable name or path on this environment.",
                    "e.g. dsh",
                )
            } else {
                (spec.label, spec.description, spec.placeholder)
            };
            let locked = locks.as_ref().and_then(|locks| {
                locks
                    .config_keys
                    .contains(spec.key)
                    .then(|| locks.reason.clone())
            });
            let disabled = dialog.busy || locked.is_some();
            let mut description_row = v_flex().gap_1().child(description);
            if let Some(reason) = locked.clone() {
                description_row = description_row.child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(reason),
                );
            }
            if dialog.runtime.rejected == Some(spec.key) {
                description_row = description_row.child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).destructive)
                        .child(tr("Enter a valid value.")),
                );
            }
            let control = if spec.secret {
                let field = dialog
                    .runtime
                    .secrets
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
                        SharedString::from(format!("provider-add-runtime-clear-{key}")),
                        Variant::GhostDestructive,
                        true,
                        cx,
                    )
                    .size(px(20.))
                    .tooltip(tooltip(format!("Clear {label}")))
                    .child(Icon::new(Icons::X).size(px(12.)))
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.clear_add_runtime_secret(key, window, cx)
                        })
                    })
                    .into_any_element()
                });
                field.update(cx, |field, cx| {
                    field.set_disabled(disabled, cx);
                    field.value_element(clear, window, cx)
                })
            } else if spec.control == model::Control::Select {
                self.add_select_control(spec, &stored, disabled, window, cx)
            } else {
                let Some(input) = dialog
                    .runtime
                    .inputs
                    .iter()
                    .find(|(key, _)| *key == spec.key)
                    .map(|(_, input)| input.clone())
                else {
                    continue;
                };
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
                        dialog.runtime.rejected == Some(spec.key),
                        disabled,
                        window,
                        cx,
                    ))
                    .into_any_element()
            };
            rows.push(
                row(
                    label,
                    description_row,
                    None,
                    h_flex()
                        .w(px(288.))
                        .justify_end()
                        .child(control)
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        if rows.is_empty() {
            div().into_any_element()
        } else {
            v_flex().gap_3().children(rows).into_any_element()
        }
    }

    fn add_select_control(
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
        let open = self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.runtime.menu == Some(key));
        let options = spec.options;
        Popover::new(SharedString::from(format!("provider-add-runtime-{key}")))
            .anchor(Anchor::TopLeft)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change({
                let view = view.clone();
                move |opened, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(dialog) = &mut this.dialog {
                            dialog.runtime.menu = opened.then_some(key);
                        }
                        cx.notify();
                    });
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
                            "provider-add-runtime-{key}-{}",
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
                        .on_click(move |_, window, cx| {
                            let value = option.value;
                            view.update(cx, |this, cx| {
                                this.pick_add_runtime(key, value, window, cx);
                            });
                        })
                }))
            })
            .into_any_element()
    }

    fn identity_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(dialog) = &self.dialog else {
            return div().into_any_element();
        };
        let busy = dialog.busy;
        let submitted = dialog.submitted;
        let accent = dialog.accent_picker.clone();
        let selected_agent = dialog.selected_agent.clone();
        let existing = model::existing_ids(&self.settings);
        let typed = self.add_id.read(cx).value().to_string();
        let id_error = model::validate_instance_id(&typed, &existing).filter(|_| submitted);
        let mut body = v_flex().gap_3();
        if let Some(agent) = selected_agent {
            body = body.child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .pb_3()
                    .border_b_1()
                    .border_color(Tokens::of(cx).border)
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().child(agent.name))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Tokens::of(cx).muted_foreground)
                                    .child(format!("v{} · {}", agent.version, agent.distribution)),
                            ),
                    ),
            );
        }
        body = body
            .child(
                row(
                    tr("Label"),
                    tr("Shown in the provider list."),
                    None,
                    h_flex()
                        .w(px(288.))
                        .justify_end()
                        .child(
                            div()
                                .w(px(224.))
                                .child(field(&self.add_label, busy, window, cx)),
                        )
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            )
            .child(
                row(
                    tr("Instance ID"),
                    v_flex()
                        .gap_1()
                        .child(tr("Letters, digits, '-' and '_'. It cannot change later."))
                        .children(id_error.map(|error| {
                            div()
                                .text_xs()
                                .text_color(Tokens::of(cx).destructive)
                                .child(error)
                                .into_any_element()
                        })),
                    None,
                    h_flex()
                        .w(px(288.))
                        .justify_end()
                        .child(
                            div()
                                .w(px(224.))
                                .child(field(&self.add_id, busy, window, cx)),
                        )
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            )
            .child(
                row(
                    tr("Accent color"),
                    tr("Optional marker shown in the picker."),
                    None,
                    h_flex()
                        .w(px(288.))
                        .justify_end()
                        .child(accent)
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        if let Some(error) = dialog.error.clone() {
            body = body.child(problem(error, cx));
        }
        body.into_any_element()
    }

    fn wizard_dialog_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let Some((busy, step, driver)) = self
            .dialog
            .as_ref()
            .map(|dialog| (dialog.busy, dialog.step, dialog.driver))
        else {
            return div().into_any_element();
        };
        let labels = self.add_step_labels();
        let steps = wizard_steps(
            "provider-add-steps",
            labels,
            step,
            Rc::new({
                let view = view.clone();
                move |index, _, cx| {
                    view.update(cx, |this, cx| this.navigate_add(index, cx));
                }
            }),
            cx,
        );
        let header = wizard_header(
            "Add provider",
            Some("Add an account or configure a provider on this environment."),
            steps,
            cx,
        );
        let body = match step {
            0 => self.provider_step(window, cx),
            1 => self.identity_step(window, cx),
            _ => {
                let form = self.add_runtime_form(window, cx);
                let has_fields = !model::runtime_fields(
                    self.dialog
                        .as_ref()
                        .map(|dialog| dialog.driver)
                        .unwrap_or(""),
                )
                .is_empty();
                if has_fields {
                    form
                } else {
                    div()
                        .text_sm()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(tr("This driver has no required configuration. You can add the instance now."))
                        .into_any_element()
                }
            }
        };
        let body = div()
            .id("provider-add-body")
            .debug_selector(|| "provider-add-body".to_owned())
            .max_h(px(560.))
            .overflow_y_scroll()
            .child(body)
            .into_any_element();
        let mut actions = Vec::new();
        if step == 0 && driver == "codex" {
            actions.push(
                button("provider-add-manual", Variant::Outline, !busy, cx)
                    .child(tr("Configure manually"))
                    .debug_selector(|| "provider-add-manual".to_owned())
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.navigate_add(1, cx));
                        }
                    })
                    .into_any_element(),
            );
            actions.push(
                button("provider-add-codex-sign-in", Variant::Primary, !busy, cx)
                    .child(if busy {
                        tr("Adding...")
                    } else {
                        tr("Sign in to Codex")
                    })
                    .debug_selector(|| "provider-add-codex-sign-in".to_owned())
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.submit_add(true, cx));
                        }
                    })
                    .into_any_element(),
            );
        } else {
            let last_editable = if driver == ACP_REGISTRY_DRIVER { 1 } else { 2 };
            let primary = if step >= last_editable {
                let label = if busy {
                    "Adding..."
                } else if driver == ACP_REGISTRY_DRIVER
                    && self
                        .dialog
                        .as_ref()
                        .is_some_and(|dialog| dialog.registry_mode != RegistryMode::Local)
                {
                    "Continue to sign-in"
                } else {
                    "Add instance"
                };
                button("provider-add-confirm", Variant::Primary, !busy, cx)
                    .child(label)
                    .debug_selector(|| "provider-add-confirm".to_owned())
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.submit_add(false, cx));
                        }
                    })
                    .into_any_element()
            } else {
                button("provider-add-next", Variant::Primary, !busy, cx)
                    .child(tr("Next"))
                    .debug_selector(|| "provider-add-next".to_owned())
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.navigate_add(step + 1, cx));
                        }
                    })
                    .into_any_element()
            };
            actions.push(primary);
        }
        let back = button("provider-add-cancel", Variant::Outline, !busy, cx)
            .child(if step == 0 { tr("Cancel") } else { tr("Back") })
            .debug_selector(|| "provider-add-cancel".to_owned())
            .on_click({
                let view = view.clone();
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.dialog.as_ref().is_some_and(|dialog| dialog.step == 0) {
                            this.close_add_dialog(cx);
                        } else if let Some(dialog) = &mut this.dialog {
                            dialog.step = dialog.step.saturating_sub(1);
                            cx.notify();
                        }
                    });
                }
            })
            .into_any_element();
        let footer = wizard_footer(None, vec![back].into_iter().chain(actions).collect());
        let dismiss = {
            let view = view.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    if this.dialog.as_ref().is_some_and(|dialog| !dialog.busy) {
                        this.close_add_dialog(cx);
                    }
                });
            })
        };
        wizard_popup_with_scroll_body("provider-add", [header, body, footer], dismiss, cx)
    }

    fn auth_dialog_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_auth_inputs(window, cx);
        let view = cx.entity();
        let Some(dialog) = &self.dialog else {
            return div().into_any_element();
        };
        let Some(auth) = dialog.auth.as_ref() else {
            return div().into_any_element();
        };
        let state = auth.state.clone();
        let instance = self
            .instances
            .iter()
            .find(|instance| instance.id == auth.instance_id)
            .cloned();
        let signed_in = instance.as_ref().is_some_and(|instance| {
            instance.auth.status == "authenticated"
                || (instance.auth.status == "unknown"
                    && state
                        .as_ref()
                        .is_some_and(|state| state.phase == "succeeded"))
        });
        let active = state.as_ref().is_some_and(AuthState::active);
        let methods = state
            .as_ref()
            .and_then(|state| state.methods.clone())
            .unwrap_or_default();
        let can_default_sign_in = !active
            && !signed_in
            && methods.is_empty()
            && state.is_some()
            && instance.as_ref().is_some_and(|instance| {
                instance.driver != ACP_REGISTRY_DRIVER
                    && instance
                        .setup
                        .as_ref()
                        .is_some_and(|setup| setup.can_authenticate)
            });
        let documentation = instance
            .as_ref()
            .and_then(|instance| instance.setup.as_ref())
            .and_then(|setup| setup.documentation_url.clone())
            .filter(|url| Self::valid_auth_url(url));
        let steps = wizard_steps(
            "provider-auth-steps",
            &["Provider", "Identity", "Sign in"],
            2,
            Rc::new(|_, _, _| {}),
            cx,
        );
        let header = wizard_header(
            "Add provider",
            Some("Finish connecting this provider instance."),
            steps,
            cx,
        );
        let account_description = if signed_in {
            instance
                .as_ref()
                .and_then(|instance| instance.auth.email.clone())
                .filter(|email| !email.is_empty())
                .map(|email| format!("Signed in as {email}."))
                .unwrap_or_else(|| tr("Signed in."))
        } else if active {
            match state.as_ref().map(|state| state.phase.as_str()) {
                Some("starting") => "Starting sign-in...".to_owned(),
                Some("verifying") => "Checking your account...".to_owned(),
                _ => match state.as_ref().and_then(|state| state.interaction.as_ref()) {
                    Some(AuthInteraction::Terminal { .. }) => {
                        tr("Complete sign-in in the terminal below.")
                    }
                    Some(AuthInteraction::Credentials { .. }) => {
                        tr("Enter your credentials below.")
                    }
                    _ => tr("Finish signing in in your browser."),
                },
            }
        } else if state.is_none() {
            "Discovering sign-in methods...".to_owned()
        } else if methods.is_empty() && !can_default_sign_in {
            tr("No in-app sign-in advertised. Follow the provider's docs to finish setup.")
        } else {
            "Sign in on this environment.".to_owned()
        };
        let mut body = v_flex().gap_3().child(row(
            tr("Account"),
            account_description,
            None,
            div().into_any_element(),
            self.wide,
            cx,
        ));
        if state.is_none() && auth.error.is_none() {
            body = body.child(
                h_flex()
                    .gap_2()
                    .child(spinner(14., Tokens::of(cx).muted_foreground))
                    .child(
                        div()
                            .text_sm()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(tr("Discovering sign-in methods…")),
                    ),
            );
        }
        if !active && !methods.is_empty() && !signed_in {
            let mut choices = h_flex().flex_wrap().gap_2();
            if methods.len() == 1 {
                let method = methods[0].id.clone();
                choices = choices.child(
                    button("provider-auth-start", Variant::Outline, true, cx)
                        .child(
                            if state.as_ref().is_some_and(|state| {
                                matches!(state.phase.as_str(), "failed" | "cancelled")
                            }) {
                                "Retry sign-in"
                            } else {
                                "Sign in"
                            },
                        )
                        .debug_selector(|| "provider-auth-start".to_owned())
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.start_auth_method(Some(method.clone()), cx)
                                });
                            }
                        }),
                );
            } else {
                for (index, method) in methods.iter().enumerate() {
                    let method_id = method.id.clone();
                    let mut label = method.name.clone();
                    if let Some(email) = method.account_email.as_deref() {
                        label = format!("{label} ({email})");
                    }
                    choices = choices.child(
                        button(
                            SharedString::from(format!("provider-auth-method-{index}")),
                            Variant::Outline,
                            true,
                            cx,
                        )
                        .child(label)
                        .debug_selector(move || format!("provider-auth-method-{index}"))
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.start_auth_method(Some(method_id.clone()), cx);
                                });
                            }
                        }),
                    );
                }
            }
            body = body.child(choices);
        }
        if can_default_sign_in {
            body = body.child(
                button("provider-auth-start-default", Variant::Outline, true, cx)
                    .child(tr("Sign in"))
                    .debug_selector(|| "provider-auth-start-default".to_owned())
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.start_auth_method(None, cx));
                        }
                    }),
            );
        }
        if let Some(url) = state.as_ref().and_then(AuthState::url) {
            let _ = url;
            body = body.child(
                h_flex()
                    .gap_2()
                    .child(
                        button("provider-auth-open", Variant::Outline, true, cx)
                            .child(tr("Open browser"))
                            .debug_selector(|| "provider-auth-open".to_owned())
                            .on_click(cx.listener(|this, _, _, cx| this.open_auth_url(false, cx))),
                    )
                    .child(
                        button("provider-auth-copy", Variant::GhostMuted, true, cx)
                            .child(tr("Copy sign-in link"))
                            .debug_selector(|| "provider-auth-copy".to_owned())
                            .on_click(cx.listener(|this, _, _, cx| this.open_auth_url(true, cx))),
                    ),
            );
        }
        if let Some(AuthInteraction::DeviceCode { user_code, .. }) =
            state.as_ref().and_then(|state| state.interaction.as_ref())
        {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(format!("Enter code {user_code} in your browser.")),
            );
        }
        if let Some(AuthInteraction::Terminal { output, .. }) =
            state.as_ref().and_then(|state| state.interaction.as_ref())
        {
            body = body.child(
                div()
                    .id("provider-auth-terminal-output")
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .rounded(px(6.))
                    .bg(Tokens::of(cx).muted.opacity(0.2))
                    .p_2()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_xs()
                    .child(output.clone()),
            );
            if let Some(input) = auth.terminal.clone() {
                body = body.child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(field(&input, false, window, cx)))
                        .child(
                            button("provider-auth-terminal-send", Variant::Outline, true, cx)
                                .child(tr("Send"))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.submit_auth_terminal(cx)),
                                ),
                        ),
                );
            }
        }
        if let Some(AuthInteraction::Credentials { .. }) =
            state.as_ref().and_then(|state| state.interaction.as_ref())
        {
            let mut form = v_flex().gap_2();
            for (name, input) in &auth.credentials {
                let label = state
                    .as_ref()
                    .and_then(|state| state.interaction.as_ref())
                    .and_then(|interaction| match interaction {
                        AuthInteraction::Credentials { fields, .. } => fields
                            .iter()
                            .find(|field| &field.name == name)
                            .map(|field| field.label.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| name.clone());
                form = form.child(
                    v_flex()
                        .gap_1()
                        .child(div().text_xs().child(label))
                        .child(field(input, false, window, cx)),
                );
            }
            form = form.child(
                button("provider-auth-credentials", Variant::Outline, true, cx)
                    .child(tr("Connect"))
                    .on_click(cx.listener(|this, _, _, cx| this.submit_auth_credentials(cx))),
            );
            body = body.child(form);
        }
        if let Some(input) = auth.callback.clone() {
            body = body.child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(tr("If the final localhost page does not load, paste its full URL here.")),
                    )
                    .child(field(&input, false, window, cx))
                    .child(
                        button("provider-auth-callback", Variant::Outline, true, cx)
                            .child(tr("Continue"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.complete_auth_callback(cx)
                            })),
                    ),
            );
        }
        if active {
            body = body.child(
                button("provider-auth-cancel", Variant::GhostMuted, true, cx)
                    .child(tr("Cancel sign-in"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_auth(cx))),
            );
        }
        if let Some(error) = auth.error.clone() {
            body = body.child(problem(error, cx));
        }
        let body = div()
            .id("provider-auth-body")
            .debug_selector(|| "provider-auth-body".to_owned())
            .max_h(px(560.))
            .overflow_y_scroll()
            .child(body)
            .into_any_element();
        let mut leading = Vec::new();
        if let Some(url) = documentation {
            leading.push(
                button("provider-auth-docs", Variant::GhostMuted, true, cx)
                    .child(tr("Open docs"))
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .into_any_element(),
            );
        }
        let finish = button(
            "provider-auth-finish",
            if signed_in {
                Variant::Primary
            } else {
                Variant::Outline
            },
            !active,
            cx,
        )
        .child(if signed_in {
            tr("Done")
        } else {
            tr("Skip for now")
        })
        .debug_selector(|| "provider-auth-finish".to_owned())
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.close_add_dialog(cx));
            }
        })
        .into_any_element();
        let footer = wizard_footer(leading.into_iter().next(), vec![finish]);
        let dismiss = {
            let view = view.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    if this.dialog.as_ref().is_some_and(|dialog| {
                        !dialog.busy
                            && dialog.auth.as_ref().is_none_or(|auth| {
                                !auth.state.as_ref().is_some_and(AuthState::active)
                            })
                    }) {
                        this.close_add_dialog(cx);
                    }
                });
            })
        };
        wizard_popup_with_scroll_body("provider-add-auth", [header, body, footer], dismiss, cx)
    }

    pub(super) fn add_dialog_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ensure_add_ui(window, cx);
        let auth = self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.auth.is_some());
        if auth {
            Some(self.auth_dialog_view(window, cx))
        } else if self.dialog.is_some() {
            Some(self.wizard_dialog_view(window, cx))
        } else {
            None
        }
    }
}
