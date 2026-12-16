//! Managed Codex ChatGPT account rows, account picker, and add-account dialog.
//!
//! Generic provider auth and install streams stay in `setup`; this module only supplies the
//! Codex-specific account model and the profile handoff RPCs. Every RPC uses the selected
//! environment's sender, except the primary-environment handoff stream.

use super::components::{flat_group, row, section};
use super::devices_panel::widgets::{Variant, button, field, problem};
use super::wizard::{wizard_footer, wizard_header, wizard_panel, wizard_popup};
use super::*;
use crate::codex_accounts::{
    self, CHATGPT_CHANGE_ACCOUNT_METHOD_ID, CHATGPT_METHOD_ID, ChatGptHandoffState,
    ChatGptReconnectProfile, ChatGptTransferredProfile,
};
use crate::localization::settings_text as tr;
use crate::settings_providers::{AuthInteraction, AuthMethod, AuthState, InstallState};
use gpui::{Entity, Subscription};
use gpui_component::input::{InputEvent, InputState};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Debug)]
struct AccountToken {
    key: String,
    kind: AccountTokenKind,
}

#[derive(Clone, Debug)]
enum AccountTokenKind {
    Reconnect,
    Handoff,
    ImportProfile,
    RemoveMethod,
    CreateAccount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HandoffPhase {
    Reconnect,
    Auth,
    Import,
}

#[derive(Clone)]
struct Handoff {
    token: Option<u64>,
    attempt_id: String,
    phase: HandoffPhase,
    auth: Option<AuthState>,
    finished: Option<ChatGptTransferredProfile>,
}

struct Account {
    requested_method: String,
    continue_after_install: bool,
    transfer_failed: bool,
    handoff: Option<Handoff>,
    callback: Option<Entity<InputState>>,
    callback_for: String,
    callback_subscription: Option<Subscription>,
}

#[derive(Clone)]
struct AccountView {
    requested_method: String,
    transfer_failed: bool,
    handoff: Option<Handoff>,
    callback: Option<Entity<InputState>>,
}

struct DescriptionState<'a> {
    auth: Option<&'a AuthState>,
    install: Option<&'a InstallState>,
    methods: &'a [AuthMethod],
    signed_in: bool,
    auth_active: bool,
    install_active: bool,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            requested_method: CHATGPT_METHOD_ID.to_owned(),
            continue_after_install: false,
            transfer_failed: false,
            handoff: None,
            callback: None,
            callback_for: String::new(),
            callback_subscription: None,
        }
    }
}

pub(super) struct AddAccountDialog {
    environment: String,
    name: Entity<InputState>,
    _subscription: Subscription,
    busy: bool,
    error: Option<String>,
    instance_id: Option<String>,
    pending_instance_id: Option<String>,
    display_name: String,
    auto_start: bool,
}

pub(super) struct AccountPicker {
    environment: String,
    instance_id: String,
    selection: Option<String>,
    busy: bool,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct CodexAccounts {
    accounts: HashMap<String, Account>,
    tokens: HashMap<u64, AccountToken>,
    picker: Option<AccountPicker>,
    add_dialog: Option<AddAccountDialog>,
}

impl ProvidersPanel {
    pub(super) fn owns_codex_account_token(&self, token: u64) -> bool {
        self.codex_accounts.tokens.contains_key(&token)
    }

    pub(super) fn codex_managed_instance(&self, environment: &str, instance: &InstanceRow) -> bool {
        if instance.driver != "codex" {
            return false;
        }
        let stored = if environment == "primary" {
            self.base_of(instance)
        } else {
            self.environment_settings(environment)
                .map(|settings| model::base_instance(settings, &instance.id, &instance.driver))
                .unwrap_or_else(|| json!({"driver": instance.driver}))
        };
        codex_accounts::is_managed(&stored)
    }

    pub(in crate::ui::settings) fn reset_codex_accounts(&mut self) {
        for account in self.codex_accounts.accounts.values() {
            if let Some(token) = account.handoff.as_ref().and_then(|handoff| handoff.token) {
                let _ = self.actions.try_send(Action::EndCall { token });
            }
        }
        self.codex_accounts = CodexAccounts::default();
    }

    fn codex_action_allowed(&self, environment: &str, instance_id: &str, cx: &App) -> bool {
        let Some(instance) = self
            .environment_instances(environment)
            .and_then(|instances| instances.iter().find(|row| row.id == instance_id))
        else {
            return false;
        };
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
            && self
                .environment_policy(environment)
                .is_none_or(|policy| policy.driver_allowed(&instance.driver))
    }

    fn primary_handoff_allowed(&self, cx: &App) -> bool {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == "primary")
            .is_some_and(|candidate| {
                candidate.connected
                    && candidate
                        .permission
                        .grants(ScopeRequirement::ProvidersManage)
            })
    }

    fn setup_mode_locked(&self, environment: &str, instance: &InstanceRow) -> bool {
        self.environment_policy(environment)
            .and_then(|policy| policy.instance_locks(&instance.driver))
            .is_some_and(|locks| locks.config_keys.iter().any(|key| key == "setupMode"))
    }

    fn codex_account_mut(&mut self, key: &str) -> &mut Account {
        self.codex_accounts
            .accounts
            .entry(key.to_owned())
            .or_default()
    }

    fn account_view(&self, key: &str) -> AccountView {
        self.codex_accounts
            .accounts
            .get(key)
            .map(|account| AccountView {
                requested_method: account.requested_method.clone(),
                transfer_failed: account.transfer_failed,
                handoff: account.handoff.clone(),
                callback: account.callback.clone(),
            })
            .unwrap_or_else(|| AccountView {
                requested_method: CHATGPT_METHOD_ID.to_owned(),
                transfer_failed: false,
                handoff: None,
                callback: None,
            })
    }

    /// Uses the Setup session for auth/install state, adding the managed Codex auth subscription
    /// that the generic Setup section deliberately does not start.
    fn ensure_codex_account_session(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        cx: &mut Context<Self>,
    ) -> String {
        let key = setup::setup_key(environment, &instance.id);
        self.ensure_setup_session(environment, instance, cx);
        if !self.setup_sessions.contains_key(&key) {
            return key;
        }
        let already_started = self.setup_sessions[&key].auth_started;
        if !already_started {
            let token = self.send_codex_call(
                environment,
                Call::ProviderAuthSubscribe,
                json!({"instanceId": instance.id}),
            );
            let session = self.setup_sessions.get_mut(&key).expect("setup session");
            session.auth_started = true;
            session.auth_stream = token;
            if let Some(token) = token {
                self.setup_tokens.insert(
                    token,
                    setup::Token {
                        key: key.clone(),
                        kind: setup::TokenKind::AuthStream,
                    },
                );
            } else {
                session.auth_error = Some("Could not reach the server.".to_owned());
            }
        }
        self.codex_accounts.accounts.entry(key.clone()).or_default();
        key
    }

    fn send_codex_call(&mut self, environment: &str, call: Call, payload: Value) -> Option<u64> {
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

    fn send_codex_setup_command(
        &mut self,
        environment: &str,
        instance_id: &str,
        command: setup::SetupCommand,
        call: Call,
        payload: Value,
        cx: &mut Context<Self>,
    ) {
        let label = match &command {
            setup::SetupCommand::AuthStart => "Starting sign-in",
            setup::SetupCommand::AuthRespond { .. } => "Continuing sign-in",
            setup::SetupCommand::AuthComplete => "Completing sign-in",
            setup::SetupCommand::AuthCancel => "Cancelling sign-in",
            setup::SetupCommand::AuthLogout => "Disconnecting",
            setup::SetupCommand::Terminal => "Sending terminal input",
            setup::SetupCommand::InstallStart => "Starting installation",
            setup::SetupCommand::InstallCancel => "Cancelling installation",
            setup::SetupCommand::InstallRemove => "Removing runtime",
        }
        .to_owned();
        let key = setup::setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get(&key) else {
            return;
        };
        if session.pending.is_some() || !self.codex_action_allowed(environment, instance_id, cx) {
            return;
        }
        let Some(token) = self.send_codex_call(environment, call, payload) else {
            if let Some(session) = self.setup_sessions.get_mut(&key) {
                if matches!(
                    command,
                    setup::SetupCommand::InstallStart
                        | setup::SetupCommand::InstallCancel
                        | setup::SetupCommand::InstallRemove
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
            setup::SetupCommand::InstallStart
                | setup::SetupCommand::InstallCancel
                | setup::SetupCommand::InstallRemove
        ) {
            setup::TokenKind::InstallCommand(command.clone())
        } else {
            setup::TokenKind::AuthCommand(command.clone())
        };
        self.setup_tokens.insert(
            token,
            setup::Token {
                key: key.clone(),
                kind,
            },
        );
        if let Some(session) = self.setup_sessions.get_mut(&key) {
            session.pending = Some(setup::Pending {
                token,
                command,
                label,
            });
            session.auth_error = None;
            session.install_error = None;
        }
        cx.notify();
    }

    fn start_codex_auth(
        &mut self,
        environment: &str,
        instance_id: &str,
        method_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = setup::setup_key(environment, instance_id);
        if self
            .setup_sessions
            .get(&key)
            .is_some_and(|session| session.pending.is_some())
        {
            return;
        }
        self.codex_account_mut(&key).requested_method = method_id.to_owned();
        let payload = json!({
            "instanceId": instance_id,
            "callbackMode": "server",
            "methodId": method_id,
        });
        self.send_codex_setup_command(
            environment,
            instance_id,
            setup::SetupCommand::AuthStart,
            Call::ProviderAuthStart,
            payload,
            cx,
        );
    }

    fn start_codex_install(
        &mut self,
        environment: &str,
        instance_id: &str,
        continue_after_install: bool,
        cx: &mut Context<Self>,
    ) {
        let key = setup::setup_key(environment, instance_id);
        self.codex_account_mut(&key).continue_after_install = continue_after_install;
        self.send_codex_setup_command(
            environment,
            instance_id,
            setup::SetupCommand::InstallStart,
            Call::ProviderInstallStart,
            json!({"instanceId": instance_id}),
            cx,
        );
    }

    fn cancel_codex_install(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = setup::setup_key(environment, instance_id);
        let Some(operation_id) = self
            .setup_sessions
            .get(&key)
            .and_then(|session| session.install.as_ref())
            .and_then(|install| install.operation_id.clone())
        else {
            return;
        };
        self.codex_account_mut(&key).continue_after_install = false;
        self.send_codex_setup_command(
            environment,
            instance_id,
            setup::SetupCommand::InstallCancel,
            Call::ProviderInstallCancel,
            json!({"instanceId": instance_id, "operationId": operation_id}),
            cx,
        );
    }

    fn disconnect_codex_account(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.send_codex_setup_command(
            environment,
            instance_id,
            setup::SetupCommand::AuthLogout,
            Call::ProviderAuthLogout,
            json!({"instanceId": instance_id}),
            cx,
        );
    }

    fn open_codex_auth_url(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = setup::setup_key(environment, instance_id);
        let account_handoff = self
            .codex_accounts
            .accounts
            .get(&key)
            .and_then(|account| account.handoff.clone());
        if let Some(handoff) = account_handoff {
            if let Some(url) = handoff.auth.as_ref().and_then(AuthState::url)
                && valid_web_url(url)
            {
                cx.open_url(url);
            }
            return;
        }
        let Some(session) = self.setup_sessions.get(&key) else {
            return;
        };
        if session.pending.is_some() {
            return;
        }
        let Some(state) = session.auth.as_ref() else {
            return;
        };
        let Some(url) = state.url().map(str::to_owned) else {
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
        let consent = matches!(
            state.interaction,
            Some(AuthInteraction::Browser {
                requires_consent: true,
                ..
            })
        );
        if !consent {
            cx.open_url(&url);
            return;
        }
        let (Some(flow_id), Some(interaction)) = (&state.flow_id, state.interaction.as_ref())
        else {
            return;
        };
        self.send_codex_setup_command(
            environment,
            instance_id,
            setup::SetupCommand::AuthRespond {
                open_url: Some(url),
            },
            Call::ProviderAuthRespond,
            json!({
                "instanceId": instance_id,
                "flowId": flow_id,
                "interactionId": interaction.id(),
                "response": {"type": "browser", "action": "accept"},
            }),
            cx,
        );
    }

    fn cancel_codex_sign_in(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = setup::setup_key(environment, instance_id);
        let handoff = self
            .codex_accounts
            .accounts
            .get_mut(&key)
            .and_then(|account| account.handoff.take());
        if let Some(handoff) = handoff {
            if let Some(token) = handoff.token {
                let _ = self.actions.try_send(Action::EndCall { token });
            }
            cx.notify();
            return;
        }
        let Some(flow_id) = self
            .setup_sessions
            .get(&key)
            .and_then(|session| session.auth.as_ref())
            .and_then(|auth| auth.flow_id.clone())
        else {
            return;
        };
        self.send_codex_setup_command(
            environment,
            instance_id,
            setup::SetupCommand::AuthCancel,
            Call::ProviderAuthCancel,
            json!({"instanceId": instance_id, "flowId": flow_id}),
            cx,
        );
    }

    fn complete_codex_callback(
        &mut self,
        environment: &str,
        instance_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = setup::setup_key(environment, instance_id);
        let Some(flow_id) = self
            .setup_sessions
            .get(&key)
            .and_then(|session| session.auth.as_ref())
            .and_then(|auth| auth.flow_id.clone())
        else {
            return;
        };
        let Some(callback_url) = self
            .codex_accounts
            .accounts
            .get(&key)
            .and_then(|account| account.callback.as_ref())
            .map(|input| input.read(cx).value().trim().to_owned())
            .filter(|value| !value.is_empty())
        else {
            return;
        };
        if let Some(account) = self.codex_accounts.accounts.get_mut(&key)
            && let Some(input) = &account.callback
        {
            input.update(cx, |input, cx| input.set_value(String::new(), window, cx));
        }
        self.send_codex_setup_command(
            environment,
            instance_id,
            setup::SetupCommand::AuthComplete,
            Call::ProviderAuthComplete,
            json!({
                "instanceId": instance_id,
                "flowId": flow_id,
                "callbackUrl": callback_url,
            }),
            cx,
        );
    }

    fn use_existing_codex_cli(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        cx: &mut Context<Self>,
    ) {
        if !self.codex_action_allowed(environment, &instance.id, cx)
            || self.setup_mode_locked(environment, instance)
        {
            return;
        }
        let Some(settings) = self.environment_settings(environment).cloned() else {
            return;
        };
        let mut stored = model::base_instance(&settings, &instance.id, &instance.driver);
        stored["enabled"] = json!(true);
        stored["config"]["enabled"] = json!(true);
        stored["config"]["setupMode"] = json!("existing");
        if environment == "primary" {
            let _ = self.write(&instance.id, stored, cx);
        } else {
            let _ = self.write_linked_instance(
                environment,
                &instance.id,
                stored,
                Default::default(),
                cx,
            );
        }
        cx.notify();
    }

    fn continue_codex_account(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        method_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.codex_action_allowed(environment, &instance.id, cx) {
            return;
        }
        let key = setup::setup_key(environment, &instance.id);
        self.codex_account_mut(&key).requested_method = method_id.to_owned();
        let install = self
            .setup_sessions
            .get(&key)
            .and_then(|session| session.install.clone());
        let installed = install
            .as_ref()
            .is_some_and(|install| install.installed_version.is_some());
        let update_available = install
            .as_ref()
            .is_some_and(codex_accounts::update_available);
        if installed && !update_available {
            self.start_codex_sign_in(environment, &instance.id, method_id, cx);
        } else {
            self.start_codex_install(environment, &instance.id, true, cx);
        }
    }

    fn start_codex_sign_in(
        &mut self,
        environment: &str,
        instance_id: &str,
        method_id: &str,
        cx: &mut Context<Self>,
    ) {
        if environment == "primary" {
            self.start_codex_auth(environment, instance_id, method_id, cx);
            return;
        }
        if !self.primary_handoff_allowed(cx) {
            self.start_codex_auth(environment, instance_id, method_id, cx);
            return;
        }
        let key = setup::setup_key(environment, instance_id);
        let Some(session) = self.setup_sessions.get(&key) else {
            return;
        };
        if session.pending.is_some() {
            return;
        }
        let attempt_id = format!("gpui-{}-{instance_id}", self.next_token);
        self.codex_account_mut(&key).handoff = Some(Handoff {
            token: None,
            attempt_id,
            phase: HandoffPhase::Reconnect,
            auth: None,
            finished: None,
        });
        let Some(token) = self.send_codex_call(
            environment,
            Call::ChatGptReconnectProfile,
            json!({"instanceId": instance_id, "methodId": method_id}),
        ) else {
            if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                account.handoff = None;
            }
            if let Some(session) = self.setup_sessions.get_mut(&key) {
                session.auth_error = Some("Could not reach the server.".to_owned());
            }
            cx.notify();
            return;
        };
        self.codex_accounts.tokens.insert(
            token,
            AccountToken {
                key,
                kind: AccountTokenKind::Reconnect,
            },
        );
        cx.notify();
    }

    fn start_codex_handoff(
        &mut self,
        key: &str,
        profile: Option<ChatGptReconnectProfile>,
        cx: &mut Context<Self>,
    ) {
        let Some((environment, instance_id, attempt_id)) = self
            .codex_accounts
            .accounts
            .get(key)
            .and_then(|account| account.handoff.as_ref())
            .and_then(|handoff| {
                self.setup_sessions.get(key).map(|session| {
                    (
                        session.environment.clone(),
                        session.instance_id.clone(),
                        handoff.attempt_id.clone(),
                    )
                })
            })
        else {
            return;
        };
        if !self.primary_handoff_allowed(cx) {
            if let Some(account) = self.codex_accounts.accounts.get_mut(key) {
                account.handoff = None;
            }
            if let Some(session) = self.setup_sessions.get_mut(key) {
                session.auth_error = Some(
                    "ChatGPT sign-in on the primary environment was interrupted. Try again."
                        .to_owned(),
                );
            }
            cx.notify();
            return;
        }
        let payload = json!({
            "instanceId": instance_id,
            "environmentId": environment,
            "attemptId": attempt_id,
            "returnUrl": "http://127.0.0.1/settings",
            "profile": profile,
        });
        let token = self.next_token;
        self.next_token += 1;
        if self
            .actions
            .try_send(Action::Call {
                token,
                call: Call::ChatGptHandoffSubscribe,
                payload,
            })
            .is_err()
        {
            if let Some(account) = self.codex_accounts.accounts.get_mut(key) {
                account.handoff = None;
            }
            if let Some(session) = self.setup_sessions.get_mut(key) {
                session.auth_error = Some("Could not reach the primary environment.".to_owned());
            }
            cx.notify();
            return;
        }
        self.codex_accounts.tokens.insert(
            token,
            AccountToken {
                key: key.to_owned(),
                kind: AccountTokenKind::Handoff,
            },
        );
        if let Some(handoff) = self
            .codex_accounts
            .accounts
            .get_mut(key)
            .and_then(|account| account.handoff.as_mut())
        {
            handoff.token = Some(token);
            handoff.phase = HandoffPhase::Auth;
        }
        cx.notify();
    }

    fn start_codex_import(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some((environment, instance_id, profile)) = self
            .codex_accounts
            .accounts
            .get(key)
            .and_then(|account| account.handoff.as_ref())
            .and_then(|handoff| {
                handoff.finished.clone().map(|profile| {
                    (
                        self.setup_sessions
                            .get(key)
                            .map(|session| session.environment.clone()),
                        self.setup_sessions
                            .get(key)
                            .map(|session| session.instance_id.clone()),
                        profile,
                    )
                })
            })
        else {
            return;
        };
        let (Some(environment), Some(instance_id)) = (environment, instance_id) else {
            return;
        };
        if let Some(account) = self.codex_accounts.accounts.get_mut(key) {
            account.transfer_failed = false;
            if let Some(handoff) = account.handoff.as_mut() {
                handoff.phase = HandoffPhase::Import;
            }
        }
        let Some(token) = self.send_codex_call(
            &environment,
            Call::ChatGptImportProfile,
            json!({"instanceId": instance_id, "profile": profile}),
        ) else {
            if let Some(account) = self.codex_accounts.accounts.get_mut(key) {
                account.transfer_failed = true;
            }
            cx.notify();
            return;
        };
        self.codex_accounts.tokens.insert(
            token,
            AccountToken {
                key: key.to_owned(),
                kind: AccountTokenKind::ImportProfile,
            },
        );
        cx.notify();
    }

    fn handle_codex_handoff_value(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        let Ok(state) = serde_json::from_value::<ChatGptHandoffState>(value) else {
            return;
        };
        match state {
            ChatGptHandoffState::Auth { state } => {
                if matches!(state.phase.as_str(), "failed" | "cancelled") {
                    let message = state.message.clone().unwrap_or_else(|| {
                        "ChatGPT sign-in could not finish. Try again.".to_owned()
                    });
                    if let Some(account) = self.codex_accounts.accounts.get_mut(key) {
                        account.handoff = None;
                    }
                    if let Some(session) = self.setup_sessions.get_mut(key) {
                        session.auth_error = Some(message);
                    }
                } else if let Some(handoff) = self
                    .codex_accounts
                    .accounts
                    .get_mut(key)
                    .and_then(|account| account.handoff.as_mut())
                {
                    handoff.auth = Some(state);
                    handoff.phase = HandoffPhase::Auth;
                }
            }
            ChatGptHandoffState::Finished { profile } => {
                let first = self
                    .codex_accounts
                    .accounts
                    .get_mut(key)
                    .and_then(|account| account.handoff.as_mut())
                    .is_some_and(|handoff| {
                        if handoff.finished.is_some() {
                            false
                        } else {
                            handoff.finished = Some(profile.clone());
                            true
                        }
                    });
                if first {
                    self.start_codex_import(key, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn on_codex_account_call(
        &mut self,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(registered) = self.codex_accounts.tokens.get(&token).cloned() else {
            return false;
        };
        if !matches!(event, CallEvent::Progress(_)) {
            self.codex_accounts.tokens.remove(&token);
        }
        let key = registered.key;
        match registered.kind {
            AccountTokenKind::CreateAccount => match event {
                CallEvent::Done(_) => {
                    if let Some(dialog) = self.codex_accounts.add_dialog.as_mut() {
                        dialog.busy = false;
                        dialog.instance_id = dialog.pending_instance_id.take();
                        if let Some(instance_id) = dialog.instance_id.clone() {
                            self.selected = Some(instance_id);
                        }
                        dialog.auto_start = true;
                    }
                }
                CallEvent::Failed(message) => {
                    if let Some(dialog) = self.codex_accounts.add_dialog.as_mut() {
                        dialog.busy = false;
                        dialog.error = Some(message);
                    }
                }
                CallEvent::Progress(_) => {}
            },
            AccountTokenKind::Reconnect => match event {
                CallEvent::Done(value) => {
                    let profile = if value.is_null() {
                        Some(None)
                    } else {
                        match serde_json::from_value::<ChatGptReconnectProfile>(value) {
                            Ok(profile) => Some(Some(profile)),
                            Err(_) => {
                                if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                                    account.handoff = None;
                                }
                                if let Some(session) = self.setup_sessions.get_mut(&key) {
                                    session.auth_error = Some(
                                        "The saved ChatGPT connection could not be read. Try again."
                                            .to_owned(),
                                    );
                                }
                                None
                            }
                        }
                    };
                    if let Some(profile) = profile {
                        self.start_codex_handoff(&key, profile, cx);
                    }
                }
                CallEvent::Failed(message) => {
                    if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                        account.handoff = None;
                    }
                    if let Some(session) = self.setup_sessions.get_mut(&key) {
                        session.auth_error = Some(message);
                    }
                }
                CallEvent::Progress(_) => {}
            },
            AccountTokenKind::Handoff => match event {
                CallEvent::Progress(value) => self.handle_codex_handoff_value(&key, value, cx),
                CallEvent::Done(value) => {
                    self.handle_codex_handoff_value(&key, value, cx);
                    let finished = self
                        .codex_accounts
                        .accounts
                        .get(&key)
                        .and_then(|account| account.handoff.as_ref())
                        .is_some_and(|handoff| handoff.finished.is_some());
                    if let Some(account) = self.codex_accounts.accounts.get_mut(&key)
                        && let Some(handoff) = account.handoff.as_mut()
                    {
                        handoff.token = None;
                    }
                    if !finished
                        && self
                            .codex_accounts
                            .accounts
                            .get(&key)
                            .is_some_and(|account| account.handoff.is_some())
                    {
                        if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                            account.handoff = None;
                        }
                        if let Some(session) = self.setup_sessions.get_mut(&key) {
                            session.auth_error = Some(
                                "ChatGPT sign-in on the primary environment was interrupted. Try again."
                                    .to_owned(),
                            );
                        }
                    }
                }
                CallEvent::Failed(message) => {
                    if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                        account.handoff = None;
                    }
                    if let Some(session) = self.setup_sessions.get_mut(&key) {
                        session.auth_error = Some(message);
                    }
                }
            },
            AccountTokenKind::ImportProfile => match event {
                CallEvent::Done(value) => match serde_json::from_value::<AuthState>(value) {
                    Ok(state) => {
                        if let Some(session) = self.setup_sessions.get_mut(&key) {
                            session.auth = Some(state);
                            session.auth_error = None;
                        }
                        if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                            account.transfer_failed = false;
                            account.handoff = None;
                        }
                        if let Some(environment) = self
                            .setup_sessions
                            .get(&key)
                            .map(|session| session.environment.clone())
                        {
                            self.refresh_providers(&environment, cx);
                        }
                    }
                    Err(_) => {
                        if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                            account.transfer_failed = true;
                        }
                        if let Some(session) = self.setup_sessions.get_mut(&key) {
                            session.auth_error = Some(
                                "The transferred ChatGPT connection could not be read. Try again."
                                    .to_owned(),
                            );
                        }
                    }
                },
                CallEvent::Failed(message) => {
                    if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                        account.transfer_failed = true;
                    }
                    if let Some(session) = self.setup_sessions.get_mut(&key) {
                        session.auth_error = Some(message);
                    }
                }
                CallEvent::Progress(_) => {}
            },
            AccountTokenKind::RemoveMethod => match event {
                CallEvent::Done(value) => {
                    if let Ok(state) = serde_json::from_value::<AuthState>(value)
                        && let Some(session) = self.setup_sessions.get_mut(&key)
                    {
                        session.auth = Some(state);
                        session.auth_error = None;
                    }
                    if let Some(picker) = self.codex_accounts.picker.as_mut() {
                        picker.busy = false;
                        picker.selection = None;
                    }
                }
                CallEvent::Failed(message) => {
                    if let Some(picker) = self.codex_accounts.picker.as_mut() {
                        picker.busy = false;
                        picker.error = Some(message);
                    }
                }
                CallEvent::Progress(_) => {}
            },
        }
        cx.notify();
        true
    }

    /// Runs after Setup settles an install command so Continue can continue into sign-in.
    pub(super) fn codex_account_setup_changed(&mut self, cx: &mut Context<Self>) {
        let ready: Vec<(String, String, String, String)> = self
            .codex_accounts
            .accounts
            .iter()
            .filter(|(_, account)| account.continue_after_install)
            .filter_map(|(key, account)| {
                let session = self.setup_sessions.get(key)?;
                let install = session.install.as_ref()?;
                if install.active() {
                    return None;
                }
                if install.phase == "failed" || install.phase == "cancelled" {
                    return Some((
                        key.clone(),
                        session.environment.clone(),
                        session.instance_id.clone(),
                        String::new(),
                    ));
                }
                (install.installed_version.is_some()).then(|| {
                    (
                        key.clone(),
                        session.environment.clone(),
                        session.instance_id.clone(),
                        account.requested_method.clone(),
                    )
                })
            })
            .collect();
        for (key, environment, instance_id, method_id) in ready {
            if let Some(account) = self.codex_accounts.accounts.get_mut(&key) {
                account.continue_after_install = false;
            }
            if method_id.is_empty() {
                let message = self
                    .setup_sessions
                    .get(&key)
                    .and_then(|session| session.install.as_ref())
                    .and_then(|install| install.message.clone())
                    .unwrap_or_else(|| "Codex installation did not finish.".to_owned());
                if let Some(session) = self.setup_sessions.get_mut(&key) {
                    session.install_error = Some(message);
                }
                continue;
            }
            self.start_codex_sign_in(&environment, &instance_id, &method_id, cx);
        }
    }

    fn open_codex_account_picker(
        &mut self,
        environment: &str,
        instance_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = setup::setup_key(environment, instance_id);
        if !self.setup_sessions.contains_key(&key) {
            return;
        }
        self.codex_accounts.picker = Some(AccountPicker {
            environment: environment.to_owned(),
            instance_id: instance_id.to_owned(),
            selection: None,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    fn remove_codex_account_method(
        &mut self,
        environment: &str,
        instance_id: &str,
        method_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.codex_accounts.picker.as_mut() else {
            return;
        };
        if picker.busy {
            return;
        }
        picker.busy = true;
        picker.error = None;
        let key = setup::setup_key(environment, instance_id);
        let Some(token) = self.send_codex_call(
            environment,
            Call::ProviderAuthRemoveMethod,
            json!({"instanceId": instance_id, "methodId": method_id}),
        ) else {
            if let Some(picker) = self.codex_accounts.picker.as_mut() {
                picker.busy = false;
                picker.error = Some("Could not reach the server.".to_owned());
            }
            cx.notify();
            return;
        };
        self.codex_accounts.tokens.insert(
            token,
            AccountToken {
                key,
                kind: AccountTokenKind::RemoveMethod,
            },
        );
        cx.notify();
    }

    pub(super) fn open_codex_account_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = self.ctx(cx);
        let permission = self.current_scope_key(cx).map(|key| key.permission);
        if scope.in_project
            || !scope.editable
            || !scope.connected
            || scope.environment != "primary"
            || !permission
                .is_some_and(|permission| permission.grants(ScopeRequirement::ProvidersManage))
        {
            return;
        }
        self.close_add_dialog(cx);
        let environment = scope.environment;
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Personal or Work"));
        name.update(cx, |state, cx| state.set_value("Personal", window, cx));
        let subscription = cx.subscribe_in(
            &name,
            window,
            move |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.submit_codex_account(cx),
                _ => {}
            },
        );
        self.codex_accounts.add_dialog = Some(AddAccountDialog {
            environment,
            name,
            _subscription: subscription,
            busy: false,
            error: None,
            instance_id: None,
            pending_instance_id: None,
            display_name: String::new(),
            auto_start: false,
        });
        cx.notify();
    }

    fn submit_codex_account(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.codex_accounts.add_dialog.as_ref() else {
            return;
        };
        if dialog.busy || dialog.instance_id.is_some() {
            return;
        }
        let name = dialog.name.read(cx).value().trim().to_owned();
        let allowed = self.scope_allows_write(&dialog.environment, cx)
            && self
                .current_scope_key(cx)
                .is_some_and(|scope| scope.permission.grants(ScopeRequirement::ProvidersManage));
        if name.is_empty() || !allowed {
            return;
        }
        let environment = dialog.environment.clone();
        let display_name = format!("ChatGPT - {name}");
        let instance_id = format!("codex_{}", crate::settings_voice::uuid());
        let instance = codex_accounts::managed_instance(&name);
        let Some(token) = self.send_codex_call(
            &environment,
            Call::UpdateSettings,
            model::create_instance_payload(&instance_id, &instance),
        ) else {
            if let Some(dialog) = self.codex_accounts.add_dialog.as_mut() {
                dialog.error = Some("Could not reach the server.".to_owned());
            }
            cx.notify();
            return;
        };
        if let Some(dialog) = self.codex_accounts.add_dialog.as_mut() {
            dialog.busy = true;
            dialog.error = None;
            dialog.pending_instance_id = Some(instance_id);
            dialog.display_name = display_name;
        }
        self.codex_accounts.tokens.insert(
            token,
            AccountToken {
                key: String::new(),
                kind: AccountTokenKind::CreateAccount,
            },
        );
        cx.notify();
    }

    fn close_codex_account_dialog(&mut self, cx: &mut Context<Self>) {
        self.codex_accounts.add_dialog = None;
        self.codex_accounts.picker = None;
        cx.notify();
    }

    fn multiple_codex_accounts_note(&self, environment: &str, cx: &App) -> Option<AnyElement> {
        let signed_in = self
            .environment_instances(environment)?
            .iter()
            .any(|instance| instance.driver == "codex" && instance.auth.status == "authenticated");
        signed_in.then(|| {
            let theme = Tokens::of(cx);
            h_flex()
                .items_start()
                .gap_2()
                .p_3()
                .rounded(px(8.))
                .bg(theme.accent.opacity(0.25))
                .debug_selector(|| "provider-codex-multiple-accounts-note".to_owned())
                .child(Icon::new(Icons::Info).size(px(16.)).text_color(theme.muted_foreground))
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .child("We do not recommend managing multiple Codex accounts in T3 Code."),
                        )
                        .child(
                            div()
                                .id("provider-codex-multiple-accounts-more")
                                .cursor_pointer()
                                .text_sm()
                                .text_color(theme.primary)
                                .child(tr("More info"))
                                .debug_selector(|| "provider-codex-multiple-accounts-more".to_owned())
                                .on_click(|_, _, cx| {
                                    cx.open_url("https://github.com/pingdotgg/t3code/blob/main/docs/user/faq.md#can-i-add-a-bunch-of-accounts-for-one-provider");
                                }),
                        ),
                )
                .into_any_element()
        })
    }

    pub(super) fn codex_account_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.codex_accounts.picker.is_some() {
            return self.codex_account_picker_view(window, cx);
        }
        if self.codex_accounts.add_dialog.is_some() {
            return self.codex_add_account_view(window, cx);
        }
        None
    }

    fn codex_account_picker_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.codex_accounts.picker.as_ref()?;
        let key = setup::setup_key(&picker.environment, &picker.instance_id);
        let session = self.setup_sessions.get(&key);
        let methods = session
            .and_then(|session| session.auth.as_ref())
            .and_then(|auth| auth.methods.clone())
            .unwrap_or_default();
        let selected = codex_accounts::picker_method_id(&methods, picker.selection.as_deref());
        let selected_profile = methods.iter().find(|method| method.id == selected).cloned();
        let can_remove = selected_profile
            .as_ref()
            .is_some_and(|method| method.can_remove)
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .find(|candidate| candidate.id == picker.environment)
                .is_some_and(|candidate| {
                    candidate.connected
                        && candidate
                            .permission
                            .grants(ScopeRequirement::ProvidersManage)
                });
        let mut body = v_flex().gap_2();
        for (index, method) in codex_accounts::profiles(&methods).into_iter().enumerate() {
            let chosen = method.id == selected;
            let method_id = method.id.clone();
            let view = cx.entity();
            body = body.child(
                div()
                    .id(SharedString::from(format!(
                        "provider-codex-account-option-{index}"
                    )))
                    .cursor_pointer()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if chosen {
                        Tokens::of(cx).primary
                    } else {
                        Tokens::of(cx).input
                    })
                    .p_3()
                    .debug_selector(move || format!("provider-codex-account-option-{index}"))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            if let Some(picker) = this.codex_accounts.picker.as_mut() {
                                picker.selection = Some(method_id.clone());
                            }
                            cx.notify();
                        });
                    })
                    .child(div().text_sm().child(method.name.clone())),
            );
        }
        let view = cx.entity();
        body = body.child(
            div()
                .id("provider-codex-account-different")
                .cursor_pointer()
                .rounded(px(8.))
                .border_1()
                .border_color(if selected == CHATGPT_CHANGE_ACCOUNT_METHOD_ID {
                    Tokens::of(cx).primary
                } else {
                    Tokens::of(cx).input
                })
                .p_3()
                .debug_selector(|| "provider-codex-account-different".to_owned())
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(picker) = this.codex_accounts.picker.as_mut() {
                            picker.selection = Some(CHATGPT_CHANGE_ACCOUNT_METHOD_ID.to_owned());
                        }
                        cx.notify();
                    });
                })
                .child(div().text_sm().child(tr("Use a different account"))),
        );
        if let Some(error) = picker.error.clone() {
            body = body.child(problem(error, cx));
        }
        let header = wizard_header(
            "Reconnect ChatGPT",
            Some("On OpenAI, sign in with the account you choose here."),
            div().into_any_element(),
            cx,
        );
        let panel = wizard_panel(body, cx);
        let environment = picker.environment.clone();
        let instance_id = picker.instance_id.clone();
        let mut actions = Vec::new();
        if can_remove {
            let method_id = selected.clone();
            let env = environment.clone();
            let id = instance_id.clone();
            let view = cx.entity();
            actions.push(
                button(
                    "provider-codex-remove-connection",
                    Variant::Ghost,
                    !picker.busy,
                    cx,
                )
                .child(tr("Remove connection"))
                .debug_selector(|| "provider-codex-remove-connection".to_owned())
                .on_click(move |_, _, cx| {
                    let method_id = method_id.clone();
                    view.update(cx, |this, cx| {
                        this.remove_codex_account_method(&env, &id, &method_id, cx)
                    });
                })
                .into_any_element(),
            );
        }
        let env = environment.clone();
        let id = instance_id.clone();
        let view = cx.entity();
        actions.push(
            button(
                "provider-codex-picker-continue",
                Variant::Primary,
                !picker.busy,
                cx,
            )
            .child(Icon::new(Icons::Sparkles).size(px(14.)))
            .child(tr("Continue with ChatGPT"))
            .debug_selector(|| "provider-codex-picker-continue".to_owned())
            .on_click(move |_, _, cx| {
                let selected = selected.clone();
                view.update(cx, |this, cx| {
                    this.codex_accounts.picker = None;
                    if let Some(instance) = this
                        .environment_instances(&env)
                        .and_then(|instances| instances.iter().find(|row| row.id == id))
                        .cloned()
                    {
                        this.continue_codex_account(&env, &instance, &selected, cx);
                    }
                });
            })
            .into_any_element(),
        );
        let footer = wizard_footer(None, actions);
        let view = cx.entity();
        let dismiss = Rc::new(move |_: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                this.codex_accounts.picker = None;
                cx.notify();
            });
        });
        Some(wizard_popup(
            "provider-codex-account-picker",
            [header, panel, footer],
            dismiss,
            cx,
        ))
    }

    fn codex_add_account_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (environment, instance_id, title, name_input, busy, error) = {
            let dialog = self.codex_accounts.add_dialog.as_ref()?;
            (
                dialog.environment.clone(),
                dialog.instance_id.clone(),
                if dialog.display_name.is_empty() {
                    "Add ChatGPT account".to_owned()
                } else {
                    dialog.display_name.clone()
                },
                dialog.name.clone(),
                dialog.busy,
                dialog.error.clone(),
            )
        };
        let mut body = v_flex().gap_3();
        if let Some(instance_id) = instance_id.as_deref() {
            let instance = self
                .environment_instances(&environment)
                .and_then(|instances| instances.iter().find(|row| row.id == instance_id))
                .cloned();
            if let Some(instance) = instance {
                let key = self.ensure_codex_account_session(&environment, &instance, cx);
                let auto_start = self
                    .codex_accounts
                    .add_dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.auto_start);
                if auto_start {
                    if let Some(dialog) = self.codex_accounts.add_dialog.as_mut() {
                        dialog.auto_start = false;
                    }
                    self.continue_codex_account(&environment, &instance, CHATGPT_METHOD_ID, cx);
                }
                let rows = self.codex_account_rows(&environment, &instance, true, window, cx, &key);
                body = body.child(flat_group(rows, cx));
            } else {
                body = body.child(row(
                    tr("Codex runtime"),
                    tr("Preparing managed setup."),
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                ));
            }
        } else {
            body = body.child(row(
                tr("Account name"),
                tr("Shown in the provider list and model picker."),
                None,
                div()
                    .w(px(240.))
                    .child(field(&name_input, busy, window, cx))
                    .into_any_element(),
                self.wide,
                cx,
            ));
            if let Some(note) = self.multiple_codex_accounts_note(&environment, cx) {
                body = body.child(note);
            }
        }
        if let Some(error) = error {
            body = body.child(problem(error, cx));
        }
        let header = wizard_header(
            title,
            Some(
                "Each account has its own Codex instance and sign-in. Choose the other account on the sign-in page.",
            ),
            div().into_any_element(),
            cx,
        );
        let panel = wizard_panel(body, cx);
        let view = cx.entity();
        let footer = if instance_id.is_some() {
            let done = self
                .environment_instances(&environment)
                .and_then(|instances| {
                    instances
                        .iter()
                        .find(|row| Some(row.id.as_str()) == instance_id.as_deref())
                })
                .is_some_and(|instance| instance.auth.status == "authenticated");
            wizard_footer(
                None,
                vec![
                    button(
                        "provider-codex-account-finish",
                        if done {
                            Variant::Primary
                        } else {
                            Variant::Outline
                        },
                        !busy,
                        cx,
                    )
                    .child(if done { "Done" } else { "Finish later" })
                    .debug_selector(|| "provider-codex-account-finish".to_owned())
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.close_codex_account_dialog(cx));
                    })
                    .into_any_element(),
                ],
            )
        } else {
            let cancel = {
                let view = cx.entity();
                button("provider-codex-account-cancel", Variant::Outline, !busy, cx)
                    .child(tr("Cancel"))
                    .debug_selector(|| "provider-codex-account-cancel".to_owned())
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.close_codex_account_dialog(cx));
                    })
                    .into_any_element()
            };
            let view = cx.entity();
            let can_continue = !busy && !name_input.read(cx).value().trim().is_empty();
            let continue_button = button(
                "provider-codex-account-continue",
                Variant::Primary,
                can_continue,
                cx,
            )
            .child(if busy {
                "Adding account..."
            } else {
                "Continue"
            })
            .debug_selector(|| "provider-codex-account-continue".to_owned())
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.submit_codex_account(cx));
            })
            .into_any_element();
            wizard_footer(None, vec![cancel, continue_button])
        };
        let view = cx.entity();
        let dismiss = Rc::new(move |_: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                let busy = this
                    .codex_accounts
                    .add_dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.busy);
                if !busy {
                    this.close_codex_account_dialog(cx);
                }
            });
        });
        Some(wizard_popup(
            "provider-codex-add-account",
            [header, panel, footer],
            dismiss,
            cx,
        ))
    }

    fn ensure_codex_callback_input(
        &mut self,
        environment: &str,
        instance_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = setup::setup_key(environment, instance_id);
        let account = self.codex_accounts.accounts.entry(key.clone()).or_default();
        let handoff_active = account.handoff.is_some();
        let state = self
            .setup_sessions
            .get(&key)
            .and_then(|session| session.auth.clone());
        let show = !handoff_active
            && state
                .as_ref()
                .is_some_and(|state| state.phase == "waiting" && state.url().is_some());
        if !show {
            account.callback = None;
            account.callback_subscription = None;
            account.callback_for.clear();
            return;
        }
        let input_key = state
            .as_ref()
            .map(|state| {
                format!(
                    "{}:{}",
                    state.flow_id.as_deref().unwrap_or(""),
                    state
                        .interaction
                        .as_ref()
                        .map(AuthInteraction::id)
                        .unwrap_or("")
                )
            })
            .unwrap_or_default();
        if account.callback_for == input_key && account.callback.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("Paste the URL from the sign-in tab"))
        });
        input.update(cx, |input, cx| input.set_masked(true, window, cx));
        let env = environment.to_owned();
        let id = instance_id.to_owned();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.complete_codex_callback(&env, &id, window, cx);
                }
            },
        );
        account.callback = Some(input);
        account.callback_for = input_key;
        account.callback_subscription = Some(subscription);
    }

    fn codex_account_rows(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        key: &str,
    ) -> Vec<AnyElement> {
        self.ensure_codex_callback_input(environment, &instance.id, window, cx);
        let account = self.account_view(key);
        let session = self.setup_sessions.get(key);
        let auth = session.and_then(|session| session.auth.clone());
        let install = session.and_then(|session| session.install.clone());
        let pending = session.and_then(|session| session.pending.clone());
        let auth_error = session.and_then(|session| session.auth_error.clone());
        let install_error = session.and_then(|session| session.install_error.clone());
        let methods = auth
            .as_ref()
            .and_then(|auth| auth.methods.clone())
            .unwrap_or_default();
        let signed_in = instance.auth.status == "authenticated"
            || (instance.auth.status == "unknown"
                && auth.as_ref().is_some_and(|auth| auth.phase == "succeeded"));
        let finishing = auth.as_ref().is_some_and(|auth| auth.phase == "succeeded")
            && instance.auth.status != "authenticated";
        let auth_active = finishing
            || auth.as_ref().is_some_and(AuthState::active)
            || account.handoff.is_some()
            || pending.as_ref().is_some_and(|pending| {
                matches!(
                    pending.command,
                    setup::SetupCommand::AuthStart
                        | setup::SetupCommand::AuthRespond { .. }
                        | setup::SetupCommand::AuthComplete
                        | setup::SetupCommand::AuthCancel
                )
            });
        let install_active = install.as_ref().is_some_and(InstallState::active)
            || pending.as_ref().is_some_and(|pending| {
                matches!(
                    pending.command,
                    setup::SetupCommand::InstallStart
                        | setup::SetupCommand::InstallCancel
                        | setup::SetupCommand::InstallRemove
                )
            });
        let busy = pending.is_some() || auth_active || install_active;
        let installed = install
            .as_ref()
            .is_some_and(|install| install.installed_version.is_some());
        let update_available = install
            .as_ref()
            .is_some_and(codex_accounts::update_available);
        let has_saved_account = codex_accounts::has_saved_account(&methods);
        let can_authenticate = instance
            .setup
            .as_ref()
            .is_some_and(|setup| setup.can_authenticate);
        let can_install = instance
            .setup
            .as_ref()
            .is_some_and(|setup| setup.can_install);
        let action_allowed = self.codex_action_allowed(environment, &instance.id, cx);
        let controls_enabled = editable && action_allowed && !busy;
        let mut controls = h_flex().flex_wrap().gap_1().items_center();
        if auth_active {
            let handoff_finished = account
                .handoff
                .as_ref()
                .is_some_and(|handoff| handoff.finished.is_some());
            let waiting_url = account
                .handoff
                .as_ref()
                .and_then(|handoff| handoff.auth.as_ref())
                .and_then(AuthState::url)
                .or_else(|| auth.as_ref().and_then(AuthState::url));
            let label = if handoff_finished {
                if account.transfer_failed {
                    "Retry connection"
                } else {
                    "Finishing sign-in..."
                }
            } else if finishing {
                "Finishing sign-in..."
            } else if waiting_url.is_some() {
                "Open sign-in page"
            } else {
                "Signing in..."
            };
            let enabled = editable
                && action_allowed
                && !pending.is_some()
                && (waiting_url.is_some() || (handoff_finished && account.transfer_failed));
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-codex-open-{id}")),
                    if environment == "primary" {
                        Variant::Outline
                    } else {
                        Variant::Primary
                    },
                    enabled,
                    cx,
                )
                .child(label)
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-codex-open-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        let retry = this
                            .codex_accounts
                            .accounts
                            .get(&setup::setup_key(&env, &id))
                            .is_some_and(|account| account.transfer_failed);
                        if retry {
                            this.start_codex_import(&setup::setup_key(&env, &id), cx);
                        } else {
                            this.open_codex_auth_url(&env, &id, cx);
                        }
                    });
                })
                .into_any_element(),
            );
            if !finishing {
                let env = environment.to_owned();
                let id = instance.id.clone();
                let view = cx.entity();
                controls = controls.child(
                    button(
                        SharedString::from(format!("provider-codex-cancel-{id}")),
                        Variant::Ghost,
                        editable && action_allowed && !pending.is_some(),
                        cx,
                    )
                    .child(tr("Cancel"))
                    .debug_selector({
                        let id = instance.id.clone();
                        move || format!("provider-codex-cancel-{id}")
                    })
                    .on_click(move |_, _, cx| {
                        let env = env.clone();
                        let id = id.clone();
                        view.update(cx, |this, cx| this.cancel_codex_sign_in(&env, &id, cx));
                    })
                    .into_any_element(),
                );
            }
        } else if install_active {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-codex-install-cancel-{id}")),
                    Variant::Ghost,
                    editable && action_allowed && !pending.is_some(),
                    cx,
                )
                .child(tr("Cancel"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-codex-install-cancel-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.cancel_codex_install(&env, &id, cx));
                })
                .into_any_element(),
            );
        } else if signed_in {
            if update_available {
                let env = environment.to_owned();
                let id = instance.id.clone();
                let view = cx.entity();
                controls = controls.child(
                    button(
                        SharedString::from(format!("provider-codex-update-{id}")),
                        Variant::Outline,
                        controls_enabled,
                        cx,
                    )
                    .child(tr("Update Codex"))
                    .debug_selector({
                        let id = instance.id.clone();
                        move || format!("provider-codex-update-{id}")
                    })
                    .on_click(move |_, _, cx| {
                        let env = env.clone();
                        let id = id.clone();
                        view.update(cx, |this, cx| {
                            this.start_codex_install(&env, &id, false, cx)
                        });
                    })
                    .into_any_element(),
                );
            }
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-codex-change-{id}")),
                    Variant::Outline,
                    controls_enabled,
                    cx,
                )
                .child(tr("Change account"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-codex-change-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.open_codex_account_picker(&env, &id, cx));
                })
                .into_any_element(),
            );
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-codex-disconnect-{id}")),
                    Variant::Ghost,
                    controls_enabled,
                    cx,
                )
                .child(tr("Disconnect"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-codex-disconnect-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| this.disconnect_codex_account(&env, &id, cx));
                })
                .into_any_element(),
            );
        } else {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            let enabled = controls_enabled
                && if installed {
                    can_authenticate
                } else {
                    can_install
                };
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-codex-continue-{id}")),
                    Variant::Primary,
                    enabled,
                    cx,
                )
                .child(Icon::new(Icons::Sparkles).size(px(14.)))
                .child(if has_saved_account {
                    "Reconnect account"
                } else {
                    "Continue with ChatGPT"
                })
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-codex-continue-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        if has_saved_account {
                            this.open_codex_account_picker(&env, &id, cx);
                        } else if let Some(instance) = this
                            .environment_instances(&env)
                            .and_then(|instances| instances.iter().find(|row| row.id == id))
                            .cloned()
                        {
                            this.continue_codex_account(&env, &instance, CHATGPT_METHOD_ID, cx);
                        }
                    });
                })
                .into_any_element(),
            );
            if has_saved_account {
                let env = environment.to_owned();
                let id = instance.id.clone();
                let view = cx.entity();
                controls = controls.child(
                    button(
                        SharedString::from(format!("provider-codex-different-{id}")),
                        Variant::Ghost,
                        controls_enabled,
                        cx,
                    )
                    .child(tr("Use a different account"))
                    .debug_selector({
                        let id = instance.id.clone();
                        move || format!("provider-codex-different-{id}")
                    })
                    .on_click(move |_, _, cx| {
                        let env = env.clone();
                        let id = id.clone();
                        view.update(cx, |this, cx| {
                            if let Some(instance) = this
                                .environment_instances(&env)
                                .and_then(|instances| instances.iter().find(|row| row.id == id))
                                .cloned()
                            {
                                this.continue_codex_account(
                                    &env,
                                    &instance,
                                    CHATGPT_CHANGE_ACCOUNT_METHOD_ID,
                                    cx,
                                );
                            }
                        });
                    })
                    .into_any_element(),
                );
            }
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            let locked = self.setup_mode_locked(environment, instance);
            controls = controls.child(
                button(
                    SharedString::from(format!("provider-codex-existing-{id}")),
                    Variant::Ghost,
                    controls_enabled && !locked,
                    cx,
                )
                .child(tr("Use existing CLI"))
                .debug_selector({
                    let id = instance.id.clone();
                    move || format!("provider-codex-existing-{id}")
                })
                .on_click(move |_, _, cx| {
                    let env = env.clone();
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        if let Some(instance) = this
                            .environment_instances(&env)
                            .and_then(|instances| instances.iter().find(|row| row.id == id))
                            .cloned()
                        {
                            this.use_existing_codex_cli(&env, &instance, cx);
                        }
                    });
                })
                .into_any_element(),
            );
        }
        let description = self.codex_account_description(
            instance,
            &account,
            DescriptionState {
                auth: auth.as_ref(),
                install: install.as_ref(),
                methods: &methods,
                signed_in,
                auth_active,
                install_active,
            },
        );
        let mut rows = vec![
            row(
                tr("ChatGPT account"),
                description,
                None,
                controls.into_any_element(),
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        let show_callback = account.handoff.is_none()
            && auth
                .as_ref()
                .is_some_and(|auth| auth.phase == "waiting" && auth.url().is_some());
        if show_callback && let Some(input) = account.callback.clone() {
            let env = environment.to_owned();
            let id = instance.id.clone();
            let view = cx.entity();
            let can_connect = editable && action_allowed && !pending.is_some();
            rows.push(
                v_flex()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .debug_selector(|| "provider-codex-callback-help".to_owned())
                    .child(
                        div()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(tr("If sign-in doesn't return to T3 Code, paste the URL from the final localhost page.")),
                    )
                    .child(field(&input, !editable || pending.is_some(), window, cx))
                    .child(
                        button(
                            SharedString::from(format!("provider-codex-connect-{id}")),
                            Variant::Outline,
                            can_connect,
                            cx,
                        )
                        .child(tr("Connect"))
                        .debug_selector({
                            let id = instance.id.clone();
                            move || format!("provider-codex-connect-{id}")
                        })
                        .on_click(move |_, window, cx| {
                            let env = env.clone();
                            let id = id.clone();
                            view.update(cx, |this, cx| {
                                this.complete_codex_callback(&env, &id, window, cx)
                            });
                        }),
                    )
                    .into_any_element(),
            );
        }
        if let Some(error) = auth_error.or(install_error) {
            rows.push(
                v_flex()
                    .px_4()
                    .py_2()
                    .child(problem(error, cx))
                    .into_any_element(),
            );
        }
        rows
    }

    fn codex_account_description(
        &self,
        instance: &InstanceRow,
        account: &AccountView,
        state: DescriptionState<'_>,
    ) -> String {
        let DescriptionState {
            auth,
            install,
            methods,
            signed_in,
            auth_active,
            install_active,
        } = state;
        if let Some(handoff) = account.handoff.as_ref() {
            if handoff.finished.is_some() && !account.transfer_failed {
                return "Finishing sign-in...".to_owned();
            }
            if let Some(auth) = handoff.auth.as_ref() {
                if auth.phase == "waiting"
                    && let Some(email) =
                        codex_accounts::account_email(methods, &account.requested_method)
                {
                    return format!("Continue as {email} on OpenAI.");
                }
                return auth
                    .message
                    .clone()
                    .unwrap_or_else(|| "Finish signing in in your browser.".to_owned());
            }
            return "Starting sign-in...".to_owned();
        }
        if auth_active {
            if auth.is_some_and(|auth| auth.phase == "waiting")
                && let Some(email) =
                    codex_accounts::account_email(methods, &account.requested_method)
            {
                return format!("Continue as {email} on OpenAI.");
            }
            return auth
                .and_then(|auth| auth.message.clone())
                .unwrap_or_else(|| "Finish signing in in your browser.".to_owned());
        }
        if install_active {
            return match install {
                Some(install) if install.phase == "downloading" => match install.total_bytes {
                    Some(total) => format!(
                        "Downloading {:.1} MB of {:.1} MB.",
                        install.downloaded_bytes as f64 / 1_000_000.0,
                        total as f64 / 1_000_000.0
                    ),
                    None => format!(
                        "Downloading {:.1} MB.",
                        install.downloaded_bytes as f64 / 1_000_000.0
                    ),
                },
                Some(install) if install.phase == "extracting" => "Installing Codex.".to_owned(),
                Some(install) if install.phase == "verifying" => "Checking Codex.".to_owned(),
                _ => "Installing Codex.".to_owned(),
            };
        }
        if signed_in {
            return match instance.auth.email.as_deref().map(str::trim) {
                Some(email) if !email.is_empty() => format!(
                    "Signed in as {}.",
                    crate::settings_source_control::redacted(email)
                ),
                _ => "Signed in with ChatGPT.".to_owned(),
            };
        }
        codex_accounts::reconnect_email(methods)
            .map(str::to_owned)
            .unwrap_or_else(|| "Use your ChatGPT subscription.".to_owned())
    }

    pub(super) fn codex_account_section(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.codex_managed_instance(environment, instance) {
            return None;
        }
        let key = if editable {
            self.ensure_codex_account_session(environment, instance, cx)
        } else {
            setup::setup_key(environment, &instance.id)
        };
        let rows = self.codex_account_rows(environment, instance, editable, window, cx, &key);
        Some(section(tr("Setup"), flat_group(rows, cx)).into_any_element())
    }
}

fn valid_web_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        click, draw, environment, expect_call, open_with_overlay, permissions, provider, scope,
        scope_data, seed, select_environment,
    };
    use super::*;
    use crate::permissions::ScopeRequirement;
    use gpui::VisualTestContext;

    fn grants() -> crate::permissions::PermissionState {
        permissions(&[
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::ProvidersManage,
            ScopeRequirement::SettingsWrite,
        ])
    }

    fn managed(auth: Value) -> Value {
        let mut provider = provider("codex", "codex", "ChatGPT - Personal", Value::Null);
        provider["setup"] = json!({"canAuthenticate": true, "canInstall": true});
        provider["installed"] = json!(true);
        provider["auth"] = auth;
        provider
    }

    fn managed_settings(instance_id: &str) -> Value {
        json!({"providerInstances": {instance_id: {
            "driver": "codex",
            "enabled": true,
            "config": {"enabled": true, "setupMode": "managed"}
        }}})
    }

    fn install(version: &str, installed_version: Option<&str>) -> Value {
        json!({
            "driver": "codex",
            "operationId": null,
            "phase": "succeeded",
            "downloadedBytes": 0,
            "totalBytes": null,
            "version": version,
            "installedVersion": installed_version,
            "executablePath": installed_version.map(|_| "/managed/codex"),
            "source": "managed",
            "canRemove": false,
            "message": null
        })
    }

    fn auth(phase: &str, methods: Value, interaction: Value) -> Value {
        json!({
            "instanceId": "codex",
            "phase": phase,
            "flowId": "flow-1",
            "authorizationUrl": null,
            "message": null,
            "methods": methods,
            "interaction": interaction
        })
    }

    fn methods() -> Value {
        json!([
            {
                "id": "chatgpt",
                "name": "Sign in with ChatGPT",
                "description": null,
                "accountEmail": "saved-account"
            },
            {
                "id": "chatgpt-profile:one",
                "name": "profile-one · Connection 1",
                "description": null,
                "accountEmail": "profile-one",
                "canRemove": true
            }
        ])
    }

    fn browser() -> Value {
        json!({
            "type": "browser",
            "id": "browser-1",
            "url": "https://auth.example.com/authorize",
            "requiresConsent": false,
            "acceptsCallback": true
        })
    }

    fn send(
        panel: &Entity<ProvidersPanel>,
        cx: &mut VisualTestContext,
        token: u64,
        event: CallEvent,
    ) {
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.on_call(token, event, cx)));
    }

    fn seed_managed(
        panel: &Entity<ProvidersPanel>,
        cx: &mut VisualTestContext,
        instance_id: &str,
        provider: Value,
    ) {
        seed(
            panel,
            cx,
            json!([provider]),
            managed_settings(instance_id),
            None,
        );
    }

    #[gpui::test]
    fn codex_account_row_connects_saved_accounts_and_completes_callbacks(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, cx) = open_with_overlay(cx, scope(grants()));
        seed_managed(
            &panel,
            cx,
            "codex",
            managed(json!({"status": "unauthenticated"})),
        );
        draw(cx);
        let (install_token, install_call, _) = expect_call(&calls);
        assert_eq!(install_call, Call::ProviderInstallSubscribe);
        let (auth_token, auth_call, _) = expect_call(&calls);
        assert_eq!(auth_call, Call::ProviderAuthSubscribe);
        send(
            &panel,
            cx,
            install_token,
            CallEvent::Progress(install("1.0.0", Some("1.0.0"))),
        );
        send(
            &panel,
            cx,
            auth_token,
            CallEvent::Progress(auth("idle", methods(), Value::Null)),
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-codex-continue-codex").is_some());
        assert!(cx.debug_bounds("provider-codex-different-codex").is_some());
        assert!(cx.debug_bounds("provider-codex-existing-codex").is_some());
        assert!(cx.debug_bounds("provider-codex-disconnect-codex").is_none());

        click(cx, "provider-codex-continue-codex");
        draw(cx);
        assert!(cx.debug_bounds("provider-codex-account-option-0").is_some());
        click(cx, "provider-codex-account-different");
        click(cx, "provider-codex-picker-continue");
        let (start_token, start_call, payload) = expect_call(&calls);
        assert_eq!(start_call, Call::ProviderAuthStart);
        assert_eq!(payload["methodId"], json!(CHATGPT_CHANGE_ACCOUNT_METHOD_ID));

        send(
            &panel,
            cx,
            start_token,
            CallEvent::Done(auth("waiting", methods(), browser())),
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-codex-callback-help").is_some());
        let key = setup::setup_key("primary", "codex");
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let input = panel
                    .codex_accounts
                    .accounts
                    .get(&key)
                    .and_then(|account| account.callback.clone())
                    .expect("callback input");
                input.update(cx, |input, cx| {
                    input.set_value(
                        "http://127.0.0.1:49152/auth/callback?code=test-code",
                        window,
                        cx,
                    );
                });
            });
        });
        click(cx, "provider-codex-connect-codex");
        let (_, complete_call, payload) = expect_call(&calls);
        assert_eq!(complete_call, Call::ProviderAuthComplete);
        assert_eq!(
            payload["callbackUrl"],
            json!("http://127.0.0.1:49152/auth/callback?code=test-code")
        );
    }

    #[gpui::test]
    fn codex_account_row_updates_changes_and_disconnects(cx: &mut gpui::TestAppContext) {
        let (panel, calls, cx) = open_with_overlay(cx, scope(grants()));
        seed_managed(
            &panel,
            cx,
            "codex",
            managed(json!({"status": "authenticated", "email": "test-account"})),
        );
        draw(cx);
        let (install_token, _, _) = expect_call(&calls);
        let (auth_token, _, _) = expect_call(&calls);
        send(
            &panel,
            cx,
            install_token,
            CallEvent::Progress(install("2.0.0", Some("1.0.0"))),
        );
        send(
            &panel,
            cx,
            auth_token,
            CallEvent::Progress(auth("succeeded", methods(), Value::Null)),
        );
        let (_, refresh_call, _) = expect_call(&calls);
        assert_eq!(refresh_call, Call::RefreshProviders);
        draw(cx);
        assert!(cx.debug_bounds("provider-codex-update-codex").is_some());
        assert!(cx.debug_bounds("provider-codex-change-codex").is_some());
        assert!(cx.debug_bounds("provider-codex-disconnect-codex").is_some());

        click(cx, "provider-codex-update-codex");
        let (update_token, update_call, payload) = expect_call(&calls);
        assert_eq!(update_call, Call::ProviderInstallStart);
        assert_eq!(payload, json!({"instanceId": "codex"}));
        send(
            &panel,
            cx,
            update_token,
            CallEvent::Done(install("2.0.0", Some("2.0.0"))),
        );
        draw(cx);
        click(cx, "provider-codex-change-codex");
        draw(cx);
        assert!(cx.debug_bounds("provider-codex-account-option-0").is_some());
    }

    #[gpui::test]
    fn codex_account_disconnect_sends_scoped_logout(cx: &mut gpui::TestAppContext) {
        let (panel, calls, cx) = open_with_overlay(cx, scope(grants()));
        seed_managed(
            &panel,
            cx,
            "codex",
            managed(json!({"status": "authenticated", "email": "test-account"})),
        );
        draw(cx);
        let (install_token, _, _) = expect_call(&calls);
        let (auth_token, _, _) = expect_call(&calls);
        send(
            &panel,
            cx,
            install_token,
            CallEvent::Progress(install("1.0.0", Some("1.0.0"))),
        );
        send(
            &panel,
            cx,
            auth_token,
            CallEvent::Progress(auth("idle", methods(), Value::Null)),
        );
        draw(cx);
        click(cx, "provider-codex-disconnect-codex");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::ProviderAuthLogout);
        assert_eq!(payload, json!({"instanceId": "codex"}));
    }

    #[gpui::test]
    fn codex_account_can_switch_to_the_existing_cli(cx: &mut gpui::TestAppContext) {
        let (panel, calls, cx) = open_with_overlay(cx, scope(grants()));
        seed_managed(
            &panel,
            cx,
            "codex",
            managed(json!({"status": "unauthenticated"})),
        );
        draw(cx);
        let (install_token, _, _) = expect_call(&calls);
        let (auth_token, _, _) = expect_call(&calls);
        send(
            &panel,
            cx,
            install_token,
            CallEvent::Progress(install("1.0.0", Some("1.0.0"))),
        );
        send(
            &panel,
            cx,
            auth_token,
            CallEvent::Progress(auth("idle", methods(), Value::Null)),
        );
        draw(cx);
        click(cx, "provider-codex-existing-codex");
        let (_, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        let mutation = &payload["providerInstanceMutation"];
        assert_eq!(mutation["operation"], json!("upsert"));
        assert_eq!(mutation["instance"]["enabled"], json!(true));
        assert_eq!(
            mutation["instance"]["config"]["setupMode"],
            json!("existing")
        );
    }

    #[gpui::test]
    fn add_codex_account_dialog_creates_managed_instance_and_starts_setup(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, cx) = open_with_overlay(cx, scope(grants()));
        seed_managed(
            &panel,
            cx,
            "codex",
            managed(json!({"status": "authenticated", "email": "test-account"})),
        );
        draw(cx);
        while calls.try_recv().is_ok() {}
        click(cx, "provider-add-icon");
        click(cx, "provider-add-codex-account");
        draw(cx);
        assert!(
            cx.debug_bounds("provider-codex-multiple-accounts-note")
                .is_some()
        );
        let name = cx.update(|_, cx| {
            panel
                .read(cx)
                .codex_accounts
                .add_dialog
                .as_ref()
                .unwrap()
                .name
                .clone()
        });
        cx.update(|window, cx| {
            name.update(cx, |input, cx| input.set_value("Work", window, cx));
        });
        click(cx, "provider-codex-account-continue");
        let (create_token, call, payload) = expect_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        let mutation = &payload["providerInstanceMutation"];
        assert_eq!(mutation["operation"], json!("create"));
        assert_eq!(mutation["instance"]["displayName"], json!("ChatGPT - Work"));
        assert_eq!(
            mutation["instance"]["config"]["setupMode"],
            json!("managed")
        );
        let instance_id = mutation["instanceId"].as_str().unwrap().to_owned();
        assert!(instance_id.starts_with("codex_"));
        send(
            &panel,
            cx,
            create_token,
            CallEvent::Done(json!({"settings": {}})),
        );

        let mut created = managed(json!({"status": "unauthenticated"}));
        created["instanceId"] = json!(instance_id);
        created["displayName"] = json!("ChatGPT - Work");
        seed_managed(&panel, cx, &instance_id, created);
        draw(cx);
        let (install_stream_token, install_call, _) = expect_call(&calls);
        assert_eq!(install_call, Call::ProviderInstallSubscribe);
        let (_, auth_call, _) = expect_call(&calls);
        assert_eq!(auth_call, Call::ProviderAuthSubscribe);
        let (install_token, start_call, start_payload) = expect_call(&calls);
        assert_eq!(start_call, Call::ProviderInstallStart);
        assert_eq!(start_payload, json!({"instanceId": instance_id}));
        send(
            &panel,
            cx,
            install_token,
            CallEvent::Done(install("1.0.0", None)),
        );
        assert!(calls.try_recv().is_err());
        send(
            &panel,
            cx,
            install_stream_token,
            CallEvent::Progress(install("1.0.0", Some("1.0.0"))),
        );
        let (_, auth_start_call, auth_start_payload) = expect_call(&calls);
        assert_eq!(auth_start_call, Call::ProviderAuthStart);
        assert_eq!(auth_start_payload["methodId"], json!(CHATGPT_METHOD_ID));
    }

    #[gpui::test]
    fn linked_codex_account_uses_primary_handoff_and_imports_profile(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-codex";
        let (panel, primary_calls, cx) = open_with_overlay(
            cx,
            scope_data(vec![
                environment("primary", grants()),
                environment(linked, grants()),
            ]),
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        select_environment(&panel, cx, linked);
        let Ok(Action::Call { token, call, .. }) = linked_calls.try_recv() else {
            panic!("linked config read");
        };
        assert_eq!(call, Call::GetConfig);
        send(
            &panel,
            cx,
            token,
            CallEvent::Done(json!({
                "providers": [managed(json!({"status": "unauthenticated"}))],
                "settings": managed_settings("codex"),
                "managedPolicy": null
            })),
        );
        draw(cx);
        let (install_token, install_call, _) = expect_call(&linked_calls);
        assert_eq!(install_call, Call::ProviderInstallSubscribe);
        let (auth_token, auth_call, _) = expect_call(&linked_calls);
        assert_eq!(auth_call, Call::ProviderAuthSubscribe);
        send(
            &panel,
            cx,
            install_token,
            CallEvent::Progress(install("1.0.0", Some("1.0.0"))),
        );
        send(
            &panel,
            cx,
            auth_token,
            CallEvent::Progress(auth(
                "idle",
                json!([{"id": "chatgpt", "name": "Sign in with ChatGPT", "description": null}]),
                Value::Null,
            )),
        );
        draw(cx);
        assert!(primary_calls.try_recv().is_err());

        click(cx, "provider-codex-continue-codex");
        let (reconnect_token, reconnect_call, reconnect_payload) = expect_call(&linked_calls);
        assert_eq!(reconnect_call, Call::ChatGptReconnectProfile);
        assert_eq!(
            reconnect_payload,
            json!({"instanceId": "codex", "methodId": "chatgpt"})
        );
        send(&panel, cx, reconnect_token, CallEvent::Done(Value::Null));

        let (handoff_token, handoff_call, handoff_payload) = expect_call(&primary_calls);
        assert_eq!(handoff_call, Call::ChatGptHandoffSubscribe);
        assert_eq!(handoff_payload["instanceId"], json!("codex"));
        assert_eq!(handoff_payload["environmentId"], json!(linked));
        assert_eq!(handoff_payload["profile"], Value::Null);
        assert!(handoff_payload["attemptId"].as_str().is_some());
        send(
            &panel,
            cx,
            handoff_token,
            CallEvent::Progress(json!({
                "phase": "auth",
                "state": auth("waiting", json!([]), browser())
            })),
        );
        draw(cx);
        assert!(cx.debug_bounds("provider-codex-open-codex").is_some());
        click(cx, "provider-codex-open-codex");
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://auth.example.com/authorize")
        );

        send(
            &panel,
            cx,
            handoff_token,
            CallEvent::Progress(json!({
                "phase": "finished",
                "profile": transferred_profile()
            })),
        );
        let (import_token, import_call, import_payload) = expect_call(&linked_calls);
        assert_eq!(import_call, Call::ChatGptImportProfile);
        assert_eq!(import_payload["instanceId"], json!("codex"));
        assert_eq!(
            import_payload["profile"]["credentials"]["accessToken"],
            json!("test-access-token")
        );
        send(
            &panel,
            cx,
            import_token,
            CallEvent::Done(auth("succeeded", methods(), Value::Null)),
        );
        let (_, refresh_call, _) = expect_call(&linked_calls);
        assert_eq!(refresh_call, Call::RefreshProviders);
        crate::environments::set_sender_for_test(linked, None);
    }

    fn transferred_profile() -> Value {
        json!({
            "registration": {
                "clientId": "oaiapp_test",
                "subject": "subject",
                "email": "test-account",
                "connectionLabel": "Connection 1",
                "sharingEnabled": true
            },
            "credentials": {
                "clientId": "oaiapp_test",
                "accessToken": "test-access-token",
                "refreshToken": null,
                "idToken": "test-id-token",
                "issuer": "https://auth.openai.com",
                "expiresAt": 4_000_000_000.0,
                "earliestRefreshAt": null,
                "scopes": ["openid", "chatgpt.tokens.use.direct"],
                "subject": "subject",
                "email": "test-account"
            }
        })
    }
}
