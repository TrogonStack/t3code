//! Instance-level Setup and Authentication controls for the Providers tab.
//!
//! The web renders `ProviderSetupSection` and `ProviderAuthenticationSection` from the
//! environment's provider snapshot plus the `provider.install.subscribe` and
//! `provider.auth.subscribe` streams. This module mirrors those rows for the attached
//! environment and for a linked environment selected in the scope bar, using that
//! environment's own transport and `providers:manage` grant.

use super::*;
use crate::localization::settings_text as tr;
use crate::settings_providers::{AuthInteraction, AuthState, InstallState};
use std::collections::VecDeque;

pub(super) fn setup_key(environment: &str, instance_id: &str) -> String {
    format!("{environment}\u{0}{instance_id}")
}

fn valid_web_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn uses_credentials(instance: &InstanceRow) -> bool {
    instance.driver == "antigravity"
        && matches!(
            instance.auth.kind.as_deref(),
            Some("gemini-api-key" | "agent-platform")
        )
}

#[derive(Clone, Debug)]
pub(super) enum SetupCommand {
    AuthStart,
    AuthRespond { open_url: Option<String> },
    AuthComplete,
    AuthCancel,
    AuthLogout,
    Terminal,
    InstallStart,
    InstallCancel,
    InstallRemove,
}

#[derive(Clone, Debug)]
pub(super) struct Pending {
    pub token: u64,
    pub command: SetupCommand,
    pub label: String,
}

#[derive(Clone, Debug)]
pub(super) enum TokenKind {
    AuthStream,
    InstallStream,
    AuthCommand(SetupCommand),
    InstallCommand(SetupCommand),
}

#[derive(Clone, Debug)]
pub(super) struct Token {
    pub key: String,
    pub kind: TokenKind,
}

pub(super) struct Session {
    pub environment: String,
    pub instance_id: String,
    pub auth: Option<AuthState>,
    pub install: Option<InstallState>,
    pub auth_stream: Option<u64>,
    pub install_stream: Option<u64>,
    pub auth_started: bool,
    pub install_started: bool,
    pub pending: Option<Pending>,
    pub auth_error: Option<String>,
    pub install_error: Option<String>,
    pub method_id: String,
    pub method_menu: bool,
    pub reveal_email: bool,
    pub inputs_for: String,
    pub credentials: Vec<(String, Entity<InputState>)>,
    pub terminal: Option<Entity<InputState>>,
    pub callback: Option<Entity<InputState>>,
    pub terminal_queue: VecDeque<String>,
    pub clear_credentials: bool,
    pub clear_terminal: bool,
    pub clear_callback: bool,
    pub input_subscriptions: Vec<Subscription>,
}

impl Session {
    fn new(environment: &str, instance_id: &str) -> Self {
        Self {
            environment: environment.to_owned(),
            instance_id: instance_id.to_owned(),
            auth: None,
            install: None,
            auth_stream: None,
            install_stream: None,
            auth_started: false,
            install_started: false,
            pending: None,
            auth_error: None,
            install_error: None,
            method_id: String::new(),
            method_menu: false,
            reveal_email: false,
            inputs_for: String::new(),
            credentials: Vec::new(),
            terminal: None,
            callback: None,
            terminal_queue: VecDeque::new(),
            clear_credentials: false,
            clear_terminal: false,
            clear_callback: false,
            input_subscriptions: Vec::new(),
        }
    }

    fn busy(&self) -> bool {
        self.pending.is_some()
    }
}

impl ProvidersPanel {
    pub(in crate::ui::settings) fn reset_setup(&mut self) {
        for session in self.setup_sessions.values() {
            if let Some(sender) = self.sender_for(&session.environment) {
                for token in [session.auth_stream, session.install_stream]
                    .into_iter()
                    .flatten()
                {
                    let _ = sender.try_send(Action::EndCall { token });
                }
            }
        }
        self.setup_sessions.clear();
        self.setup_tokens.clear();
    }

    fn environment_allows_providers(&self, environment: &str, cx: &App) -> bool {
        self.scope_allows_write(environment, cx)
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
                        && candidate
                            .permission
                            .grants(ScopeRequirement::ProvidersManage)
                })
    }

    pub(super) fn driver_allowed_for(&self, environment: &str, driver: &str) -> bool {
        self.environment_policy(environment)
            .is_none_or(|policy| policy.driver_allowed(driver))
    }

    pub(super) fn setup_action_allowed(
        &self,
        environment: &str,
        instance: &InstanceRow,
        cx: &App,
    ) -> bool {
        self.environment_allows_providers(environment, cx)
            && self.driver_allowed_for(environment, &instance.driver)
    }

    /// Starts the environment's auth/install streams for `instance` once. The streams follow the
    /// selected scope: `scope_changed` drops them so a late reply cannot reach a new scope.
    pub(super) fn ensure_setup_session(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        cx: &mut Context<Self>,
    ) {
        let stored = if environment == "primary" {
            self.base_of(instance)
        } else {
            self.environment_settings(environment)
                .map(|settings| model::base_instance(settings, &instance.id, &instance.driver))
                .unwrap_or_else(|| json!({"driver": instance.driver}))
        };
        let managed_codex =
            instance.driver == "codex" && stored["config"]["setupMode"].as_str() == Some("managed");
        let setup = instance.setup.as_ref();
        let legacy = setup.is_none();
        let needs_install = managed_codex
            || (!legacy
                && (instance.driver == "antigravity"
                    || setup.is_some_and(|setup| setup.can_install)));
        let needs_auth = !managed_codex
            && !legacy
            && (instance.driver == "antigravity"
                || setup.is_some_and(|setup| {
                    setup.can_install
                        || setup.can_authenticate
                        || (instance.driver == "acpRegistry" && instance.installed)
                }));
        if !(needs_auth || needs_install) || !self.environment_allows_providers(environment, cx) {
            return;
        }
        let key = setup_key(environment, &instance.id);
        if !self.setup_sessions.contains_key(&key) {
            self.setup_sessions
                .insert(key.clone(), Session::new(environment, &instance.id));
        }
        let (start_auth, start_install) = {
            let session = &self.setup_sessions[&key];
            (
                needs_auth && !session.auth_started,
                needs_install && !session.install_started,
            )
        };
        if start_auth {
            let token = self.send_scoped(
                environment,
                Call::ProviderAuthSubscribe,
                json!({"instanceId": instance.id}),
            );
            let session = self.setup_sessions.get_mut(&key).expect("session");
            session.auth_started = true;
            session.auth_stream = token;
            if let Some(token) = token {
                self.setup_tokens.insert(
                    token,
                    Token {
                        key: key.clone(),
                        kind: TokenKind::AuthStream,
                    },
                );
            } else {
                session.auth_error = Some("Could not reach the server.".to_owned());
            }
        }
        if start_install {
            let token = self.send_scoped(
                environment,
                Call::ProviderInstallSubscribe,
                json!({"instanceId": instance.id}),
            );
            let session = self.setup_sessions.get_mut(&key).expect("session");
            session.install_started = true;
            session.install_stream = token;
            if let Some(token) = token {
                self.setup_tokens.insert(
                    token,
                    Token {
                        key,
                        kind: TokenKind::InstallStream,
                    },
                );
            } else {
                session.install_error = Some("Could not reach the server.".to_owned());
            }
        }
    }

    fn send_scoped(&mut self, environment: &str, call: Call, payload: Value) -> Option<u64> {
        let sender = self.sender_for(environment)?;
        let token = self.next_token;
        self.next_token += 1;
        sender
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .ok()
            .map(|()| token)
    }

    fn setup_session_for(&self, environment: &str, instance_id: &str) -> Option<&Session> {
        self.setup_sessions
            .get(&setup_key(environment, instance_id))
    }

    fn setup_session_for_mut(
        &mut self,
        environment: &str,
        instance_id: &str,
    ) -> Option<&mut Session> {
        self.setup_sessions
            .get_mut(&setup_key(environment, instance_id))
    }

    pub(super) fn on_setup_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some(registered) = self.setup_tokens.get(&token).cloned() else {
            return;
        };
        let key = registered.key;
        let Some(session) = self.setup_sessions.get(&key) else {
            self.setup_tokens.remove(&token);
            return;
        };
        let environment = session.environment.clone();
        match registered.kind {
            TokenKind::AuthStream => match event {
                CallEvent::Progress(value) => {
                    if let Ok(state) = serde_json::from_value::<AuthState>(value) {
                        let succeeded = state.phase == "succeeded";
                        if let Some(session) = self.setup_sessions.get_mut(&key) {
                            session.auth = Some(state);
                            session.auth_error = None;
                        }
                        if succeeded {
                            self.refresh_providers(&environment, cx);
                        }
                        cx.notify();
                    }
                }
                CallEvent::Done(_) => {
                    if let Some(session) = self.setup_sessions.get_mut(&key) {
                        session.auth_stream = None;
                    }
                    self.setup_tokens.remove(&token);
                }
                CallEvent::Failed(message) => {
                    if let Some(session) = self.setup_sessions.get_mut(&key) {
                        session.auth_stream = None;
                        session.auth_error = Some(message);
                    }
                    self.setup_tokens.remove(&token);
                    cx.notify();
                }
            },
            TokenKind::InstallStream => match event {
                CallEvent::Progress(value) => {
                    if let Ok(state) = serde_json::from_value::<InstallState>(value)
                        && let Some(session) = self.setup_sessions.get_mut(&key)
                    {
                        session.install = Some(state);
                        session.install_error = None;
                        cx.notify();
                    }
                }
                CallEvent::Done(_) => {
                    if let Some(session) = self.setup_sessions.get_mut(&key) {
                        session.install_stream = None;
                    }
                    self.setup_tokens.remove(&token);
                }
                CallEvent::Failed(message) => {
                    if let Some(session) = self.setup_sessions.get_mut(&key) {
                        session.install_stream = None;
                        session.install_error = Some(message);
                    }
                    self.setup_tokens.remove(&token);
                    cx.notify();
                }
            },
            TokenKind::AuthCommand(command) | TokenKind::InstallCommand(command) => {
                if matches!(event, CallEvent::Progress(_)) {
                    return;
                }
                self.setup_tokens.remove(&token);
                let matches_pending = self
                    .setup_sessions
                    .get(&key)
                    .and_then(|session| session.pending.as_ref())
                    .is_some_and(|pending| pending.token == token);
                if let Some(session) = self.setup_sessions.get_mut(&key)
                    && matches_pending
                {
                    session.pending = None;
                }
                match event {
                    CallEvent::Done(value) => {
                        if matches!(
                            command,
                            SetupCommand::AuthStart
                                | SetupCommand::AuthRespond { .. }
                                | SetupCommand::AuthComplete
                                | SetupCommand::AuthCancel
                                | SetupCommand::AuthLogout
                                | SetupCommand::Terminal
                        ) {
                            if let Ok(state) = serde_json::from_value::<AuthState>(value) {
                                let succeeded = state.phase == "succeeded";
                                if let Some(session) = self.setup_sessions.get_mut(&key) {
                                    session.auth = Some(state);
                                    session.auth_error = None;
                                }
                                if succeeded {
                                    self.refresh_providers(&environment, cx);
                                }
                            }
                        } else if let Ok(state) = serde_json::from_value::<InstallState>(value)
                            && let Some(session) = self.setup_sessions.get_mut(&key)
                        {
                            session.install = Some(state);
                            session.install_error = None;
                        }
                        if let SetupCommand::AuthRespond {
                            open_url: Some(url),
                        } = &command
                        {
                            cx.open_url(url);
                        }
                        if matches!(&command, SetupCommand::AuthComplete)
                            && let Some(session) = self.setup_sessions.get_mut(&key)
                        {
                            session.clear_callback = true;
                        }
                        if matches!(&command, SetupCommand::AuthRespond { .. })
                            && let Some(session) = self.setup_sessions.get_mut(&key)
                        {
                            session.clear_credentials = true;
                        }
                        if matches!(&command, SetupCommand::Terminal) {
                            self.finish_terminal_chunk(&key, true, cx);
                        }
                        if matches!(&command, SetupCommand::AuthLogout) {
                            self.refresh_providers(&environment, cx);
                        }
                    }
                    CallEvent::Failed(message) => {
                        if let Some(session) = self.setup_sessions.get_mut(&key) {
                            if matches!(
                                command,
                                SetupCommand::InstallStart
                                    | SetupCommand::InstallCancel
                                    | SetupCommand::InstallRemove
                            ) {
                                session.install_error = Some(message);
                            } else {
                                session.auth_error = Some(message);
                            }
                        }
                        if matches!(&command, SetupCommand::Terminal) {
                            self.finish_terminal_chunk(&key, false, cx);
                        }
                    }
                    CallEvent::Progress(_) => {}
                }
                cx.notify();
            }
        }
    }

    fn finish_terminal_chunk(&mut self, key: &str, sent: bool, cx: &mut Context<Self>) {
        let next = {
            let Some(session) = self.setup_sessions.get_mut(key) else {
                return;
            };
            if !sent {
                session.terminal_queue.clear();
                session.auth_error =
                    Some("The provider sign-in terminal is no longer available.".to_owned());
                return;
            }
            match session.terminal_queue.pop_front() {
                Some(next) => Some(next),
                None => {
                    session.clear_terminal = true;
                    None
                }
            }
        };
        if let Some(next) = next {
            self.send_terminal_chunk(key, next, cx);
        }
    }

    fn send_terminal_chunk(&mut self, key: &str, data: String, cx: &mut Context<Self>) {
        let Some(session) = self.setup_sessions.get(key) else {
            return;
        };
        let Some(state) = session.auth.as_ref() else {
            return;
        };
        let (Some(flow_id), Some(interaction)) = (&state.flow_id, state.interaction.as_ref())
        else {
            return;
        };
        if !matches!(interaction, AuthInteraction::Terminal { .. }) {
            return;
        }
        let payload = json!({
            "instanceId": session.instance_id,
            "flowId": flow_id,
            "interactionId": interaction.id(),
            "response": {"type": "terminal", "data": data, "binary": false},
        });
        self.begin_setup_command(
            key,
            SetupCommand::Terminal,
            "Sending terminal input".to_owned(),
            Call::ProviderAuthRespond,
            payload,
            cx,
        );
    }

    fn begin_setup_command(
        &mut self,
        key: &str,
        command: SetupCommand,
        label: String,
        call: Call,
        payload: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.setup_sessions.get(key) else {
            return;
        };
        if session.pending.is_some() {
            return;
        }
        let environment = session.environment.clone();
        let Some(instance) = self
            .environment_instances(&environment)
            .and_then(|instances| instances.iter().find(|row| row.id == session.instance_id))
            .cloned()
        else {
            return;
        };
        if !self.setup_action_allowed(&environment, &instance, cx) {
            return;
        }
        let Some(token) = self.send_scoped(&environment, call, payload) else {
            if let Some(session) = self.setup_sessions.get_mut(key) {
                if matches!(
                    command,
                    SetupCommand::InstallStart
                        | SetupCommand::InstallCancel
                        | SetupCommand::InstallRemove
                ) {
                    session.install_error = Some("Could not reach the server.".to_owned());
                } else {
                    session.auth_error = Some("Could not reach the server.".to_owned());
                }
            }
            cx.notify();
            return;
        };
        let kind = if matches!(
            command,
            SetupCommand::InstallStart | SetupCommand::InstallCancel | SetupCommand::InstallRemove
        ) {
            TokenKind::InstallCommand(command.clone())
        } else {
            TokenKind::AuthCommand(command.clone())
        };
        self.setup_tokens.insert(
            token,
            Token {
                key: key.to_owned(),
                kind,
            },
        );
        if let Some(session) = self.setup_sessions.get_mut(key) {
            session.pending = Some(Pending {
                token,
                command,
                label,
            });
            session.auth_error = None;
            session.install_error = None;
        }
        cx.notify();
    }

    fn start_auth(&mut self, environment: &str, instance_id: &str, cx: &mut Context<Self>) {
        let key = setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get(&key) else {
            return;
        };
        if session.busy() {
            return;
        }
        let mut payload = json!({"instanceId": instance_id, "callbackMode": "server"});
        let method_id = session.method_id.clone();
        if !method_id.is_empty()
            && session
                .auth
                .as_ref()
                .and_then(|auth| auth.methods.as_ref())
                .is_some_and(|methods| methods.iter().any(|method| method.id == method_id))
        {
            payload["methodId"] = json!(method_id);
        }
        self.begin_setup_command(
            &key,
            SetupCommand::AuthStart,
            "Starting sign-in".to_owned(),
            Call::ProviderAuthStart,
            payload,
            cx,
        );
    }

    fn cancel_setup_auth(&mut self, environment: &str, instance_id: &str, cx: &mut Context<Self>) {
        let key = setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get(&key) else {
            return;
        };
        let Some(flow_id) = session.auth.as_ref().and_then(|auth| auth.flow_id.clone()) else {
            return;
        };
        let payload = json!({"instanceId": instance_id, "flowId": flow_id});
        self.begin_setup_command(
            &key,
            SetupCommand::AuthCancel,
            "Cancelling sign-in".to_owned(),
            Call::ProviderAuthCancel,
            payload,
            cx,
        );
    }

    pub(super) fn logout_auth(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = setup_key(environment, instance_id);
        let payload = json!({"instanceId": instance_id});
        self.begin_setup_command(
            &key,
            SetupCommand::AuthLogout,
            "Signing out".to_owned(),
            Call::ProviderAuthLogout,
            payload,
            cx,
        );
    }

    fn open_setup_auth_url(
        &mut self,
        environment: &str,
        instance_id: &str,
        copy: bool,
        cx: &mut Context<Self>,
    ) {
        let key = setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get(&key) else {
            return;
        };
        if session.busy() {
            return;
        }
        let Some(url) = session
            .auth
            .as_ref()
            .and_then(AuthState::url)
            .map(str::to_owned)
        else {
            return;
        };
        if !valid_web_url(&url) {
            if let Some(session) = self.setup_sessions.get_mut(&key) {
                session.auth_error = Some(
                    "This sign-in link is not a web address, so it was not opened.".to_owned(),
                );
            }
            cx.notify();
            return;
        }
        let consent = session.auth.as_ref().is_some_and(|state| {
            matches!(
                &state.interaction,
                Some(AuthInteraction::Browser {
                    requires_consent: true,
                    ..
                })
            )
        });
        if copy {
            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
        }
        if consent {
            let Some(state) = session.auth.as_ref() else {
                return;
            };
            let (Some(flow_id), Some(interaction)) = (&state.flow_id, state.interaction.as_ref())
            else {
                return;
            };
            let payload = json!({
                "instanceId": instance_id,
                "flowId": flow_id,
                "interactionId": interaction.id(),
                "response": {"type": "browser", "action": "accept"},
            });
            self.begin_setup_command(
                &key,
                SetupCommand::AuthRespond {
                    open_url: (!copy).then_some(url),
                },
                "Continuing sign-in".to_owned(),
                Call::ProviderAuthRespond,
                payload,
                cx,
            );
        } else if !copy {
            cx.open_url(&url);
        }
    }

    fn complete_setup_callback(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get(&key) else {
            return;
        };
        let Some(state) = session.auth.as_ref() else {
            return;
        };
        let Some(flow_id) = state.flow_id.clone() else {
            return;
        };
        let Some(callback) = session.callback.as_ref() else {
            return;
        };
        let callback_url = callback.read(cx).value().trim().to_owned();
        if callback_url.is_empty() {
            return;
        }
        let payload = json!({
            "instanceId": instance_id,
            "flowId": flow_id,
            "callbackUrl": callback_url,
        });
        self.begin_setup_command(
            &key,
            SetupCommand::AuthComplete,
            "Completing sign-in".to_owned(),
            Call::ProviderAuthComplete,
            payload,
            cx,
        );
    }

    fn submit_credentials(&mut self, environment: &str, instance_id: &str, cx: &mut Context<Self>) {
        let key = setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get(&key) else {
            return;
        };
        let Some(state) = session.auth.as_ref() else {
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
        for (name, input) in &session.credentials {
            values.insert(name.clone(), json!(input.read(cx).value().to_string()));
        }
        let payload = json!({
            "instanceId": instance_id,
            "flowId": flow_id,
            "interactionId": interaction.id(),
            "response": {"type": "credentials", "values": values},
        });
        self.begin_setup_command(
            &key,
            SetupCommand::AuthRespond { open_url: None },
            "Connecting".to_owned(),
            Call::ProviderAuthRespond,
            payload,
            cx,
        );
    }

    fn submit_terminal(&mut self, environment: &str, instance_id: &str, cx: &mut Context<Self>) {
        let key = setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get_mut(&key) else {
            return;
        };
        if session.busy() {
            return;
        }
        let Some(input) = session.terminal.as_ref() else {
            return;
        };
        let data = input.read(cx).value().to_string();
        if data.is_empty() {
            return;
        }
        let units: Vec<u16> = data.encode_utf16().collect();
        session.terminal_queue = units.chunks(4_096).map(String::from_utf16_lossy).collect();
        if let Some(first) = session.terminal_queue.pop_front() {
            self.send_terminal_chunk(&key, first, cx);
        }
    }

    fn start_install(&mut self, environment: &str, instance_id: &str, cx: &mut Context<Self>) {
        let key = setup_key(environment, instance_id);
        let payload = json!({"instanceId": instance_id});
        self.begin_setup_command(
            &key,
            SetupCommand::InstallStart,
            "Starting installation".to_owned(),
            Call::ProviderInstallStart,
            payload,
            cx,
        );
    }

    fn cancel_install(&mut self, environment: &str, instance_id: &str, cx: &mut Context<Self>) {
        let key = setup_key(environment, instance_id);
        let Some(operation_id) = self
            .setup_sessions
            .get(&key)
            .and_then(|session| session.install.as_ref())
            .and_then(|install| install.operation_id.clone())
        else {
            return;
        };
        let payload = json!({"instanceId": instance_id, "operationId": operation_id});
        self.begin_setup_command(
            &key,
            SetupCommand::InstallCancel,
            "Cancelling installation".to_owned(),
            Call::ProviderInstallCancel,
            payload,
            cx,
        );
    }

    pub(super) fn remove_install(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = setup_key(environment, instance_id);
        let payload = json!({"instanceId": instance_id});
        self.begin_setup_command(
            &key,
            SetupCommand::InstallRemove,
            "Removing runtime".to_owned(),
            Call::ProviderInstallRemove,
            payload,
            cx,
        );
    }

    fn retry_setup(&mut self, environment: &str, instance_id: &str, cx: &mut Context<Self>) {
        let key = setup_key(environment, instance_id);
        let sender = self.sender_for(environment);
        if let Some(session) = self.setup_sessions.get_mut(&key) {
            for token in [session.auth_stream.take(), session.install_stream.take()]
                .into_iter()
                .flatten()
            {
                self.setup_tokens.remove(&token);
                if let Some(sender) = &sender {
                    let _ = sender.try_send(Action::EndCall { token });
                }
            }
            session.auth_started = false;
            session.install_started = false;
            session.auth_error = None;
            session.install_error = None;
        }
        let Some(instance) = self
            .environment_instances(environment)
            .and_then(|instances| instances.iter().find(|row| row.id == instance_id))
            .cloned()
        else {
            return;
        };
        self.ensure_setup_session(environment, &instance, cx);
        cx.notify();
    }

    fn ensure_setup_inputs(
        &mut self,
        environment: &str,
        instance_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session_key = setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get(&session_key) else {
            return;
        };
        if session.clear_credentials {
            for (_, input) in &session.credentials {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        if session.clear_terminal
            && let Some(input) = &session.terminal
        {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if session.clear_callback
            && let Some(input) = &session.callback
        {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if let Some(session) = self.setup_sessions.get_mut(&session_key) {
            session.clear_credentials = false;
            session.clear_terminal = false;
            session.clear_callback = false;
        }
        let key = Self::setup_auth_inputs_key(
            self.setup_sessions
                .get(&session_key)
                .and_then(|session| session.auth.as_ref()),
        );
        if self
            .setup_sessions
            .get(&session_key)
            .is_some_and(|session| session.inputs_for == key)
        {
            return;
        }
        let session = &self.setup_sessions[&session_key];
        let interaction = session
            .auth
            .as_ref()
            .and_then(|state| state.interaction.clone());
        let mut credentials = Vec::new();
        let mut terminal = None;
        let mut callback = None;
        let mut subscriptions = Vec::new();
        match interaction.as_ref() {
            Some(AuthInteraction::Credentials { fields, .. }) => {
                for spec in fields {
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder(&spec.label));
                    if spec.secret {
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
                    credentials.push((spec.name.clone(), input));
                }
            }
            Some(AuthInteraction::Terminal { .. }) => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a response"));
                input.update(cx, |state, cx| state.set_masked(true, window, cx));
                let env = environment.to_owned();
                let id = instance_id.to_owned();
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |this, _, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.submit_terminal(&env, &id, cx);
                        }
                    },
                ));
                terminal = Some(input);
            }
            _ => {
                let show_callback = session.auth.as_ref().is_some_and(|state| {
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
                    let input = cx.new(|cx| {
                        InputState::new(window, cx).placeholder("Paste the code or callback URL")
                    });
                    input.update(cx, |state, cx| state.set_masked(true, window, cx));
                    let env = environment.to_owned();
                    let id = instance_id.to_owned();
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        move |this, _, event: &InputEvent, _, cx| {
                            if matches!(event, InputEvent::PressEnter { .. }) {
                                this.complete_setup_callback(&env, &id, cx);
                            }
                        },
                    ));
                    callback = Some(input);
                }
            }
        }
        if let Some(session) = self.setup_sessions.get_mut(&session_key) {
            session.credentials = credentials;
            session.terminal = terminal;
            session.callback = callback;
            session.inputs_for = key;
            session.input_subscriptions = subscriptions;
        }
    }

    fn setup_auth_inputs_key(state: Option<&AuthState>) -> String {
        let Some(state) = state else {
            return String::new();
        };
        let flow = state.flow_id.as_deref().unwrap_or("");
        match state.interaction.as_ref() {
            Some(AuthInteraction::Browser { id, .. }) => format!("browser:{flow}:{id}"),
            Some(AuthInteraction::DeviceCode { id, .. }) => format!("device:{flow}:{id}"),
            Some(AuthInteraction::Terminal { id, .. }) => format!("terminal:{flow}:{id}"),
            Some(AuthInteraction::Credentials { id, .. }) => format!("credentials:{flow}:{id}"),
            None => format!("none:{flow}:{:?}", state.authorization_url),
        }
    }

    fn auth_account_description(
        &self,
        environment_label: &str,
        instance: &InstanceRow,
        session: Option<&Session>,
    ) -> String {
        let auth = session.and_then(|session| session.auth.as_ref());
        let active = auth.is_some_and(AuthState::active);
        let signed_in = instance.auth.status == "authenticated"
            || (instance.auth.status == "unknown"
                && auth.is_some_and(|auth| auth.phase == "succeeded"));
        if active {
            return match auth.map(|auth| auth.phase.as_str()) {
                Some("starting") => {
                    auth.and_then(|auth| auth.message.clone())
                        .unwrap_or_else(|| {
                            if uses_credentials(instance) {
                                "Connecting...".to_owned()
                            } else {
                                "Starting sign-in...".to_owned()
                            }
                        })
                }
                Some("verifying") => {
                    if uses_credentials(instance) {
                        "Checking credentials and loading models...".to_owned()
                    } else {
                        "Checking your account...".to_owned()
                    }
                }
                _ => match auth.and_then(|auth| auth.interaction.as_ref()) {
                    Some(AuthInteraction::Terminal { .. }) => {
                        "Complete sign-in in the terminal below.".to_owned()
                    }
                    Some(AuthInteraction::Credentials { .. }) => {
                        "Enter your credentials below.".to_owned()
                    }
                    _ => "Finish signing in in your browser.".to_owned(),
                },
            };
        }
        if signed_in {
            return "Signed in.".to_owned();
        }
        if instance.driver == "acpRegistry" && auth.is_none() {
            return "Discovering sign-in methods...".to_owned();
        }
        let methods = auth.and_then(|auth| auth.methods.as_ref());
        if methods.is_some_and(|methods| instance.driver == "acpRegistry" && methods.is_empty())
            || instance
                .setup
                .as_ref()
                .is_some_and(|setup| !setup.can_authenticate)
        {
            return "No in-app sign-in advertised. Follow the provider's docs to finish setup."
                .to_owned();
        }
        if uses_credentials(instance) {
            format!("Connect on {environment_label}.")
        } else {
            format!("Sign in on {environment_label}.")
        }
    }

    fn enable_lock_for(&self, environment: &str, instance: &InstanceRow) -> Option<String> {
        self.environment_policy(environment).and_then(|policy| {
            policy.disallowed_reason(
                &instance.driver,
                &crate::providers::driver_label(&instance.driver),
            )
        })
    }

    fn enable_instance_for(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self
            .environment_instances(environment)
            .and_then(|instances| instances.iter().find(|row| row.id == instance_id))
            .cloned()
        else {
            return;
        };
        if !self.setup_action_allowed(environment, &instance, cx)
            || self.enable_lock_for(environment, &instance).is_some()
        {
            return;
        }
        let Some(settings) = self.environment_settings(environment).cloned() else {
            return;
        };
        let mut stored = model::base_instance(&settings, instance_id, &instance.driver);
        if let Some(object) = stored.as_object_mut() {
            object.insert("enabled".into(), json!(true));
        }
        if environment == "primary" {
            let _ = self.write(instance_id, stored, cx);
        } else {
            let _ = self.write_linked_instance(
                environment,
                instance_id,
                stored,
                Default::default(),
                cx,
            );
        }
    }

    fn dedicated_setup_rows(
        &mut self,
        instance: &InstanceRow,
        editable: bool,
        locks: Option<&ManagedInstanceLocks>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let stored = self.base_of(instance);
        self.setup_fields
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
                    field.set_check_access(
                        self.secret_check_supported,
                        self.can_check_secret_source(cx),
                        cx,
                    );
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
            .collect()
    }

    pub(super) fn setup_section(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        editable: bool,
        include_dedicated: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let stored = if environment == "primary" {
            self.base_of(instance)
        } else {
            self.environment_settings(environment)
                .map(|settings| model::base_instance(settings, &instance.id, &instance.driver))
                .unwrap_or_else(|| json!({"driver": instance.driver}))
        };
        let managed_codex =
            instance.driver == "codex" && stored["config"]["setupMode"].as_str() == Some("managed");
        if managed_codex {
            return None;
        }
        let setup = instance.setup.clone();
        let is_antigravity = instance.driver == "antigravity";
        let full_setup =
            is_antigravity || (editable && setup.as_ref().is_some_and(|setup| setup.can_install));
        let auth_only = editable
            && !full_setup
            && setup.as_ref().is_some_and(|setup| {
                setup.can_authenticate || (instance.driver == "acpRegistry" && instance.installed)
            });
        let has_dedicated = include_dedicated && !self.setup_fields.is_empty();
        if !full_setup && !auth_only && !has_dedicated {
            return None;
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if full_setup {
            let label = self.ctx(cx).label;
            let enable = (!instance.enabled && editable).then(|| {
                let id = instance.id.clone();
                let env = environment.to_owned();
                let view = cx.entity();
                button(
                    SharedString::from(format!("provider-setup-enable-{}", instance.id)),
                    Variant::Outline,
                    true,
                    cx,
                )
                .h(px(24.))
                .px(px(7.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(format!("Enable {}", instance.mark.display_name))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-setup-enable-{id}")
                })
                .on_click(move |_, _, cx| {
                    let id = id.clone();
                    let env = env.clone();
                    view.update(cx, |this, cx| this.enable_instance_for(&env, &id, cx));
                })
                .into_any_element()
            });
            let control = v_flex()
                .gap_1()
                .items_end()
                .child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(label),
                )
                .children(enable)
                .into_any_element();
            rows.push(
                row(
                    tr("Environment"),
                    tr("Device that runs this provider."),
                    None,
                    control,
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
            if !editable {
                rows.push(
                    row(
                        tr("Setup unavailable"),
                        tr("Provider setup is read-only."),
                        None,
                        div().into_any_element(),
                        self.wide,
                        cx,
                    )
                    .debug_selector(|| "provider-setup-unavailable".to_owned())
                    .into_any_element(),
                );
                return Some(section(tr("Setup"), flat_group(rows, cx)).into_any_element());
            }
            if setup.is_none() {
                rows.push(
                    div()
                        .debug_selector(|| "provider-setup-update-required".to_owned())
                        .child(row(
                            tr("Update required"),
                            format!(
                                "Update this environment to manage {}.",
                                instance.mark.display_name
                            ),
                            None,
                            div().into_any_element(),
                            self.wide,
                            cx,
                        ))
                        .into_any_element(),
                );
                return Some(section(tr("Setup"), flat_group(rows, cx)).into_any_element());
            }
            rows.push(self.install_row(environment, instance, window, cx));
        }
        if has_dedicated {
            let locks = self.locks(&instance.driver);
            rows.extend(self.dedicated_setup_rows(instance, editable, locks.as_ref(), window, cx));
        }
        if (full_setup || auth_only) && setup.is_some() {
            rows.extend(self.authentication_rows(environment, instance, editable, window, cx));
        }
        if rows.is_empty() {
            return None;
        }
        Some(section(tr("Setup"), flat_group(rows, cx)).into_any_element())
    }

    fn install_status(
        &self,
        instance: &InstanceRow,
        install: Option<&InstallState>,
        uses_custom_binary: bool,
        enabled: bool,
    ) -> String {
        let name = &instance.mark.display_name;
        let installed = instance.installed
            || (!uses_custom_binary
                && install.is_some_and(|install| install.installed_version.is_some()));
        match install {
            None => format!("Checking {name}."),
            Some(install) => match install.phase.as_str() {
                "downloading" => match install.total_bytes {
                    None => format!(
                        "Downloading {:.1} MB.",
                        install.downloaded_bytes as f64 / 1_000_000.
                    ),
                    Some(total) => format!(
                        "Downloading {:.1} MB of {:.1} MB.",
                        install.downloaded_bytes as f64 / 1_000_000.0,
                        total as f64 / 1_000_000.
                    ),
                },
                "extracting" => format!("Extracting {name}."),
                "verifying" => format!("Checking {name}."),
                _ if installed => "Installed.".to_owned(),
                _ if uses_custom_binary => {
                    if enabled {
                        format!("The configured {name} binary is unavailable.")
                    } else {
                        format!("The configured {name} binary has not been checked.")
                    }
                }
                _ => match install.total_bytes {
                    Some(total) => format!("{} MB download.", (total as f64 / 1_000_000.).ceil()),
                    None => "Not installed.".to_owned(),
                },
            },
        }
    }

    fn install_row(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = setup_key(environment, &instance.id);
        let session = self.setup_sessions.get(&key);
        let install = session.and_then(|session| session.install.clone());
        let auth_active = session
            .and_then(|session| session.auth.as_ref())
            .is_some_and(AuthState::active);
        let pending = session.and_then(|session| session.pending.clone());
        let busy = pending.is_some();
        let query_error = session
            .is_some_and(|session| session.auth_error.is_some() || session.install_error.is_some());
        let uses_custom_binary = instance.driver == "antigravity"
            && self
                .environment_settings(environment)
                .and_then(|settings| {
                    let stored = model::base_instance(settings, &instance.id, &instance.driver);
                    stored["config"]["binaryPath"]
                        .as_str()
                        .map(|path| !path.trim().is_empty())
                })
                .unwrap_or(false);
        let installed = instance.installed
            || (!uses_custom_binary
                && install
                    .as_ref()
                    .is_some_and(|install| install.installed_version.is_some()));
        let active = install.as_ref().is_some_and(InstallState::active);
        let can_install = instance
            .setup
            .as_ref()
            .is_some_and(|setup| setup.can_install);
        let managed_runtime = instance.driver == "antigravity";
        let mut notes = v_flex().gap_1();
        if uses_custom_binary {
            notes = notes.child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(tr(
                        "Uses the custom binary path below. Installation keeps that path.",
                    )),
            );
        }
        if !installed && !can_install && !uses_custom_binary {
            notes = notes.child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(
                        tr("Automatic installation unavailable. Set a binary path or use another environment."),
                    ),
            );
        }
        let status = self.install_status(
            instance,
            install.as_ref(),
            uses_custom_binary,
            instance.enabled,
        );
        let mut control = v_flex().w(px(288.)).gap_1().child(
            div()
                .text_xs()
                .text_color(Tokens::of(cx).muted_foreground)
                .child(status.clone())
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-install-status-{id}")
                }),
        );
        if let Some(install) = install.as_ref() {
            if install.phase == "downloading"
                && let Some(total) = install.total_bytes
                && total > 0
            {
                let fraction = (install.downloaded_bytes as f64 / total as f64).clamp(0., 1.);
                control = control.child(
                    div()
                        .h(px(4.))
                        .rounded_full()
                        .bg(Tokens::of(cx).muted)
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(fraction as f32))
                                .rounded_full()
                                .bg(Tokens::of(cx).primary),
                        ),
                );
            }
            if !active
                && let Some(message) = install.message.as_ref()
                && message != &status
            {
                control = control.child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(message.clone()),
                );
            }
        }
        let mut buttons = h_flex().gap_2().justify_end();
        if install.as_ref().is_some_and(|install| install.can_remove) && !active {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            buttons = buttons.child(
                icon_button(
                    SharedString::from(format!("provider-install-remove-{}", instance.id)),
                    Variant::GhostDestructive,
                    !busy && !query_error && !auth_active,
                    cx,
                )
                .size(px(24.))
                .tooltip(tooltip("Remove downloaded runtime".to_owned()))
                .child(Icon::new(Icons::Trash).size(px(12.)))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-install-remove-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.confirm = Some(Confirm {
                            id: id.clone(),
                            action: ConfirmAction::RemoveRuntime {
                                environment: env,
                                instance_id: id,
                            },
                        });
                        cx.notify();
                    });
                })
                .into_any_element(),
            );
        }
        if active
            && install
                .as_ref()
                .and_then(|install| install.operation_id.as_ref())
                .is_some()
        {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            buttons = buttons.child(
                button(
                    SharedString::from(format!("provider-install-cancel-{}", instance.id)),
                    Variant::Outline,
                    !busy && !query_error,
                    cx,
                )
                .h(px(24.))
                .px(px(7.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(tr("Cancel installation"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-install-cancel-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.cancel_install(&env, &id, cx));
                })
                .into_any_element(),
            );
        } else if !active
            && can_install
            && !uses_custom_binary
            && (managed_runtime
                || !installed
                || (install
                    .as_ref()
                    .is_some_and(|install| install.installed_version.is_some())
                    && instance.driver != "claudeAgent"
                    && instance.driver != "codex"))
        {
            let label = if let Some(installed_version) = install
                .as_ref()
                .and_then(|install| install.installed_version.as_ref())
            {
                match install
                    .as_ref()
                    .and_then(|install| install.version.as_ref())
                {
                    Some(version) if version != installed_version => {
                        format!("Update {}", instance.mark.display_name)
                    }
                    _ => format!("Reinstall {}", instance.mark.display_name),
                }
            } else if install
                .as_ref()
                .is_some_and(|install| matches!(install.phase.as_str(), "failed" | "cancelled"))
            {
                "Retry installation".to_owned()
            } else if installed {
                "Install managed runtime".to_owned()
            } else {
                format!("Install {}", instance.mark.display_name)
            };
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            buttons = buttons.child(
                button(
                    SharedString::from(format!("provider-install-start-{}", instance.id)),
                    Variant::Outline,
                    !busy && !query_error && !auth_active,
                    cx,
                )
                .h(px(24.))
                .px(px(7.))
                .text_size(px(12.))
                .line_height(px(16.))
                .when(busy, |button| {
                    button.child(spinner(12., Tokens::of(cx).muted_foreground))
                })
                .child(label)
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-install-start-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.start_install(&env, &id, cx));
                })
                .into_any_element(),
            );
        }
        control = control.child(buttons);
        let mut description = v_flex()
            .gap_1()
            .child(format!(
                "Install and manage {}.",
                instance.mark.display_name
            ))
            .child(notes);
        if let Some(pending) = pending.as_ref()
            && matches!(
                pending.command,
                SetupCommand::InstallStart
                    | SetupCommand::InstallCancel
                    | SetupCommand::InstallRemove
            )
        {
            description = description.child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(pending.label.clone()),
            );
        }
        row(
            tr("Runtime"),
            description,
            None,
            control.into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }

    fn authentication_rows(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.ensure_setup_inputs(environment, &instance.id, window, cx);
        let key = setup_key(environment, &instance.id);
        let session = self.setup_sessions.get(&key);
        let auth = session.and_then(|session| session.auth.clone());
        let auth_error = session.and_then(|session| session.auth_error.clone());
        let install_error = session.and_then(|session| session.install_error.clone());
        let pending = session.and_then(|session| session.pending.clone());
        let busy = pending.is_some();
        let method_id = session
            .map(|session| session.method_id.clone())
            .unwrap_or_default();
        let reveal_email = session.is_some_and(|session| session.reveal_email);
        let active = auth.as_ref().is_some_and(AuthState::active);
        let signed_in = instance.auth.status == "authenticated"
            || (instance.auth.status == "unknown"
                && auth.as_ref().is_some_and(|auth| auth.phase == "succeeded"));
        let methods = auth
            .as_ref()
            .and_then(|auth| auth.methods.clone())
            .unwrap_or_default();
        let is_discovering = instance.driver == "acpRegistry"
            && !active
            && !signed_in
            && auth_error.is_none()
            && auth
                .as_ref()
                .and_then(|auth| auth.methods.as_ref())
                .is_none();
        let needs_external_setup = !active
            && !signed_in
            && (instance
                .setup
                .as_ref()
                .is_some_and(|setup| !setup.can_authenticate)
                || (instance.driver == "acpRegistry"
                    && auth
                        .as_ref()
                        .and_then(|auth| auth.methods.as_ref())
                        .is_some_and(|methods| methods.is_empty())));
        let account_description = if signed_in
            && !active
            && instance
                .auth
                .email
                .as_deref()
                .is_some_and(|email| !email.trim().is_empty())
        {
            let email = instance.auth.email.clone().unwrap_or_default();
            let shown = if reveal_email {
                email
            } else {
                crate::settings_source_control::redacted(&email)
            };
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            div()
                .id(SharedString::from(format!(
                    "provider-auth-email-{}",
                    instance.id
                )))
                .cursor_pointer()
                .child(format!("Signed in as {shown}."))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-auth-email-{id}")
                })
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(session) = this.setup_session_for_mut(&env, &id) {
                            session.reveal_email = !session.reveal_email;
                        }
                        cx.notify();
                    });
                })
                .into_any_element()
        } else {
            let label = self.ctx(cx).label;
            div()
                .child(self.auth_account_description(&label, instance, session))
                .into_any_element()
        };
        let status = auth
            .as_ref()
            .filter(|auth| matches!(auth.phase.as_str(), "failed" | "cancelled"))
            .and_then(|auth| auth.message.clone());
        let mut controls = h_flex().flex_wrap().gap_1().items_center();
        let disabled = !editable || busy || auth_error.is_some() || is_discovering;
        if !active && methods.len() > 1 {
            let current = methods
                .iter()
                .find(|method| method.id == method_id)
                .map(|method| method.name.clone())
                .unwrap_or_else(|| "Provider default".to_owned());
            let trigger = h_flex()
                .min_h(px(28.))
                .items_center()
                .gap_2()
                .px_2()
                .rounded(px(8.))
                .border_1()
                .border_color(Tokens::of(cx).input)
                .bg(Tokens::of(cx).background)
                .text_size(px(12.))
                .when(disabled, |trigger| trigger.opacity(0.64))
                .child(div().min_w_0().truncate().child(current))
                .child(
                    Icon::new(Icons::ChevronDown)
                        .size(px(14.))
                        .text_color(Tokens::of(cx).muted_foreground),
                );
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            let open = session.is_some_and(|session| session.method_menu);
            let options = methods.clone();
            let method_select = Popover::new(SharedString::from(format!(
                "provider-auth-method-{}",
                instance.id
            )))
            .anchor(Anchor::TopLeft)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change({
                let env = env.clone();
                let id = id.clone();
                let view = view.clone();
                move |opened, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(session) = this.setup_session_for_mut(&env, &id) {
                            session.method_menu = *opened;
                        }
                        cx.notify();
                    });
                }
            })
            .trigger(PopTrigger::new(
                div()
                    .debug_selector({
                        let id = instance.id.clone();
                        move || format!("provider-auth-method-{id}")
                    })
                    .child(trigger),
            ))
            .content(move |_, _, cx| {
                let theme = Tokens::of(cx);
                let mut items = vec![(String::new(), "Provider default".to_owned())];
                items.extend(
                    options
                        .iter()
                        .map(|method| (method.id.clone(), method.name.clone())),
                );
                popup_shell(cx).children(items.into_iter().enumerate().map(
                    |(index, (value, label))| {
                        let view = view.clone();
                        let env = env.clone();
                        let id = id.clone();
                        let chosen = value == method_id;
                        div()
                            .id(SharedString::from(format!(
                                "provider-auth-method-option-{index}"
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
                            .child(label)
                            .debug_selector(move || format!("provider-auth-method-option-{index}"))
                            .on_click(move |_, _, cx| {
                                let value = value.clone();
                                view.update(cx, |this, cx| {
                                    if let Some(session) = this.setup_session_for_mut(&env, &id) {
                                        session.method_id = value;
                                        session.method_menu = false;
                                    }
                                    cx.notify();
                                });
                            })
                    },
                ))
            })
            .into_any_element();
            controls = controls.child(method_select);
        }
        let url = auth.as_ref().and_then(AuthState::url).map(str::to_owned);
        if url.is_some() {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-auth-open-{}", instance.id)),
                    Variant::Outline,
                    !disabled,
                    cx,
                )
                .h(px(24.))
                .px(px(7.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(tr("Open browser"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-auth-open-{id}")
                })
                .on_click({
                    let env = env.clone();
                    let id = id.clone();
                    let view = view.clone();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.open_setup_auth_url(&env, &id, false, cx)
                        });
                    }
                })
                .into_any_element(),
            );
            controls = controls.child(
                icon_button(
                    SharedString::from(format!("provider-auth-copy-{}", instance.id)),
                    Variant::GhostMuted,
                    !disabled,
                    cx,
                )
                .size(px(24.))
                .tooltip(tooltip("Copy sign-in link".to_owned()))
                .child(Icon::new(Icons::Copy).size(px(12.)))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-auth-copy-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.open_setup_auth_url(&env, &id, true, cx));
                })
                .into_any_element(),
            );
        }
        if needs_external_setup {
            if let Some(url) = instance
                .setup
                .as_ref()
                .and_then(|setup| setup.documentation_url.clone())
                .filter(|url| valid_web_url(url))
            {
                controls = controls.child(
                    button(
                        SharedString::from(format!("provider-auth-docs-{}", instance.id)),
                        Variant::Outline,
                        !disabled,
                        cx,
                    )
                    .h(px(24.))
                    .px(px(7.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(tr("Open docs"))
                    .debug_selector({
                        let id = instance.id.clone();
                        move || format!("provider-auth-docs-{id}")
                    })
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .into_any_element(),
                );
            }
        } else if active {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-auth-cancel-{}", instance.id)),
                    Variant::GhostMuted,
                    !disabled,
                    cx,
                )
                .h(px(24.))
                .px(px(7.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(tr("Cancel"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-auth-cancel-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.cancel_setup_auth(&env, &id, cx));
                })
                .into_any_element(),
            );
        } else if !needs_external_setup
            && instance
                .setup
                .as_ref()
                .is_some_and(|setup| setup.can_authenticate)
        {
            let label = if signed_in {
                "Change account".to_owned()
            } else if auth
                .as_ref()
                .is_some_and(|auth| matches!(auth.phase.as_str(), "failed" | "cancelled"))
            {
                if uses_credentials(instance) {
                    "Retry connection".to_owned()
                } else {
                    "Retry sign-in".to_owned()
                }
            } else if uses_credentials(instance) {
                "Connect".to_owned()
            } else {
                "Sign in".to_owned()
            };
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            let can_start = !disabled && instance.enabled && instance.installed && auth.is_some();
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-auth-start-{}", instance.id)),
                    Variant::Outline,
                    can_start,
                    cx,
                )
                .h(px(24.))
                .px(px(7.))
                .text_size(px(12.))
                .line_height(px(16.))
                .when(busy, |button| {
                    button.child(spinner(12., Tokens::of(cx).muted_foreground))
                })
                .child(label)
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-auth-start-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.start_auth(&env, &id, cx));
                })
                .into_any_element(),
            );
        }
        let can_logout = instance
            .auth
            .can_logout
            .or_else(|| instance.setup.as_ref().map(|setup| setup.can_authenticate))
            .unwrap_or(false);
        if !active && signed_in && can_logout {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-auth-signout-{}", instance.id)),
                    Variant::Ghost,
                    !disabled && auth.is_some(),
                    cx,
                )
                .h(px(24.))
                .px(px(7.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(tr("Sign out"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-auth-signout-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.confirm = Some(Confirm {
                            id: id.clone(),
                            action: ConfirmAction::SignOut {
                                environment: env,
                                instance_id: id,
                            },
                        });
                        cx.notify();
                    });
                })
                .into_any_element(),
            );
        }
        let mut rows = Vec::new();
        let mut description = v_flex().gap_1().child(account_description);
        if let Some(status) = status {
            description = description.child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(status),
            );
        }
        if let Some(pending) = pending.as_ref()
            && !matches!(
                pending.command,
                SetupCommand::InstallStart
                    | SetupCommand::InstallCancel
                    | SetupCommand::InstallRemove
            )
        {
            description = description.child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(pending.label.clone()),
            );
        }
        rows.push(
            row(
                tr("Account"),
                description,
                None,
                controls.into_any_element(),
                self.wide,
                cx,
            )
            .into_any_element(),
        );
        if let Some(AuthInteraction::DeviceCode { user_code, .. }) =
            auth.as_ref().and_then(|auth| auth.interaction.as_ref())
        {
            rows.push(
                div()
                    .px_4()
                    .py_2()
                    .text_sm()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(format!("Enter code {user_code} in your browser."))
                    .into_any_element(),
            );
        }
        if let Some(AuthInteraction::Terminal { output, .. }) =
            auth.as_ref().and_then(|auth| auth.interaction.as_ref())
        {
            let terminal = self
                .setup_sessions
                .get(&key)
                .and_then(|session| session.terminal.clone());
            let mut block = v_flex().gap_2().px_4().py_2().child(
                div()
                    .id(SharedString::from(format!(
                        "provider-auth-terminal-output-{}",
                        instance.id
                    )))
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .rounded(px(6.))
                    .bg(Tokens::of(cx).muted.opacity(0.2))
                    .p_2()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_xs()
                    .child(output.clone())
                    .debug_selector({
                        let id = instance.id.clone();
                        move || format!("provider-auth-terminal-output-{id}")
                    }),
            );
            if let Some(input) = terminal {
                let env = environment.to_owned();
                let id = instance.id.clone();
                let view = cx.entity();
                block = block.child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(field(&input, disabled, window, cx)))
                        .child(
                            button(
                                SharedString::from(format!(
                                    "provider-auth-terminal-send-{}",
                                    instance.id
                                )),
                                Variant::Outline,
                                !disabled,
                                cx,
                            )
                            .child(tr("Send"))
                            .debug_selector({
                                let id = instance.id.clone();
                                move || format!("provider-auth-terminal-send-{id}")
                            })
                            .on_click(move |_, _, cx| {
                                let env = env.clone();
                                let id = id.clone();
                                view.update(cx, |this, cx| this.submit_terminal(&env, &id, cx));
                            }),
                        ),
                );
            }
            rows.push(block.into_any_element());
        }
        if let Some(AuthInteraction::Credentials { fields, .. }) =
            auth.as_ref().and_then(|auth| auth.interaction.as_ref())
        {
            let credentials = self
                .setup_sessions
                .get(&key)
                .map(|session| session.credentials.clone())
                .unwrap_or_default();
            let mut form = v_flex().gap_2().px_4().py_2();
            for (name, input) in credentials {
                let label = fields
                    .iter()
                    .find(|field| field.name == name)
                    .map(|field| field.label.clone())
                    .unwrap_or_else(|| name.clone());
                form = form.child(
                    v_flex()
                        .gap_1()
                        .child(div().text_xs().child(label))
                        .child(field(&input, disabled, window, cx)),
                );
            }
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            form = form.child(
                button(
                    SharedString::from(format!("provider-auth-credentials-submit-{}", instance.id)),
                    Variant::Outline,
                    !disabled,
                    cx,
                )
                .child(tr("Connect"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-auth-credentials-submit-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.submit_credentials(&env, &id, cx));
                }),
            );
            rows.push(form.into_any_element());
        }
        if let Some(callback) = self
            .setup_sessions
            .get(&key)
            .and_then(|session| session.callback.clone())
        {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            rows.push(
                v_flex()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(if instance.driver == "claudeAgent" {
                                "Paste the code."
                            } else {
                                "If the final localhost page does not load, paste its full URL here."
                            }),
                    )
                    .child(field(&callback, disabled, window, cx))
                    .child(
                        button(
                            SharedString::from(format!(
                                "provider-auth-callback-{}",
                                instance.id
                            )),
                            Variant::Outline,
                            !disabled,
                            cx,
                        )
                        .child(tr("Continue"))
                        .debug_selector({
                            let id = instance.id.clone();
                            move || format!("provider-auth-callback-{id}")
                        })
                        .on_click(move |_, _, cx| {
                            let env = env.clone();
                            let id = id.clone();
                            view.update(cx, |this, cx| {
                                this.complete_setup_callback(&env, &id, cx)
                            });
                        }),
                    )
                    .into_any_element(),
            );
        }
        if let Some(error) = auth_error.clone().or(install_error) {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            rows.push(
                v_flex()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .child(problem(error, cx))
                    .child(
                        button(
                            SharedString::from(format!("provider-setup-retry-{}", instance.id)),
                            Variant::Outline,
                            true,
                            cx,
                        )
                        .child(tr("Retry setup status"))
                        .debug_selector({
                            let id = instance.id.clone();
                            move || format!("provider-setup-retry-{id}")
                        })
                        .on_click(move |_, _, cx| {
                            let env = env.clone();
                            let id = id.clone();
                            view.update(cx, |this, cx| this.retry_setup(&env, &id, cx));
                        }),
                    )
                    .into_any_element(),
            );
        }
        rows
    }
    pub(super) fn managed_codex_runtime(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let stored = if environment == "primary" {
            self.base_of(instance)
        } else {
            self.environment_settings(environment)
                .map(|settings| model::base_instance(settings, &instance.id, &instance.driver))
                .unwrap_or_else(|| json!({"driver": instance.driver}))
        };
        if instance.driver != "codex" || stored["config"]["setupMode"].as_str() != Some("managed") {
            return None;
        }
        let rows = self.managed_codex_runtime_rows(environment, instance, cx);
        Some(section(tr("Runtime"), flat_group(rows, cx)).into_any_element())
    }

    pub(super) fn managed_codex_runtime_rows(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let paths = instance.runtime_paths.clone().unwrap_or_default();
        let shadow = paths.shadow_home_path.clone();
        let session = self.setup_session_for(environment, &instance.id);
        let executable = session
            .and_then(|session| session.install.as_ref())
            .and_then(|install| install.executable_path.clone())
            .unwrap_or_default();
        let read_failed = session.is_some_and(|session| session.install_error.is_some());
        let binary = div()
            .debug_selector(|| "provider-codex-binary-path".to_owned())
            .child(self.read_only_value(
                &executable,
                if read_failed {
                    "Could not read runtime path"
                } else {
                    "Not installed"
                },
                cx,
            ))
            .into_any_element();
        vec![
            row(
                tr("Binary path"),
                tr("Selected by T3 Code."),
                None,
                binary,
                self.wide,
                cx,
            )
            .into_any_element(),
            row(
                tr("CODEX_HOME path"),
                tr("Shared Codex config, sessions, and state."),
                None,
                self.read_only_value(&paths.home_path, "Unavailable", cx),
                self.wide,
                cx,
            )
            .into_any_element(),
            row(
                tr("Shadow home path"),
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
                self.wide,
                cx,
            )
            .into_any_element(),
        ]
    }
}
