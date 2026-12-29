//! Scans and imports agent sessions on the selected environment. Closing discards local
//! state and leaves any request already sent to the server to settle.

use super::settings::tokens::Tokens;
use super::*;
use crate::connection::{Action, Call, new_project_id};
use crate::providers::Catalog;
use crate::settings_access::{AccessMutation, AccessMutationResult, PairingCredential};
use crate::settings_welcome::{self as welcome, Candidate, ImportSelection};
use crate::status::CallEvent;
use crate::welcome_setup::{self, Marks, Provider as OnboardingProvider, Step};
use gpui::{ClipboardItem, ElementId, FocusHandle, KeyBinding};
use gpui_component::input::InputState;
use std::collections::HashMap;

actions!(welcome, [CloseWelcome]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("escape", CloseWelcome, Some(CONTEXT))]
}

const CONTEXT: &str = "WelcomePage";
/// `sm:max-w-xl`.
const WIDTH: f32 = 576.;
const MOBILE_APP_URL: &str = "https://t3.codes/mobile";

/// What a token under the welcome range stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pending {
    Scan,
    Create { index: usize, project_id: String },
    Import { index: usize, project_id: String },
}

/// One candidate's import outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Pending,
    InProgress,
    Done { imported: u64, skipped: u64 },
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Loading,
    Ready,
    Importing,
    Done,
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Unavailable,
    NoRead,
    ReadOnly,
    ReadWrite,
}

/// What the selected environment's session lets this surface do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub is_primary: bool,
    pub providers_manage: bool,
    pub pairing_write: bool,
    pub pairing_scopes: Vec<String>,
    pub environment_url: String,
}

impl Access {
    fn scan_error(self) -> Option<&'static str> {
        match self {
            Self::Unavailable => Some("This environment is not connected."),
            Self::NoRead => Some("This connection cannot scan agent sessions."),
            Self::ReadOnly | Self::ReadWrite => None,
        }
    }
}

pub struct WelcomeView {
    actions: ActionSender,
    environment: String,
    access: Access,
    capabilities: Capabilities,
    label: String,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    open: bool,
    phase: Phase,
    candidates: Vec<Candidate>,
    selected: Vec<bool>,
    saved_selection: Option<ImportSelection>,
    outcomes: Vec<Outcome>,
    pending: HashMap<u64, Pending>,
    provider_catalogs: HashMap<String, (Vec<OnboardingProvider>, serde_json::Value)>,
    providers: Vec<OnboardingProvider>,
    provider_settings: serde_json::Value,
    provider_sessions: HashMap<String, ProviderSession>,
    provider_tokens: HashMap<u64, (String, ProviderToken)>,
    open_provider: Option<String>,
    setup_queue: Vec<String>,
    provider_inputs: HashMap<String, ProviderInputs>,
    phone_open: bool,
    phone_pending: Option<u64>,
    phone: Option<PhonePairing>,
    phone_error: Option<String>,
    cloud: crate::cloud::CloudState,
}

#[derive(Clone, Debug, Default)]
struct ProviderSession {
    auth: Option<crate::settings_providers::AuthState>,
    install: Option<crate::settings_providers::InstallState>,
    auth_stream: Option<u64>,
    install_stream: Option<u64>,
    pending: Option<u64>,
    pending_open_url: Option<String>,
    error: Option<String>,
    marks: Marks,
    method_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProviderToken {
    Enable,
    Refresh,
    AuthStream,
    InstallStream,
    AuthStart,
    AuthRespond,
    AuthComplete,
    AuthCancel,
    InstallStart,
    InstallCancel,
}

#[derive(Clone, Debug, Default)]
struct ProviderInputs {
    key: String,
    credentials: Vec<(String, Entity<InputState>)>,
    callback: Option<Entity<InputState>>,
}

#[derive(Clone, PartialEq, Eq)]
struct PhonePairing {
    value: String,
    is_url: bool,
    expires_at: String,
}

impl std::fmt::Debug for PhonePairing {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PhonePairing")
            .field("value", &"<redacted>")
            .field("is_url", &self.is_url)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl WelcomeView {
    pub fn new(actions: ActionSender, cx: &mut Context<Self>) -> Self {
        let mut cloud_changes = crate::cloud::service().subscribe();
        if !cfg!(test) {
            cx.spawn(async move |this, cx| {
                while cloud_changes.changed().await.is_ok() {
                    let state = cloud_changes.borrow().clone();
                    if this
                        .update(cx, |this, cx| {
                            this.cloud = state;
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
            environment: String::new(),
            access: Access::Unavailable,
            capabilities: Capabilities::default(),
            label: String::new(),
            focus: cx.focus_handle(),
            previous_focus: None,
            open: false,
            phase: Phase::Loading,
            candidates: Vec::new(),
            selected: Vec::new(),
            saved_selection: None,
            outcomes: Vec::new(),
            pending: HashMap::new(),
            provider_catalogs: HashMap::new(),
            providers: Vec::new(),
            provider_settings: serde_json::Value::Null,
            provider_sessions: HashMap::new(),
            provider_tokens: HashMap::new(),
            open_provider: None,
            setup_queue: Vec::new(),
            provider_inputs: HashMap::new(),
            phone_open: false,
            phone_pending: None,
            phone: None,
            phone_error: None,
            cloud: crate::cloud::CloudState::default(),
        }
    }

    /// The selected environment's provider snapshot. Kept per environment so a late reply for
    /// another machine cannot replace the rows this surface is showing.
    pub fn set_provider_catalog(
        &mut self,
        environment: &str,
        catalog: &Catalog,
        cx: &mut Context<Self>,
    ) {
        let settings = catalog.secrets().settings.clone();
        let providers = catalog
            .instance_rows()
            .iter()
            .map(|instance| OnboardingProvider::from_instance(instance, &settings))
            .collect();
        self.provider_catalogs
            .insert(environment.to_owned(), (providers, settings));
        if self.environment == environment {
            self.sync_providers(cx);
        }
    }

    fn sync_providers(&mut self, cx: &mut Context<Self>) {
        let (providers, settings) = self
            .provider_catalogs
            .get(&self.environment)
            .cloned()
            .unwrap_or_default();
        self.providers = providers;
        self.provider_settings = settings;
        cx.notify();
    }

    pub fn set_capabilities(&mut self, capabilities: Capabilities, cx: &mut Context<Self>) {
        if self.capabilities != capabilities {
            if self.capabilities.providers_manage && !capabilities.providers_manage {
                self.clear_provider_setup();
            }
            self.capabilities = capabilities;
            cx.notify();
        }
    }

    pub(super) fn open(
        &mut self,
        environment: &str,
        label: &str,
        access: Access,
        capabilities: Capabilities,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open {
            return;
        }
        self.environment = environment.to_owned();
        self.access = access;
        self.capabilities = capabilities;
        self.label = label.to_owned();
        self.saved_selection = welcome::load_selection(environment);
        self.sync_providers(cx);
        self.open = true;
        self.previous_focus = window.focused(cx);
        window.focus(&self.focus, cx);
        self.retry(cx);
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.reset_results();
        self.phase = Phase::Loading;
        self.clear_provider_setup();
        self.phone_open = false;
        self.phone_pending = None;
        self.phone = None;
        self.phone_error = None;
        if let Some(previous) = self.previous_focus.take() {
            window.focus(&previous, cx);
        }
        cx.notify();
    }

    fn clear_provider_setup(&mut self) {
        if let Some(sender) = self.sender() {
            for session in self.provider_sessions.values() {
                for token in [session.auth_stream, session.install_stream]
                    .into_iter()
                    .flatten()
                {
                    let _ = sender.try_send(Action::EndCall { token });
                }
            }
        }
        self.provider_sessions.clear();
        self.provider_tokens.clear();
        self.provider_inputs.clear();
        self.open_provider = None;
        self.setup_queue.clear();
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn target(&self) -> Option<&str> {
        (self.open && !self.environment.is_empty()).then_some(self.environment.as_str())
    }

    pub(super) fn invalidate_primary(&mut self, cx: &mut Context<Self>) {
        if self.target() == Some("primary") {
            self.clear_provider_setup();
            self.environment.clear();
            self.access = Access::Unavailable;
            self.reset_results();
            self.phase = Phase::Error(
                "The attached environment changed. Reopen Welcome to continue.".to_owned(),
            );
            cx.notify();
        }
    }

    pub(super) fn set_access(&mut self, access: Access, cx: &mut Context<Self>) {
        if self.access == access {
            return;
        }
        self.access = access;
        if let Some(message) = access.scan_error() {
            self.reset_results();
            self.phase = Phase::Error(message.to_owned());
        } else if self.phase == Phase::Importing && access != Access::ReadWrite {
            self.pending.clear();
            self.phase =
                Phase::Error("This connection can no longer import agent sessions.".to_owned());
        }
        cx.notify();
    }

    /// The sender for the environment the calls go to.
    fn sender(&self) -> Option<ActionSender> {
        if self.environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(&self.environment)
        }
    }

    fn send(
        &mut self,
        call: Call,
        payload: serde_json::Value,
        pending: Pending,
        cx: &mut Context<Self>,
    ) {
        let token = welcome::next_token();
        let Some(sender) = self.sender() else {
            self.pending.clear();
            self.phase = Phase::Error(
                "This environment is not connected. Reconnect, then open Welcome again.".to_owned(),
            );
            cx.notify();
            return;
        };
        if sender
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .is_err()
        {
            self.pending.clear();
            self.phase = Phase::Error(
                "This environment is not connected. Reconnect, then open Welcome again.".to_owned(),
            );
            cx.notify();
            return;
        }
        self.pending.insert(token, pending);
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if self.provider_tokens.contains_key(&token) {
            self.on_provider_token(token, event, cx);
            return;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        self.settle(pending, event, cx);
    }

    fn settle(&mut self, pending: Pending, event: CallEvent, cx: &mut Context<Self>) {
        let is_import = matches!(&pending, Pending::Import { .. });
        match pending {
            Pending::Scan => match event {
                CallEvent::Done(value) => match welcome::decode_scan(&value) {
                    Ok(candidates) => {
                        self.candidates = candidates;
                        self.selected = welcome::selected_flags(
                            &self.environment,
                            &self.candidates,
                            self.saved_selection.as_ref(),
                            welcome::now_ms(),
                        );
                        self.outcomes = vec![Outcome::Pending; self.candidates.len()];
                        self.phase = Phase::Ready;
                    }
                    Err(message) => self.phase = Phase::Error(message),
                },
                CallEvent::Failed(message) => self.phase = Phase::Error(message),
                CallEvent::Progress(_) => {}
            },
            Pending::Create { index, project_id } => match event {
                CallEvent::Done(_value) => {
                    self.candidates[index].project_id = Some(project_id.clone());
                    self.outcomes[index] = Outcome::InProgress;
                    let path = self.candidates[index].path.clone();
                    self.send(
                        Call::AgentSessionsImport,
                        welcome::import_payload(&project_id, &path),
                        Pending::Import { index, project_id },
                        cx,
                    );
                }
                CallEvent::Failed(message) => {
                    self.outcomes[index] = Outcome::Failed(message);
                    self.start_next(cx);
                }
                CallEvent::Progress(_) => {}
            },
            Pending::Import { index, .. } => match event {
                CallEvent::Done(value) => match welcome::decode_import(&value) {
                    Ok((imported, skipped)) => {
                        self.outcomes[index] = Outcome::Done { imported, skipped };
                    }
                    Err(message) => self.outcomes[index] = Outcome::Failed(message),
                },
                CallEvent::Failed(message) => {
                    self.outcomes[index] = Outcome::Failed(message);
                }
                CallEvent::Progress(_) => {
                    cx.notify();
                    return;
                }
            },
        }
        if is_import {
            self.start_next(cx);
        }
        cx.notify();
    }

    /// Kicks the first selected candidate whose import is still pending.
    fn start_next(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self
            .selected
            .iter()
            .enumerate()
            .find_map(|(index, &selected)| {
                (selected && self.outcomes[index] == Outcome::Pending).then_some(index)
            })
        else {
            self.finish(cx);
            return;
        };
        self.outcomes[index] = Outcome::InProgress;
        if let Some(project_id) = self.candidates[index].project_id.clone() {
            let path = self.candidates[index].path.clone();
            self.send(
                Call::AgentSessionsImport,
                welcome::import_payload(&project_id, &path),
                Pending::Import { index, project_id },
                cx,
            );
            return;
        }
        let project_id = new_project_id();
        let command_id = format!("onboarding:project:create:{project_id}");
        let title = self.candidates[index].title.clone();
        let path = self.candidates[index].path.clone();
        self.send(
            Call::ProjectsMutate,
            welcome::create_project_payload(&project_id, &command_id, &title, &path),
            Pending::Create { index, project_id },
            cx,
        );
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.phase = Phase::Done;
        cx.notify();
    }

    pub fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.phase != Phase::Ready {
            return;
        }
        if let Some(selected) = self.selected.get_mut(index) {
            *selected = !*selected;
            self.remember_selection();
            cx.notify();
        }
    }

    pub fn toggle_all(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Ready {
            return;
        }
        let checked = !self.selected.iter().any(|&selected| selected);
        let selection = welcome::toggled_selection(
            &self.environment,
            &self.candidates,
            checked,
            welcome::now_ms(),
        );
        self.selected = welcome::selected_flags(
            &self.environment,
            &self.candidates,
            Some(&selection),
            welcome::now_ms(),
        );
        self.saved_selection = Some(selection);
        self.remember_saved_selection();
        cx.notify();
    }

    fn remember_selection(&mut self) {
        let selection = ImportSelection {
            known_keys: self
                .candidates
                .iter()
                .map(|candidate| welcome::selection_key(&self.environment, &candidate.path))
                .collect(),
            keys: self
                .candidates
                .iter()
                .zip(&self.selected)
                .filter(|(_, selected)| **selected)
                .map(|(candidate, _)| welcome::selection_key(&self.environment, &candidate.path))
                .collect(),
            opted_out: false,
        };
        self.saved_selection = Some(selection);
        self.remember_saved_selection();
    }

    fn remember_saved_selection(&self) {
        if let Some(selection) = self.saved_selection.as_ref() {
            welcome::save_selection(&self.environment, selection);
        }
    }

    fn provider(&self, id: &str) -> Option<&OnboardingProvider> {
        self.providers.iter().find(|provider| provider.id == id)
    }

    fn session(&self, id: &str) -> Option<&ProviderSession> {
        self.provider_sessions.get(id)
    }

    fn send_provider(
        &mut self,
        id: &str,
        kind: ProviderToken,
        call: Call,
        payload: serde_json::Value,
    ) -> Option<u64> {
        if !self.capabilities.providers_manage {
            return None;
        }
        let token = welcome::next_token();
        let sender = self.sender()?;
        sender
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .ok()?;
        self.provider_tokens.insert(token, (id.to_owned(), kind));
        Some(token)
    }

    fn ensure_auth_stream(&mut self, id: &str) {
        if !self.capabilities.providers_manage {
            return;
        }
        if self
            .session(id)
            .is_some_and(|session| session.auth_stream.is_some())
        {
            return;
        }
        let token = self.send_provider(
            id,
            ProviderToken::AuthStream,
            Call::ProviderAuthSubscribe,
            welcome_setup::auth_subscribe_payload(id),
        );
        let session = self.provider_sessions.entry(id.to_owned()).or_default();
        session.auth_stream = token;
        if token.is_none() {
            session.error = Some("This environment is not connected.".to_owned());
        }
    }

    fn ensure_install_stream(&mut self, id: &str) {
        if !self.capabilities.providers_manage {
            return;
        }
        if self
            .session(id)
            .is_some_and(|session| session.install_stream.is_some())
        {
            return;
        }
        let token = self.send_provider(
            id,
            ProviderToken::InstallStream,
            Call::ProviderInstallSubscribe,
            welcome_setup::install_start_payload(id),
        );
        let session = self.provider_sessions.entry(id.to_owned()).or_default();
        session.install_stream = token;
        if token.is_none() {
            session.error = Some("This environment is not connected.".to_owned());
        }
    }

    fn start_auth(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.capabilities.providers_manage {
            return;
        }
        let Some(session) = self.provider_sessions.get(id) else {
            return;
        };
        if session.pending.is_some() || session.auth.as_ref().is_some_and(|auth| auth.active()) {
            return;
        }
        let method_id = session.method_id.clone();
        let payload = welcome_setup::auth_start_payload(id, Some(&method_id));
        let token = self.send_provider(
            id,
            ProviderToken::AuthStart,
            Call::ProviderAuthStart,
            payload,
        );
        let session = self.provider_sessions.entry(id.to_owned()).or_default();
        session.pending = token;
        if token.is_none() {
            session.error = Some("This environment is not connected.".to_owned());
        }
        cx.notify();
    }

    fn start_install(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.capabilities.providers_manage {
            return;
        }
        let Some(session) = self.provider_sessions.get(id) else {
            return;
        };
        if session.pending.is_some()
            || session
                .install
                .as_ref()
                .is_some_and(welcome_setup::install_running)
        {
            return;
        }
        let token = self.send_provider(
            id,
            ProviderToken::InstallStart,
            Call::ProviderInstallStart,
            welcome_setup::install_start_payload(id),
        );
        let session = self.provider_sessions.entry(id.to_owned()).or_default();
        session.pending = token;
        if token.is_none() {
            session.error = Some("This environment is not connected.".to_owned());
        }
        cx.notify();
    }

    fn continue_provider(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.capabilities.providers_manage {
            return;
        }
        let Some(provider) = self.provider(id).cloned() else {
            return;
        };
        match provider.phase() {
            welcome_setup::Phase::TurnOn => self.start_provider(id, cx),
            welcome_setup::Phase::Install => {
                self.ensure_install_stream(id);
                self.start_install(id, cx);
            }
            welcome_setup::Phase::SignIn => {
                self.ensure_auth_stream(id);
                self.start_auth(id, cx);
            }
            welcome_setup::Phase::Wait
            | welcome_setup::Phase::TerminalInstall
            | welcome_setup::Phase::TerminalSignIn
            | welcome_setup::Phase::Done => {}
        }
    }

    pub fn set_up_provider(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.capabilities.providers_manage {
            return;
        }
        self.open_provider = Some(id.to_owned());
        self.start_provider(id, cx);
        cx.notify();
    }

    fn start_provider(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(provider) = self.provider(id).cloned() else {
            return;
        };
        if let Some(session) = self.provider_sessions.get_mut(id) {
            session.error = None;
        }
        if provider.phase() == welcome_setup::Phase::TurnOn {
            let payload = welcome_setup::set_up_payload(
                &self.provider_settings,
                &provider.id,
                &provider.driver,
            );
            let token =
                self.send_provider(id, ProviderToken::Enable, Call::UpdateSettings, payload);
            let session = self.provider_sessions.entry(id.to_owned()).or_default();
            session.pending = token;
            if token.is_none() {
                session.error = Some("This environment is not connected.".to_owned());
            }
            cx.notify();
            return;
        }
        self.continue_provider(id, cx);
    }

    pub fn set_up_all(&mut self, cx: &mut Context<Self>) {
        if !self.capabilities.providers_manage {
            return;
        }
        self.setup_queue = self
            .providers
            .iter()
            .filter(|provider| {
                provider.guided()
                    && matches!(
                        provider.phase(),
                        welcome_setup::Phase::TurnOn
                            | welcome_setup::Phase::Install
                            | welcome_setup::Phase::SignIn
                    )
            })
            .map(|provider| provider.id.clone())
            .collect();
        if let Some(first) = self.setup_queue.first().cloned() {
            self.open_provider = Some(first.clone());
            self.start_provider(&first, cx);
        }
        cx.notify();
    }

    fn provider_finished(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self
            .provider(id)
            .is_some_and(|provider| provider.phase() == welcome_setup::Phase::Done)
        {
            return;
        }
        self.setup_queue.retain(|queued| queued != id);
        if let Some(next) = self.setup_queue.first().cloned() {
            self.open_provider = Some(next.clone());
            self.start_provider(&next, cx);
        }
    }

    pub fn open_provider_auth(&mut self, id: &str, url: String, cx: &mut Context<Self>) {
        let Some(session) = self.provider_sessions.get(id) else {
            return;
        };
        if session.pending.is_some() {
            return;
        }
        let consent = session.auth.as_ref().is_some_and(|state| {
            matches!(
                state.interaction,
                Some(crate::settings_providers::AuthInteraction::Browser {
                    requires_consent: true,
                    ..
                })
            )
        });
        if !consent {
            if let Some(session) = self.provider_sessions.get_mut(id) {
                session.marks.opened = true;
            }
            cx.open_url(&url);
            cx.notify();
            return;
        }
        let Some(state) = session.auth.as_ref() else {
            return;
        };
        let (Some(flow_id), Some(interaction)) = (&state.flow_id, state.interaction.as_ref())
        else {
            return;
        };
        let payload = welcome_setup::auth_accept_payload(id, flow_id, interaction.id());
        let token = self.send_provider(
            id,
            ProviderToken::AuthRespond,
            Call::ProviderAuthRespond,
            payload,
        );
        let session = self.provider_sessions.entry(id.to_owned()).or_default();
        session.pending = token;
        session.pending_open_url = Some(url);
        if token.is_none() {
            session.error = Some("This environment is not connected.".to_owned());
        }
        cx.notify();
    }

    pub fn copy_auth_code(&mut self, id: &str, code: String, cx: &mut Context<Self>) {
        if !self.capabilities.providers_manage {
            return;
        }
        let Some(session) = self.provider_sessions.get_mut(id) else {
            return;
        };
        session.marks.copied = true;
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(code),
        );
        cx.notify();
    }

    pub fn submit_callback(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(session) = self.provider_sessions.get(id) else {
            return;
        };
        let Some(flow_id) = session.auth.as_ref().and_then(|auth| auth.flow_id.clone()) else {
            return;
        };
        let Some(callback) = self
            .provider_inputs
            .get(id)
            .and_then(|inputs| inputs.callback.as_ref())
            .map(|input| input.read(cx).value().trim().to_owned())
            .filter(|value| !value.is_empty())
        else {
            return;
        };
        let payload = welcome_setup::auth_complete_payload(id, &flow_id, &callback);
        let token = self.send_provider(
            id,
            ProviderToken::AuthComplete,
            Call::ProviderAuthComplete,
            payload,
        );
        let session = self.provider_sessions.entry(id.to_owned()).or_default();
        session.pending = token;
        if token.is_none() {
            session.error = Some("This environment is not connected.".to_owned());
        }
        cx.notify();
    }

    pub fn submit_credentials(
        &mut self,
        id: &str,
        interaction_id: &str,
        fields: &[crate::settings_providers::AuthCredentialField],
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.provider_sessions.get(id) else {
            return;
        };
        let Some(flow_id) = session.auth.as_ref().and_then(|auth| auth.flow_id.clone()) else {
            return;
        };
        let Some(inputs) = self.provider_inputs.get(id) else {
            return;
        };
        let mut values = serde_json::Map::new();
        for field in fields {
            let value = inputs
                .credentials
                .iter()
                .find(|(name, _)| name == &field.name)
                .map(|(_, input)| input.read(cx).value().to_string())
                .unwrap_or_default();
            values.insert(field.name.clone(), serde_json::json!(value));
        }
        let payload =
            welcome_setup::auth_credentials_payload(id, &flow_id, interaction_id, &values);
        let token = self.send_provider(
            id,
            ProviderToken::AuthRespond,
            Call::ProviderAuthRespond,
            payload,
        );
        let session = self.provider_sessions.entry(id.to_owned()).or_default();
        session.pending = token;
        if token.is_none() {
            session.error = Some("This environment is not connected.".to_owned());
        }
        cx.notify();
    }

    pub fn cancel_provider_auth(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(flow_id) = self
            .provider_sessions
            .get(id)
            .and_then(|session| session.auth.as_ref())
            .and_then(|auth| auth.flow_id.clone())
        else {
            return;
        };
        let token = self.send_provider(
            id,
            ProviderToken::AuthCancel,
            Call::ProviderAuthCancel,
            welcome_setup::auth_cancel_payload(id, &flow_id),
        );
        let session = self.provider_sessions.entry(id.to_owned()).or_default();
        session.pending = token;
        cx.notify();
    }

    fn refresh_provider(&mut self, id: &str, cx: &mut Context<Self>) {
        let token = self.send_provider(
            id,
            ProviderToken::Refresh,
            Call::RefreshProviders,
            serde_json::json!({}),
        );
        if let Some(token) = token {
            self.provider_sessions
                .entry(id.to_owned())
                .or_default()
                .pending = Some(token);
        }
        cx.notify();
    }

    fn on_provider_token(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some((id, kind)) = self.provider_tokens.get(&token).cloned() else {
            return;
        };
        let stream = matches!(
            kind,
            ProviderToken::AuthStream | ProviderToken::InstallStream
        );
        if !stream {
            if matches!(event, CallEvent::Progress(_)) {
                return;
            }
            self.provider_tokens.remove(&token);
        }
        match kind {
            ProviderToken::AuthStream => match event {
                CallEvent::Progress(value) => {
                    if let Ok(state) =
                        serde_json::from_value::<crate::settings_providers::AuthState>(value)
                    {
                        let succeeded = state.phase == "succeeded";
                        if let Some(session) = self.provider_sessions.get_mut(&id) {
                            session.auth = Some(state);
                            session.error = None;
                        }
                        if succeeded {
                            if let Some(provider) =
                                self.providers.iter_mut().find(|provider| provider.id == id)
                            {
                                provider.auth_status = "authenticated".to_owned();
                                provider.status = "ready".to_owned();
                            }
                            self.provider_finished(&id, cx);
                        }
                        cx.notify();
                    }
                }
                CallEvent::Done(_) => {
                    if let Some(session) = self.provider_sessions.get_mut(&id) {
                        session.auth_stream = None;
                    }
                    self.provider_tokens.remove(&token);
                }
                CallEvent::Failed(message) => {
                    if let Some(session) = self.provider_sessions.get_mut(&id) {
                        session.auth_stream = None;
                        session.error = Some(message);
                    }
                    self.provider_tokens.remove(&token);
                    cx.notify();
                }
            },
            ProviderToken::InstallStream => match event {
                CallEvent::Progress(value) => {
                    if let Ok(state) =
                        serde_json::from_value::<crate::settings_providers::InstallState>(value)
                    {
                        let succeeded = state.operation_id.is_some()
                            && welcome_setup::install_succeeded(&state);
                        if let Some(session) = self.provider_sessions.get_mut(&id) {
                            session.install = Some(state);
                            session.error = None;
                        }
                        if succeeded {
                            if let Some(provider) =
                                self.providers.iter_mut().find(|provider| provider.id == id)
                            {
                                provider.installed = true;
                            }
                            self.continue_provider(&id, cx);
                        }
                        cx.notify();
                    }
                }
                CallEvent::Done(_) => {
                    if let Some(session) = self.provider_sessions.get_mut(&id) {
                        session.install_stream = None;
                    }
                    self.provider_tokens.remove(&token);
                }
                CallEvent::Failed(message) => {
                    if let Some(session) = self.provider_sessions.get_mut(&id) {
                        session.install_stream = None;
                        session.error = Some(message);
                    }
                    self.provider_tokens.remove(&token);
                    cx.notify();
                }
            },
            ProviderToken::Enable => {
                if let Some(session) = self.provider_sessions.get_mut(&id) {
                    session.pending = None;
                }
                match event {
                    CallEvent::Done(_) => {
                        if let Some(provider) =
                            self.providers.iter_mut().find(|provider| provider.id == id)
                        {
                            provider.enabled = true;
                            provider.status = "warning".to_owned();
                            provider.managed_codex = false;
                        }
                        self.continue_provider(&id, cx);
                    }
                    CallEvent::Failed(message) => {
                        if let Some(session) = self.provider_sessions.get_mut(&id) {
                            session.error = Some(message);
                        }
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            ProviderToken::Refresh => {
                if let Some(session) = self.provider_sessions.get_mut(&id) {
                    session.pending = None;
                }
                if let CallEvent::Done(value) = &event
                    && let Some(providers) = value.get("providers")
                    && let Ok(rows) = crate::providers::instance_rows_from_snapshot(
                        providers,
                        &self.provider_settings,
                    )
                {
                    self.providers = rows
                        .iter()
                        .map(|row| OnboardingProvider::from_instance(row, &self.provider_settings))
                        .collect();
                }
                if let CallEvent::Failed(message) = event {
                    if let Some(session) = self.provider_sessions.get_mut(&id) {
                        session.error = Some(message);
                    }
                }
                self.continue_provider(&id, cx);
            }
            ProviderToken::AuthStart
            | ProviderToken::AuthRespond
            | ProviderToken::AuthComplete
            | ProviderToken::AuthCancel => {
                if let Some(session) = self.provider_sessions.get_mut(&id) {
                    session.pending = None;
                }
                match event {
                    CallEvent::Done(value) => {
                        if let Ok(state) =
                            serde_json::from_value::<crate::settings_providers::AuthState>(value)
                        {
                            let succeeded = state.phase == "succeeded";
                            if let Some(session) = self.provider_sessions.get_mut(&id) {
                                session.auth = Some(state);
                                session.error = None;
                            }
                            if succeeded {
                                if let Some(provider) =
                                    self.providers.iter_mut().find(|provider| provider.id == id)
                                {
                                    provider.auth_status = "authenticated".to_owned();
                                    provider.status = "ready".to_owned();
                                }
                                self.provider_finished(&id, cx);
                            }
                        }
                        if kind == ProviderToken::AuthComplete
                            && let Some(inputs) = self.provider_inputs.get_mut(&id)
                        {
                            inputs.callback = None;
                        }
                        if let Some(url) = self
                            .provider_sessions
                            .get_mut(&id)
                            .and_then(|session| session.pending_open_url.take())
                        {
                            cx.open_url(&url);
                        }
                    }
                    CallEvent::Failed(message) => {
                        if let Some(session) = self.provider_sessions.get_mut(&id) {
                            session.error = Some(message);
                            session.pending_open_url = None;
                        }
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            ProviderToken::InstallStart | ProviderToken::InstallCancel => {
                if let Some(session) = self.provider_sessions.get_mut(&id) {
                    session.pending = None;
                }
                match event {
                    CallEvent::Done(value) => {
                        if let Ok(state) =
                            serde_json::from_value::<crate::settings_providers::InstallState>(value)
                        {
                            let succeeded = state.operation_id.is_some()
                                && welcome_setup::install_succeeded(&state);
                            if let Some(session) = self.provider_sessions.get_mut(&id) {
                                session.install = Some(state);
                                session.error = None;
                            }
                            if succeeded {
                                if let Some(provider) =
                                    self.providers.iter_mut().find(|provider| provider.id == id)
                                {
                                    provider.installed = true;
                                }
                                self.continue_provider(&id, cx);
                            }
                        }
                    }
                    CallEvent::Failed(message) => {
                        if let Some(session) = self.provider_sessions.get_mut(&id) {
                            session.error = Some(message);
                        }
                    }
                    CallEvent::Progress(_) => {}
                }
            }
        }
        cx.notify();
    }

    fn phone_available(&self) -> bool {
        self.capabilities.is_primary && (self.cloud.signed_in || self.capabilities.pairing_write)
    }

    pub fn toggle_phone(&mut self, cx: &mut Context<Self>) {
        self.phone_open = !self.phone_open;
        cx.notify();
    }

    pub fn create_phone_pairing(&mut self, cx: &mut Context<Self>) {
        if self.phone_pending.is_some() || !self.capabilities.pairing_write {
            return;
        }
        if self.capabilities.pairing_scopes.is_empty() {
            self.phone_error =
                Some("This connection cannot create a phone pairing link.".to_owned());
            cx.notify();
            return;
        }
        let token = welcome::next_token();
        let Some(sender) = self.sender() else {
            self.phone_error = Some("This environment is not connected.".to_owned());
            cx.notify();
            return;
        };
        let mutation = AccessMutation::CreatePairing {
            label: Some("Phone".to_owned()),
            scopes: self.capabilities.pairing_scopes.clone(),
        };
        if sender
            .try_send(Action::AccessMutation { token, mutation })
            .is_err()
        {
            self.phone_error = Some("This environment is not connected.".to_owned());
            cx.notify();
            return;
        }
        self.phone_pending = Some(token);
        self.phone_error = None;
        cx.notify();
    }

    /// The HTTP reply for a pairing mutation. A reply for another token or environment is not
    /// ours, and the credential is only shown, never redeemed.
    pub fn on_access_mutation(
        &mut self,
        token: u64,
        result: Result<AccessMutationResult, String>,
        cx: &mut Context<Self>,
    ) {
        if self.phone_pending != Some(token) {
            return;
        }
        self.phone_pending = None;
        match result {
            Ok(AccessMutationResult::PairingCreated(credential)) => {
                let PairingCredential {
                    credential,
                    expires_at,
                    ..
                } = credential;
                let shared = crate::settings_access::shareable_pairing_url(
                    &self.capabilities.environment_url,
                    &credential,
                );
                self.phone = Some(PhonePairing {
                    value: shared.clone().unwrap_or_else(|| credential.clone()),
                    is_url: shared.is_some(),
                    expires_at,
                });
                self.phone_error = None;
            }
            Ok(_) => {}
            Err(message) => self.phone_error = Some(message),
        }
        cx.notify();
    }

    pub fn copy_phone_pairing(&mut self, cx: &mut Context<Self>) {
        if let Some(phone) = self.phone.as_ref() {
            cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                ClipboardItem::new_string(phone.value.clone()),
            );
        }
        cx.notify();
    }

    pub fn import(&mut self, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        self.outcomes = vec![Outcome::Pending; self.candidates.len()];
        self.phase = Phase::Importing;
        self.start_next(cx);
        cx.notify();
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.reset_results();
        if let Some(message) = self.access.scan_error() {
            self.phase = Phase::Error(message.to_owned());
            cx.notify();
            return;
        }
        self.phase = Phase::Loading;
        self.send(
            Call::AgentSessionsScan,
            welcome::scan_payload(),
            Pending::Scan,
            cx,
        );
    }

    fn reset_results(&mut self) {
        self.candidates = Vec::new();
        self.selected = Vec::new();
        self.outcomes = Vec::new();
        self.pending.clear();
    }

    fn total_imported(&self) -> u64 {
        self.outcomes
            .iter()
            .map(|outcome| match outcome {
                Outcome::Done { imported, .. } => *imported,
                _ => 0,
            })
            .sum()
    }

    fn total_skipped(&self) -> u64 {
        self.outcomes
            .iter()
            .map(|outcome| match outcome {
                Outcome::Done { skipped, .. } => *skipped,
                _ => 0,
            })
            .sum()
    }

    fn failure_count(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Outcome::Failed(_)))
            .count()
    }

    fn can_import(&self) -> bool {
        self.access == Access::ReadWrite
            && self.phase == Phase::Ready
            && self.selected.iter().any(|&selected| selected)
    }

    fn summary_text(&self) -> String {
        let failure_count = self.failure_count();
        let mut text = format!(
            "Imported {} threads, {} skipped",
            self.total_imported(),
            self.total_skipped(),
        );
        if failure_count > 0 {
            text.push_str(&format!(" ({failure_count} failed)"));
        }
        text
    }

    fn ensure_provider_inputs(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.provider_sessions.get(id) else {
            return;
        };
        let auth = session.auth.as_ref();
        let key = match auth.and_then(|auth| auth.interaction.as_ref()) {
            Some(crate::settings_providers::AuthInteraction::Browser { id, .. }) => {
                format!("browser:{id}")
            }
            Some(crate::settings_providers::AuthInteraction::DeviceCode { id, .. }) => {
                format!("device:{id}")
            }
            Some(crate::settings_providers::AuthInteraction::Terminal { id, .. }) => {
                format!("terminal:{id}")
            }
            Some(crate::settings_providers::AuthInteraction::Credentials { id, .. }) => {
                format!("credentials:{id}")
            }
            None => String::new(),
        };
        if self
            .provider_inputs
            .get(id)
            .is_some_and(|inputs| inputs.key == key)
        {
            return;
        }
        let mut inputs = ProviderInputs {
            key,
            ..Default::default()
        };
        if let Some(crate::settings_providers::AuthInteraction::Credentials { fields, .. }) =
            auth.and_then(|auth| auth.interaction.as_ref())
        {
            for field in fields {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(&field.label));
                if field.secret {
                    input.update(cx, |state, cx| state.set_masked(true, window, cx));
                }
                inputs.credentials.push((field.name.clone(), input));
            }
        } else if let Some(auth) = auth {
            let accepts_callback = auth.url().is_some()
                && match auth.interaction.as_ref() {
                    Some(crate::settings_providers::AuthInteraction::Browser {
                        accepts_callback,
                        ..
                    }) => *accepts_callback == Some(true),
                    None => true,
                    _ => false,
                };
            if accepts_callback {
                inputs.callback = Some(cx.new(|cx| {
                    InputState::new(window, cx).placeholder("Paste the code or callback URL")
                }));
            }
        }
        self.provider_inputs.insert(id.to_owned(), inputs);
    }

    fn provider_row(
        &mut self,
        provider: &OnboardingProvider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Tokens::of(cx);
        let phase = provider.phase();
        let session = self.session(&provider.id).cloned().unwrap_or_default();
        let open = self.open_provider.as_deref() == Some(provider.id.as_str());
        let status = match phase {
            welcome_setup::Phase::Done if provider.broken => "Update".to_owned(),
            welcome_setup::Phase::Done if provider.status == "ready" => "Ready".to_owned(),
            welcome_setup::Phase::Done => "Done".to_owned(),
            welcome_setup::Phase::TurnOn => "Off".to_owned(),
            welcome_setup::Phase::Wait => "Checking…".to_owned(),
            welcome_setup::Phase::Install => "Not installed".to_owned(),
            welcome_setup::Phase::TerminalInstall => "Install in a terminal".to_owned(),
            welcome_setup::Phase::SignIn | welcome_setup::Phase::TerminalSignIn => {
                "Sign in".to_owned()
            }
        };
        let id = provider.id.clone();
        let action_label = match phase {
            welcome_setup::Phase::Done => None,
            welcome_setup::Phase::TurnOn => Some("Turn on"),
            welcome_setup::Phase::Install => Some("Install"),
            welcome_setup::Phase::SignIn | welcome_setup::Phase::TerminalSignIn => Some("Sign in"),
            _ => Some("Set up"),
        };
        let action = if self.capabilities.providers_manage {
            action_label.map(|label| {
                let id = id.clone();
                button_outline(format!("welcome-provider-action-{}", provider.id), cx)
                    .debug_selector({
                        let id = id.clone();
                        move || format!("welcome-provider-action-{id}")
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_up_provider(&id, cx);
                    }))
                    .into_any_element()
            })
        } else {
            None
        };
        let mut row = v_flex()
            .gap_2()
            .p(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(if open { t.ring } else { t.border })
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(provider.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if phase == welcome_setup::Phase::Done {
                                t.foreground
                            } else {
                                t.muted_foreground
                            })
                            .child(status),
                    )
                    .children(action),
            );
        if open {
            self.ensure_provider_inputs(&provider.id, window, cx);
            let (steps, current) =
                welcome_setup::steps(provider, session.auth.as_ref(), session.marks);
            let mut list = v_flex().gap_2();
            for (index, step) in steps.iter().enumerate() {
                let done = index < current;
                let active = index == current;
                list = list.child(self.provider_step_row(&provider.id, step, done, active, cx));
            }
            if let Some(error) = session.error.clone() {
                list = list.child(div().text_xs().text_color(t.destructive).child(error));
            }
            row = row.child(list);
        }
        row.into_any_element()
    }

    fn provider_step_row(
        &mut self,
        id: &str,
        step: &Step,
        done: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Tokens::of(cx);
        let title = |text: String| {
            div()
                .text_sm()
                .text_color(if done {
                    t.muted_foreground
                } else {
                    t.foreground
                })
                .child(text)
        };
        let body: AnyElement = match step {
            Step::Install => {
                let mut column = v_flex().gap_1().child(title(if done {
                    "Installed".to_owned()
                } else {
                    "Install the CLI".to_owned()
                }));
                if active {
                    let id = id.to_owned();
                    column = column.child(
                        button_outline("welcome-provider-install", cx)
                            .debug_selector(|| "welcome-provider-install".to_owned())
                            .child("Install")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_up_provider(&id, cx);
                            })),
                    );
                }
                column.into_any_element()
            }
            Step::TerminalInstall => v_flex()
                .gap_1()
                .child(title("Install the CLI in a terminal".to_owned()))
                .child(
                    div()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child("This server cannot install it here. Open Settings to finish."),
                )
                .into_any_element(),
            Step::TerminalSignIn => v_flex()
                .gap_1()
                .child(title("Sign in from a terminal".to_owned()))
                .child(
                    div()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child("Open Settings to finish this agent's sign-in."),
                )
                .into_any_element(),
            Step::SignIn { status, message } => {
                let text = message.clone().unwrap_or_else(|| match status {
                    welcome_setup::SignInStatus::Failed => "Sign-in failed.".to_owned(),
                    welcome_setup::SignInStatus::Stopped => "Sign-in stopped.".to_owned(),
                    welcome_setup::SignInStatus::Verifying => "Checking your sign-in…".to_owned(),
                    _ => "Getting the sign-in page ready…".to_owned(),
                });
                let mut column = v_flex().gap_1().child(title("Sign in".to_owned()));
                column = column.child(
                    div()
                        .text_xs()
                        .text_color(if *status == welcome_setup::SignInStatus::Failed {
                            t.destructive
                        } else {
                            t.muted_foreground
                        })
                        .child(text),
                );
                if active && *status != welcome_setup::SignInStatus::Starting {
                    let id = id.to_owned();
                    column = column.child(
                        button_outline("welcome-provider-start-auth", cx)
                            .debug_selector(|| "welcome-provider-start-auth".to_owned())
                            .child("Start again")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_auth(&id, cx);
                            })),
                    );
                }
                column.into_any_element()
            }
            Step::OpenPage { url, host } => {
                let mut column = v_flex().gap_1().child(title(format!("Sign in at {host}")));
                if active {
                    let id = id.to_owned();
                    let url = url.clone();
                    column = column.child(
                        button_outline("welcome-provider-open-auth", cx)
                            .debug_selector(|| "welcome-provider-open-auth".to_owned())
                            .child(format!("Open {host}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_provider_auth(&id, url.clone(), cx);
                            })),
                    );
                }
                column.into_any_element()
            }
            Step::PasteCode { host, .. } => {
                let mut column = v_flex()
                    .gap_1()
                    .child(title("Paste the code".to_owned()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(format!("{host} shows a code when you finish.")),
                    );
                if active {
                    let input = self
                        .provider_inputs
                        .get(id)
                        .and_then(|inputs| inputs.callback.clone());
                    if let Some(input) = input {
                        let id = id.to_owned();
                        column = column.child(
                            h_flex().gap_2().child(input).child(
                                button_outline("welcome-provider-complete", cx)
                                    .debug_selector(|| "welcome-provider-complete".to_owned())
                                    .child("Finish")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.submit_callback(&id, cx);
                                    })),
                            ),
                        );
                    }
                }
                column.into_any_element()
            }
            Step::CopyCode { code } => {
                let mut column = v_flex()
                    .gap_1()
                    .child(title("Copy your code".to_owned()))
                    .child(div().font_family("monospace").text_lg().child(code.clone()));
                if active {
                    let id = id.to_owned();
                    let code = code.clone();
                    column = column.child(
                        button_outline("welcome-provider-copy-code", cx)
                            .debug_selector(|| "welcome-provider-copy-code".to_owned())
                            .child("Copy code")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_auth_code(&id, code.clone(), cx);
                            })),
                    );
                }
                column.into_any_element()
            }
            Step::EnterCode { url, host } => {
                let mut column = v_flex().gap_1().child(title(format!("Enter it at {host}")));
                if active {
                    let id = id.to_owned();
                    let url = url.clone();
                    column = column.child(
                        button_outline("welcome-provider-enter-code", cx)
                            .debug_selector(|| "welcome-provider-enter-code".to_owned())
                            .child(format!("Open {host}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_provider_auth(&id, url.clone(), cx);
                            })),
                    );
                }
                column.into_any_element()
            }
            Step::Credentials {
                interaction_id,
                fields,
            } => {
                let mut column = v_flex().gap_1().child(title("Sign in".to_owned()));
                for field in fields {
                    let input = self
                        .provider_inputs
                        .get(id)
                        .and_then(|inputs| {
                            inputs
                                .credentials
                                .iter()
                                .find(|(name, _)| name == &field.name)
                        })
                        .map(|(_, input)| input.clone());
                    if let Some(input) = input {
                        column = column.child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child(field.label.clone()),
                                )
                                .child(input),
                        );
                    }
                }
                if active {
                    let id = id.to_owned();
                    let interaction_id = interaction_id.clone();
                    let fields = fields.clone();
                    column = column.child(
                        button_outline("welcome-provider-credentials", cx)
                            .debug_selector(|| "welcome-provider-credentials".to_owned())
                            .child("Finish")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.submit_credentials(&id, &interaction_id, &fields, cx);
                            })),
                    );
                }
                column.into_any_element()
            }
        };
        h_flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(if done { "✓" } else { "•" }),
            )
            .child(div().flex_1().min_w_0().child(body))
            .into_any_element()
    }

    fn agents_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let guided: Vec<OnboardingProvider> = self
            .providers
            .iter()
            .filter(|provider| provider.guided())
            .cloned()
            .collect();
        if guided.is_empty() {
            return None;
        }
        let t = Tokens::of(cx);
        let ready = guided
            .iter()
            .filter(|provider| provider.phase() == welcome_setup::Phase::Done)
            .count();
        let needs = guided
            .iter()
            .filter(|provider| provider.needs_setup())
            .count();
        let headline = if ready > 0 {
            format!(
                "You're set. {} agent{} ready.",
                ready,
                if ready == 1 { "" } else { "s" }
            )
        } else {
            "Set up your agents. Install, sign in, paste a code.".to_owned()
        };
        let mut rows = v_flex().gap_2();
        if needs > 1 {
            rows = rows.child(
                h_flex().justify_end().child(
                    button_outline("welcome-set-up-all", cx)
                        .debug_selector(|| "welcome-set-up-all".to_owned())
                        .child("Set up all")
                        .on_click(cx.listener(|this, _, _, cx| this.set_up_all(cx))),
                ),
            );
        }
        for provider in &guided {
            rows = rows.child(self.provider_row(provider, window, cx));
        }
        Some(
            v_flex()
                .gap_2()
                .p(px(20.))
                .child(
                    div()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child("Agents"),
                )
                .child(div().text_sm().child(headline))
                .child(rows)
                .into_any_element(),
        )
    }

    fn phone_section(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.phone_available() {
            return None;
        }
        let t = Tokens::of(cx);
        let mut column = v_flex().gap_3().p(px(20.)).child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child("Use T3 Code on your phone"),
                )
                .child(
                    button_outline("welcome-phone-toggle", cx)
                        .debug_selector(|| "welcome-phone-toggle".to_owned())
                        .child(if self.phone_open { "Hide" } else { "Set up" })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_phone(cx))),
                ),
        );
        if self.phone_open {
            let mut steps = v_flex().gap_3();
            if let Some(code) = qr_image(MOBILE_APP_URL) {
                steps = steps.child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .child("1. Scan with your phone to get the app."),
                        )
                        .child(
                            div()
                                .debug_selector(|| "welcome-phone-app-qr".to_owned())
                                .bg(gpui::white())
                                .rounded(px(8.))
                                .p_1()
                                .child(gpui::img(gpui::ImageSource::Render(code)).size(px(96.))),
                        ),
                );
            }
            let mut connect = v_flex().gap_2();
            if self.cloud.signed_in {
                connect = connect.child(
                    div()
                        .text_sm()
                        .child("Sign in to the app with the same T3 Connect account."),
                );
            } else {
                connect = connect.child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .child("Sign in to T3 Connect, then in the app."),
                        )
                        .child(
                            button_outline("welcome-phone-sign-in", cx)
                                .debug_selector(|| "welcome-phone-sign-in".to_owned())
                                .child("Sign in")
                                .on_click(cx.listener(|_, _, _, _| {
                                    if !cfg!(test) {
                                        crate::cloud::spawn_sign_in();
                                    }
                                })),
                        ),
                );
            }
            if self.capabilities.pairing_write {
                connect = connect.child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child("Or pair this phone with a one-time code."),
                        )
                        .child(
                            button_outline("welcome-phone-pair", cx)
                                .debug_selector(|| "welcome-phone-pair".to_owned())
                                .child(if self.phone_pending.is_some() {
                                    "Creating…"
                                } else {
                                    "Create pairing link"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.create_phone_pairing(cx);
                                })),
                        ),
                );
            }
            if let Some(error) = self.phone_error.clone() {
                connect = connect.child(div().text_xs().text_color(t.destructive).child(error));
            }
            if let Some(phone) = self.phone.clone() {
                let mut card =
                    v_flex()
                        .gap_2()
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(t.border)
                        .child(div().text_xs().text_color(t.muted_foreground).child(
                            if phone.is_url {
                                "Open this link on the phone."
                            } else {
                                "Enter this code in the phone app."
                            },
                        ))
                        .child(
                            div()
                                .debug_selector(|| "welcome-phone-code".to_owned())
                                .text_xs()
                                .font_family("monospace")
                                .child(phone.value.clone()),
                        );
                if let Some(code) = qr_image(&phone.value) {
                    card = card.child(
                        div()
                            .bg(gpui::white())
                            .rounded(px(8.))
                            .p_1()
                            .child(gpui::img(gpui::ImageSource::Render(code)).size(px(128.))),
                    );
                }
                card = card.child(
                    button_outline("welcome-phone-copy", cx)
                        .debug_selector(|| "welcome-phone-copy".to_owned())
                        .child(if phone.is_url {
                            "Copy link"
                        } else {
                            "Copy code"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.copy_phone_pairing(cx);
                        })),
                );
                connect = connect.child(card);
            }
            steps = steps.child(connect);
            column = column.child(steps);
        }
        Some(column.into_any_element())
    }
}

/// A QR code rendered locally, so a pairing credential never leaves the app.
fn qr_image(value: &str) -> Option<std::sync::Arc<gpui::RenderImage>> {
    use image::{Frame, RgbaImage};
    let code = qrcode::QrCode::new(value.as_bytes()).ok()?;
    let modules = code.width() as u32;
    let scale = 4u32;
    let margin = 2u32;
    let side = (modules + margin * 2) * scale;
    let mut pixels = vec![255u8; (side * side * 4) as usize];
    for (index, color) in code.to_colors().into_iter().enumerate() {
        if color != qrcode::Color::Dark {
            continue;
        }
        let x = (index as u32 % modules + margin) * scale;
        let y = (index as u32 / modules + margin) * scale;
        for dy in 0..scale {
            for dx in 0..scale {
                let at = (((y + dy) * side + x + dx) * 4) as usize;
                pixels[at] = 0;
                pixels[at + 1] = 0;
                pixels[at + 2] = 0;
                pixels[at + 3] = 255;
            }
        }
    }
    let image = RgbaImage::from_raw(side, side, pixels)?;
    Some(std::sync::Arc::new(gpui::RenderImage::new(
        smallvec::smallvec![Frame::new(image)],
    )))
}

fn outcome_text(outcome: &Outcome) -> Option<String> {
    match outcome {
        Outcome::Pending => None,
        Outcome::InProgress => Some("Importing...".to_owned()),
        Outcome::Done { imported, skipped } => {
            Some(format!("Imported {imported}, {skipped} skipped"))
        }
        Outcome::Failed(message) => Some(format!("Failed: {message}")),
    }
}

impl Render for WelcomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return gpui::Empty.into_any_element();
        }
        let t = Tokens::of(cx);
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 32.).min(WIDTH);

        let projects: AnyElement = match self.phase.clone() {
            Phase::Loading => v_flex()
                .gap_2()
                .p(px(20.))
                .child(div().text_sm().child("Scanning for agent sessions..."))
                .child(
                    div()
                        .debug_selector(|| "welcome-loading".to_owned())
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(self.label.clone()),
                )
                .into_any_element(),
            Phase::Error(message) => v_flex()
                .gap_3()
                .p(px(20.))
                .child(
                    div()
                        .text_sm()
                        .text_color(t.destructive)
                        .child(message.clone()),
                )
                .when(self.access.scan_error().is_none(), |body| {
                    body.child(
                        button_outline("welcome-retry", cx)
                            .debug_selector(|| "welcome-retry".to_owned())
                            .child("Retry")
                            .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                    )
                })
                .child(
                    button_outline("welcome-dismiss-error", cx)
                        .debug_selector(|| "welcome-dismiss-error".to_owned())
                        .child("Close")
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                )
                .into_any_element(),
            _ => {
                let mut rows: Vec<AnyElement> = Vec::new();
                for (index, candidate) in self.candidates.iter().enumerate() {
                    let selected = self.selected.get(index).copied().unwrap_or(false);
                    let outcome = self
                        .outcomes
                        .get(index)
                        .cloned()
                        .unwrap_or(Outcome::Pending);
                    let row_id = format!("welcome-candidate-{index}");
                    let row = div()
                        .id(row_id.clone())
                        .debug_selector(|| row_id.clone())
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if selected { t.ring } else { t.border })
                        .bg(if selected {
                            t.ring.opacity(0.12)
                        } else {
                            t.muted
                        })
                        .p(px(10.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(index, cx)))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(14.))
                                        .h(px(14.))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(t.ring)
                                        .bg(if selected {
                                            t.ring
                                        } else {
                                            gpui::transparent_black()
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .truncate()
                                        .child(candidate.title.clone()),
                                )
                                .child(div().text_xs().text_color(t.muted_foreground).child(
                                    if candidate.already_imported {
                                        "Already imported".to_owned()
                                    } else {
                                        format!("{} threads", candidate.thread_count)
                                    },
                                )),
                        );
                    let row = match outcome_text(&outcome) {
                        Some(text) => row.child(
                            div()
                                .font_family("monospace")
                                .text_xs()
                                .text_color(if matches!(outcome, Outcome::Failed(_)) {
                                    t.destructive
                                } else {
                                    t.muted_foreground
                                })
                                .child(text),
                        ),
                        None => row,
                    };
                    rows.push(row.into_any_element());
                }
                let mut column = v_flex().gap_3().p(px(20.));
                if self.phase == Phase::Done {
                    column = column.child(
                        div()
                            .debug_selector(|| "welcome-summary".to_owned())
                            .text_sm()
                            .child(self.summary_text()),
                    );
                }
                if self.phase == Phase::Ready && !rows.is_empty() {
                    let any_selected = self.selected.iter().any(|&selected| selected);
                    column = column.child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child("Import projects and their threads"),
                            )
                            .child(
                                button_outline("welcome-toggle-all", cx)
                                    .debug_selector(|| "welcome-toggle-all".to_owned())
                                    .child(if any_selected { "Clear" } else { "Select all" })
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_all(cx))),
                            ),
                    );
                }
                if rows.is_empty() {
                    column = column.child(
                        div()
                            .text_sm()
                            .text_color(t.muted_foreground)
                            .child("No agent sessions found on this machine."),
                    );
                } else {
                    column = column.children(rows);
                }
                column.into_any_element()
            }
        };

        let agents = self.agents_section(window, cx);
        let phone = self.phone_section(cx);
        let content = v_flex()
            .children(agents)
            .child(projects)
            .children(phone)
            .into_any_element();

        let footer = h_flex()
            .items_center()
            .gap_2()
            .p(px(16.))
            .border_t_1()
            .border_color(t.border)
            .when(self.access == Access::ReadOnly, |footer| {
                footer.child(
                    div()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child("Read-only connection"),
                )
            })
            .child(
                div()
                    .flex_1()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border)
                    .p(px(8.))
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(self.label.clone()),
            )
            .child(
                button_outline("welcome-close", cx)
                    .debug_selector(|| "welcome-close".to_owned())
                    .child("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                button_primary("welcome-import", self.can_import(), cx)
                    .debug_selector(|| "welcome-import".to_owned())
                    .child("Import")
                    .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
            )
            .into_any_element();

        div()
            .absolute()
            .inset_0()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CloseWelcome, window, cx| this.close(window, cx)))
            .child(
                div()
                    .id("welcome-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(t.background.opacity(0.64))
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                div()
                    .absolute()
                    .left(px((f32::from(viewport.width) - width) / 2.))
                    .top(px(32.))
                    .w(px(width))
                    .max_h(px(640.))
                    .overflow_hidden()
                    .occlude()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border)
                    .bg(t.background)
                    .shadow_lg()
                    .children([
                        h_flex()
                            .items_center()
                            .gap_2()
                            .p(px(16.))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Welcome"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child("Import and set up your agents"),
                            )
                            .into_any_element(),
                        div()
                            .id("welcome-scroll")
                            .max_h(px(560.))
                            .overflow_y_scroll()
                            .child(content)
                            .into_any_element(),
                        footer,
                    ]),
            )
            .into_any_element()
    }
}

fn button_outline(id: impl Into<ElementId>, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = Tokens::of(cx);
    let (background, hover) = if t.dark {
        (t.input.opacity(0.32), t.input.opacity(0.64))
    } else {
        (t.popover, t.accent.opacity(0.5))
    };
    div()
        .id(id)
        .h(px(32.))
        .px(px(11.))
        .rounded(px(8.))
        .border_1()
        .border_color(t.input)
        .bg(background)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.foreground)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
}

fn button_primary(id: impl Into<ElementId>, enabled: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = Tokens::of(cx);
    let primary = t.primary;
    div()
        .id(id)
        .h(px(32.))
        .px(px(11.))
        .rounded(px(8.))
        .bg(primary)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(gpui::white())
        .cursor_pointer()
        .hover(|style| style.opacity(0.9))
        .when(!enabled, |style| style.opacity(0.5).cursor_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_channel::Receiver;
    use gpui::{Entity, VisualTestContext};
    use serde_json::json;

    struct Host(Entity<WelcomeView>);

    impl gpui::Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div().relative().size_full().child(self.0.clone())
        }
    }

    fn harness(
        cx: &mut gpui::TestAppContext,
    ) -> (Entity<WelcomeView>, Receiver<Action>, VisualTestContext) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded::<Action>();
        let (host, mut cx) =
            cx.add_window_view(|_, cx| Host(cx.new(|cx| WelcomeView::new(actions.clone(), cx))));
        let view = cx.update(|_, cx| host.read(cx).0.clone());
        (view, calls, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        draw(cx);
    }

    fn expect_call(calls: &Receiver<Action>, call: Call) -> (u64, serde_json::Value) {
        match calls.try_recv().unwrap_or_else(|_| panic!("no {call:?}")) {
            Action::Call {
                token,
                call: actual,
                payload,
            } if actual == call => (token, payload),
            other => panic!("expected {call:?}, got {other:?}"),
        }
    }

    fn answer(
        view: &Entity<WelcomeView>,
        cx: &mut VisualTestContext,
        token: u64,
        value: serde_json::Value,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.on_call(token, CallEvent::Done(value), cx)
            });
        });
    }

    fn fail(view: &Entity<WelcomeView>, cx: &mut VisualTestContext, token: u64, message: &str) {
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.on_call(token, CallEvent::Failed(message.to_owned()), cx)
            });
        });
    }

    fn open(view: &Entity<WelcomeView>, cx: &mut VisualTestContext, environment: &str) {
        cx.update(|window, cx| {
            view.update(cx, |welcome, cx| {
                welcome.open(
                    environment,
                    "Label",
                    Access::ReadWrite,
                    test_capabilities(),
                    window,
                    cx,
                )
            });
        });
    }

    fn test_capabilities() -> Capabilities {
        Capabilities {
            is_primary: true,
            providers_manage: true,
            pairing_write: true,
            pairing_scopes: vec!["orchestration:read".to_owned()],
            environment_url: "https://fixture.example/base".to_owned(),
        }
    }

    fn candidate(path: &str, threads: u64) -> serde_json::Value {
        json!({
            "path": path,
            "title": path,
            "threadCount": threads,
            "git": {"remoteKey": "github.com/example/repo", "repository": "example/repo"},
            "lastActiveAt": welcome::format_time_ms(welcome::now_ms()),
        })
    }

    #[gpui::test]
    fn read_only_can_scan_but_cannot_import(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        cx.update(|window, cx| {
            view.update(cx, |welcome, cx| {
                welcome.open(
                    "primary",
                    "Label",
                    Access::ReadOnly,
                    test_capabilities(),
                    window,
                    cx,
                )
            });
        });
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [{"path": "/work/repo", "projectId": "p-1", "threadCount": 3}]
            }),
        );
        click(cx, "welcome-import");
        assert!(calls.try_recv().is_err());
        assert_eq!(phase(&view, cx), Phase::Ready);
    }

    fn phase(view: &Entity<WelcomeView>, cx: &mut VisualTestContext) -> Phase {
        cx.update(|_, cx| view.read(cx).phase.clone())
    }

    fn selected(view: &Entity<WelcomeView>, cx: &mut VisualTestContext) -> Vec<bool> {
        cx.update(|_, cx| view.read(cx).selected.clone())
    }

    fn outcomes(view: &Entity<WelcomeView>, cx: &mut VisualTestContext) -> Vec<Outcome> {
        cx.update(|_, cx| view.read(cx).outcomes.clone())
    }

    fn summary(view: &Entity<WelcomeView>, cx: &mut VisualTestContext) -> String {
        cx.update(|_, cx| view.read(cx).summary_text())
    }

    #[gpui::test]
    fn open_sends_a_scan_and_ready_on_done(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, payload) = expect_call(&calls, Call::AgentSessionsScan);
        assert_eq!(payload, json!({}));
        draw(cx);
        assert!(cx.debug_bounds("welcome-loading").is_some());
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [
                    {"path": "/work/repo", "title": "Repo", "projectId": "p-1", "threadCount": 3}
                ]
            }),
        );
        draw(cx);
        assert!(cx.debug_bounds("welcome-candidate-0").is_some());
        assert_eq!(phase(&view, cx), Phase::Ready);
    }

    #[gpui::test]
    fn import_with_a_project_id_sends_import_directly(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        let mut existing = candidate("/work/repo", 2);
        existing["projectId"] = json!("p-1");
        answer(&view, cx, token, json!({"candidates": [existing]}));
        draw(cx);
        click(cx, "welcome-candidate-0");
        click(cx, "welcome-import");
        let (token, payload) = expect_call(&calls, Call::AgentSessionsImport);
        assert_eq!(
            payload,
            json!({"projectId": "p-1", "expectedWorkspaceRoot": "/work/repo"})
        );
        answer(
            &view,
            cx,
            token,
            json!({"importedCount": 2, "skippedCount": 1}),
        );
        draw(cx);
        assert_eq!(phase(&view, cx), Phase::Done);
        assert_eq!(summary(&view, cx), "Imported 2 threads, 1 skipped");
        assert!(cx.debug_bounds("welcome-summary").is_some());
    }

    #[gpui::test]
    fn import_without_a_project_creates_first(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        let mut created = candidate("/work/repo", 1);
        created["title"] = json!("Repo");
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [created]
            }),
        );
        draw(cx);
        click(cx, "welcome-candidate-0");
        click(cx, "welcome-import");
        let (token, payload) = expect_call(&calls, Call::ProjectsMutate);
        assert_eq!(payload["type"], "project.create");
        assert!(
            payload["commandId"]
                .as_str()
                .unwrap()
                .starts_with("onboarding:project:create:")
        );
        assert_eq!(payload["projectId"].as_str().map(|id| id.len()), Some(36));
        assert_eq!(payload["title"], "Repo");
        assert_eq!(payload["workspaceRoot"], "/work/repo");
        assert_eq!(payload["createWorkspaceRootIfMissing"], false);
        assert!(payload["defaultModelSelection"].is_null());
        let create_id = payload["projectId"].as_str().unwrap().to_owned();
        answer(&view, cx, token, json!({}));
        let (token, import_payload) = expect_call(&calls, Call::AgentSessionsImport);
        assert_eq!(import_payload["projectId"], create_id);
        assert_eq!(import_payload["expectedWorkspaceRoot"], "/work/repo");
        answer(
            &view,
            cx,
            token,
            json!({"importedCount": 1, "skippedCount": 0}),
        );
        draw(cx);
        assert_eq!(phase(&view, cx), Phase::Done);
        assert_eq!(summary(&view, cx), "Imported 1 threads, 0 skipped");
    }

    #[gpui::test]
    fn a_failed_create_continues_to_the_next_candidate(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [candidate("/work/one", 1), candidate("/work/two", 2)]
            }),
        );
        draw(cx);
        click(cx, "welcome-candidate-0");
        click(cx, "welcome-candidate-1");
        click(cx, "welcome-import");
        let (token, first) = expect_call(&calls, Call::ProjectsMutate);
        assert_eq!(first["workspaceRoot"], "/work/one");
        fail(&view, cx, token, "create failed");
        draw(cx);
        let (_token, second) = expect_call(&calls, Call::ProjectsMutate);
        assert_eq!(second["workspaceRoot"], "/work/two");
        let outcomes = outcomes(&view, cx);
        assert!(matches!(&outcomes[0], Outcome::Failed(message) if message == "create failed"));
        assert_eq!(outcomes[1], Outcome::InProgress);
    }

    #[gpui::test]
    fn scan_failure_shows_error_and_retry_resent_the_scan(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        fail(&view, cx, token, "scan down");
        draw(cx);
        assert!(matches!(phase(&view, cx), Phase::Error(_)));
        assert!(cx.debug_bounds("welcome-retry").is_some());
        click(cx, "welcome-retry");
        let (_token, payload) = expect_call(&calls, Call::AgentSessionsScan);
        assert_eq!(payload, json!({}));
    }

    #[gpui::test]
    fn already_imported_candidates_start_unselected(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        let mut imported = candidate("/work/old", 1);
        imported["projectId"] = json!("p-old");
        imported["alreadyImported"] = json!(true);
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [
                    candidate("/work/new", 3),
                    imported
                ]
            }),
        );
        draw(cx);
        // The web defaults: the recent repository is new, the imported project is not.
        assert_eq!(selected(&view, cx), vec![true, false]);
        click(cx, "welcome-candidate-1");
        assert_eq!(selected(&view, cx), vec![true, true]);
        click(cx, "welcome-candidate-0");
        assert_eq!(selected(&view, cx), vec![false, true]);
    }

    #[gpui::test]
    fn select_all_toggles_web_defaults_and_opt_out(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        let mut old = candidate("/work/old", 2);
        old["lastActiveAt"] = json!("2020-01-01T00:00:00.000Z");
        answer(
            &view,
            cx,
            token,
            json!({"candidates": [candidate("/work/new", 3), old]}),
        );
        draw(cx);
        assert_eq!(selected(&view, cx), vec![true, false]);
        click(cx, "welcome-toggle-all");
        assert_eq!(selected(&view, cx), vec![false, false]);
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .saved_selection
                .as_ref()
                .is_some_and(|selection| selection.opted_out)
        }));
        click(cx, "welcome-toggle-all");
        assert_eq!(selected(&view, cx), vec![true, false]);
    }

    #[gpui::test]
    fn a_saved_selection_wins_over_defaults(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        let candidates = vec![candidate("/work/new", 2), candidate("/work/other", 2)];
        let saved = ImportSelection {
            known_keys: candidates
                .iter()
                .map(|candidate| {
                    welcome::selection_key("primary", candidate["path"].as_str().unwrap())
                })
                .collect(),
            keys: vec![welcome::selection_key("primary", "/work/other")],
            opted_out: false,
        };
        cx.update(|_, cx| {
            view.update(cx, |welcome, _| welcome.saved_selection = Some(saved));
        });
        answer(&view, cx, token, json!({"candidates": candidates}));
        draw(cx);
        assert_eq!(selected(&view, cx), vec![false, true]);
    }

    fn catalog(providers: serde_json::Value, settings: serde_json::Value) -> Catalog {
        Catalog::decode(json!({"providers": providers, "settings": settings}))
            .expect("provider catalog")
    }

    fn scan_finished(
        view: &Entity<WelcomeView>,
        calls: &Receiver<Action>,
        cx: &mut VisualTestContext,
    ) {
        let (token, _) = expect_call(calls, Call::AgentSessionsScan);
        answer(view, cx, token, json!({"candidates": []}));
    }

    #[gpui::test]
    fn provider_setup_walks_install_and_browser_sign_in(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        scan_finished(&view, &calls, cx);
        let catalog = catalog(
            json!([{
                "instanceId": "claudeAgent",
                "driver": "claudeAgent",
                "status": "warning",
                "enabled": true,
                "installed": false,
                "auth": {"status": "unauthenticated"},
                "setup": {"canInstall": true, "canAuthenticate": true}
            }]),
            json!({}),
        );
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.set_provider_catalog("primary", &catalog, cx)
            });
        });
        draw(cx);
        click(cx, "welcome-provider-action-claudeAgent");
        let (install_stream, _) = expect_call(&calls, Call::ProviderInstallSubscribe);
        let (install_start, _) = expect_call(&calls, Call::ProviderInstallStart);
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.on_call(
                    install_stream,
                    CallEvent::Progress(json!({
                        "phase": "succeeded",
                        "operationId": "op-1",
                        "installedVersion": "1.0.0"
                    })),
                    cx,
                );
            });
        });
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.on_call(
                    install_start,
                    CallEvent::Done(json!({
                        "phase": "succeeded",
                        "operationId": "op-1",
                        "installedVersion": "1.0.0"
                    })),
                    cx,
                );
            });
        });
        let (_, _) = expect_call(&calls, Call::ProviderAuthSubscribe);
        let (auth_start, _) = expect_call(&calls, Call::ProviderAuthStart);
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.on_call(
                    auth_start,
                    CallEvent::Done(json!({
                        "instanceId": "claudeAgent",
                        "phase": "waiting",
                        "flowId": "flow-1",
                        "interaction": {
                            "type": "browser",
                            "id": "interaction-1",
                            "url": "https://claude.ai/oauth",
                            "requiresConsent": false,
                            "acceptsCallback": false
                        }
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("welcome-provider-open-auth").is_some());
        click(cx, "welcome-provider-open-auth");
        assert_eq!(
            cx.platform().opened_url().as_deref(),
            Some("https://claude.ai/oauth")
        );
    }

    #[gpui::test]
    fn managed_codex_turn_on_moves_to_the_cli(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        scan_finished(&view, &calls, cx);
        let catalog = catalog(
            json!([{
                "instanceId": "codex",
                "driver": "codex",
                "status": "disabled",
                "enabled": false,
                "installed": false,
                "auth": {"status": "unauthenticated"},
                "setup": {"canInstall": true, "canAuthenticate": true}
            }]),
            json!({"providerInstances": {"codex": {"driver": "codex", "config": {"setupMode": "managed"}}}}),
        );
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.set_provider_catalog("primary", &catalog, cx)
            });
        });
        draw(cx);
        click(cx, "welcome-provider-action-codex");
        let (_, call, payload) = match calls.try_recv().expect("enable call") {
            Action::Call {
                token,
                call,
                payload,
            } => (token, call, payload),
            other => panic!("expected a call, got {other:?}"),
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["providerInstanceMutation"]["instance"]["enabled"],
            true
        );
        assert_eq!(
            payload["providerInstanceMutation"]["instance"]["config"]["setupMode"],
            "existing"
        );
    }

    #[gpui::test]
    fn provider_controls_require_manage_permission(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        scan_finished(&view, &calls, cx);
        let mut capabilities = test_capabilities();
        capabilities.providers_manage = false;
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.set_capabilities(capabilities.clone(), cx)
            });
        });
        let catalog = catalog(
            json!([{
                "instanceId": "claudeAgent",
                "driver": "claudeAgent",
                "status": "warning",
                "enabled": true,
                "installed": false,
                "auth": {"status": "unauthenticated"},
                "setup": {"canInstall": true, "canAuthenticate": true}
            }]),
            json!({}),
        );
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.set_provider_catalog("primary", &catalog, cx)
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("welcome-provider-action-claudeAgent")
                .is_none()
        );
        assert!(calls.try_recv().is_err());

        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.set_capabilities(test_capabilities(), cx)
            });
        });
        draw(cx);
        click(cx, "welcome-provider-action-claudeAgent");
        let (install_stream, _) = expect_call(&calls, Call::ProviderInstallSubscribe);
        let (install_start, _) = expect_call(&calls, Call::ProviderInstallStart);
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.set_capabilities(capabilities, cx);
                welcome.on_call(
                    install_start,
                    CallEvent::Done(json!({"phase": "succeeded", "operationId": "op-1"})),
                    cx,
                );
                assert!(welcome.open_provider.is_none());
            });
        });
        assert!(matches!(
            calls.try_recv(),
            Ok(Action::EndCall { token }) if token == install_stream
        ));
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn phone_pairing_shows_the_code_without_redeeming(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        scan_finished(&view, &calls, cx);
        draw(cx);
        click(cx, "welcome-phone-toggle");
        click(cx, "welcome-phone-pair");
        let (token, mutation) = match calls.try_recv().expect("pairing request") {
            Action::AccessMutation { token, mutation } => (token, mutation),
            other => panic!("expected an access mutation, got {other:?}"),
        };
        assert_eq!(
            mutation,
            AccessMutation::CreatePairing {
                label: Some("Phone".to_owned()),
                scopes: vec!["orchestration:read".to_owned()],
            }
        );
        let credential = PairingCredential {
            id: "link-1".to_owned(),
            credential: "FIXTURE-CODE".to_owned(),
            label: Some("Phone".to_owned()),
            expires_at: "2026-01-01T00:00:00.000Z".to_owned(),
            access: None,
        };
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::PairingCreated(credential)),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("welcome-phone-code").is_some());
        assert!(
            calls.try_recv().is_err(),
            "the credential is never redeemed"
        );
    }

    #[gpui::test]
    fn late_replies_after_close_are_ignored(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        cx.update(|window, cx| {
            view.update(cx, |welcome, cx| welcome.close(window, cx));
        });
        draw(cx);
        assert!(!cx.update(|_, cx| view.read(cx).is_open()));
        answer(&view, cx, token, json!({"candidates": []}));
        draw(cx);
        assert!(!cx.update(|_, cx| view.read(cx).is_open()));
        assert_eq!(phase(&view, cx), Phase::Loading);
    }

    #[gpui::test]
    fn a_linked_environment_routes_calls_to_its_sender(cx: &mut gpui::TestAppContext) {
        let (linked, linked_calls) = async_channel::unbounded::<Action>();
        crate::environments::set_sender_for_test("linked-w", Some(linked));
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "linked-w");
        match linked_calls.try_recv().unwrap() {
            Action::Call {
                call: Call::AgentSessionsScan,
                ..
            } => {}
            other => panic!("expected a scan on the linked channel, got {other:?}"),
        }
        assert!(calls.try_recv().is_err());
        crate::environments::set_sender_for_test("linked-w", None);
    }

    #[gpui::test]
    fn an_unconnected_environment_shows_error(cx: &mut gpui::TestAppContext) {
        crate::environments::set_sender_for_test("gone", None);
        let (view, calls, ref mut cx) = harness(cx);
        open(&view, cx, "gone");
        assert!(calls.try_recv().is_err());
        draw(cx);
        assert!(matches!(phase(&view, cx), Phase::Error(_)));
        assert!(cx.debug_bounds("welcome-retry").is_some());
    }
}
