//! Settings > Sharing & access > T3 Connect devices (`ConnectDeviceApprovalSettings.tsx`): the
//! pending approvals, the trusted devices, and the revoke dialog that can require approval first.

use super::components::{group, note_row, section};
use super::devices_panel::widgets::{Variant, button, dialog_of, problem, xs_button};
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::ScopeRequirement;
use crate::projects::MachineKind;
use crate::providers::ManagedPolicy;
use crate::settings_access::{
    self, AccessMutation, AccessMutationResult, AccessSnapshot, ConnectDevice, PairingLink,
};
use crate::settings_access_devices;
use crate::settings_labs::Environment;
use crate::status::CallEvent;
use gpui_component::Disableable;
use gpui_component::checkbox::Checkbox;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone)]
struct RequestKey {
    token: u64,
    environment: String,
    generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mutation {
    Approve,
    Deny,
    Revoke,
    RequireApproval,
    SetApproval(bool),
}

/// The selected environment's `server.getConfig` facts used by the access card.
#[derive(Clone, Debug, Default)]
pub(super) struct ConfigFacts {
    pub loaded: bool,
    pub managed_policy: Option<ManagedPolicy>,
    pub environment_name: bool,
    pub environment_icon: bool,
    pub detected_machine: Option<MachineKind>,
    pub preview_tunnel: Option<bool>,
    /// `server.getConfig.directEndpoints`, from the selected environment's own config reply.
    pub direct_endpoints: Vec<settings_access::ServerDirectEndpoint>,
    /// `server.getConfig.auth.policy`.
    pub auth_policy: Option<String>,
    /// `server.getConfig.remoteOpenTargets` tailscale host, which is the MagicDNS name.
    pub tailscale_host: Option<String>,
    /// `environment.capabilities.mcpApprovalCodes`: the server mints `AUTO-…` app approvals.
    pub mcp_approval_codes: bool,
    pub discovery_failed: bool,
}

/// The `Require approval for new devices` row.
#[derive(Clone, Debug)]
pub(super) struct ApprovalControl {
    pub required: bool,
    pub disabled_reason: Option<String>,
    pub saving: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
struct PendingMutation {
    mutation: Mutation,
    subject: String,
    environment: String,
    generation: u64,
}

#[derive(Clone, PartialEq, Eq)]
enum Busy {
    Request(String),
    Device(String),
}

struct RevokeDialog {
    title: String,
    thumbprint: String,
    environment: String,
    generation: u64,
    turn_on_approval: bool,
    busy: bool,
    error: Option<String>,
}

pub(super) struct AccessDevicesPanel {
    actions: ActionSender,
    environment: Option<String>,
    generation: u64,
    can_read: bool,
    can_write: bool,
    /// The server sent `connectDevices`; older servers hide the section.
    supported: bool,
    loaded: bool,
    approval_required: Option<bool>,
    approval_saving: bool,
    approval_error: Option<String>,
    /// The catalog's value is newer than a config reply still in flight.
    approval_from_catalog: bool,
    config_loaded: bool,
    config_request: Option<RequestKey>,
    /// `server.getConfig` needs orchestration:read even when access:read is absent.
    config_permission: bool,
    details_attempted: bool,
    details_loaded: bool,
    managed_policy: Option<ManagedPolicy>,
    environment_name: bool,
    environment_icon: bool,
    detected_machine: Option<MachineKind>,
    preview_tunnel: Option<bool>,
    direct_endpoints: Vec<settings_access::ServerDirectEndpoint>,
    auth_policy: Option<String>,
    tailscale_host: Option<String>,
    mcp_approval_codes: bool,
    discovery_failed: bool,
    requests: Vec<PairingLink>,
    devices: Vec<ConnectDevice>,
    pending: HashMap<u64, PendingMutation>,
    busy: Option<Busy>,
    revoke_dialog: Option<RevokeDialog>,
    error: Option<String>,
}

impl AccessDevicesPanel {
    pub(super) fn new(actions: ActionSender) -> Self {
        Self {
            actions,
            environment: None,
            generation: 0,
            can_read: false,
            can_write: false,
            supported: false,
            loaded: false,
            approval_required: None,
            approval_saving: false,
            approval_error: None,
            approval_from_catalog: false,
            config_loaded: false,
            config_request: None,
            config_permission: false,
            details_attempted: false,
            details_loaded: false,
            managed_policy: None,
            environment_name: false,
            environment_icon: false,
            detected_machine: None,
            preview_tunnel: None,
            direct_endpoints: Vec::new(),
            auth_policy: None,
            tailscale_host: None,
            mcp_approval_codes: false,
            discovery_failed: false,
            requests: Vec::new(),
            devices: Vec::new(),
            pending: HashMap::new(),
            busy: None,
            revoke_dialog: None,
            error: None,
        }
    }

    fn sender_for(&self) -> Option<ActionSender> {
        match self.environment.as_deref() {
            Some(settings_access::PRIMARY_ENVIRONMENT) => Some(self.actions.clone()),
            Some(environment) => crate::environments::sender(environment),
            None => None,
        }
    }

    fn clear(&mut self) {
        self.environment = None;
        self.can_read = false;
        self.can_write = false;
        self.supported = false;
        self.loaded = false;
        self.approval_required = None;
        self.approval_saving = false;
        self.approval_error = None;
        self.approval_from_catalog = false;
        self.config_loaded = false;
        self.config_request = None;
        self.config_permission = false;
        self.details_attempted = false;
        self.details_loaded = false;
        self.managed_policy = None;
        self.environment_name = false;
        self.environment_icon = false;
        self.detected_machine = None;
        self.preview_tunnel = None;
        self.direct_endpoints.clear();
        self.auth_policy = None;
        self.tailscale_host = None;
        self.mcp_approval_codes = false;
        self.discovery_failed = false;
        self.requests.clear();
        self.devices.clear();
        self.pending.clear();
        self.busy = None;
        self.revoke_dialog = None;
        self.error = None;
    }

    /// The environment, permission, and snapshot the access panel currently holds.
    pub(super) fn sync(
        &mut self,
        environment: Option<&Environment>,
        generation: u64,
        snapshot: Option<&AccessSnapshot>,
        cx: &mut Context<Self>,
    ) {
        let Some(environment) = environment else {
            self.clear();
            cx.notify();
            return;
        };
        let changed = self.environment.as_deref() != Some(environment.id.as_str())
            || self.generation != generation;
        if changed {
            self.clear();
            self.environment = Some(environment.id.clone());
            self.generation = generation;
        }
        self.can_read = settings_access::can_read(&environment.permission, environment.connected);
        self.can_write = settings_access::can_write(&environment.permission, environment.connected);
        self.config_permission = environment.connected
            && environment
                .permission
                .grants(ScopeRequirement::OrchestrationRead);
        if !self.config_permission {
            self.approval_required = None;
            self.approval_from_catalog = false;
            self.config_loaded = false;
            self.config_request = None;
            self.details_attempted = false;
            self.details_loaded = false;
            self.managed_policy = None;
            self.environment_name = false;
            self.environment_icon = false;
            self.detected_machine = None;
            self.preview_tunnel = None;
            self.direct_endpoints.clear();
            self.auth_policy = None;
            self.tailscale_host = None;
            self.mcp_approval_codes = false;
            self.discovery_failed = false;
        }
        if !self.can_read {
            self.supported = false;
            self.loaded = false;
            self.requests.clear();
            self.devices.clear();
            self.pending.clear();
            self.busy = None;
            self.revoke_dialog = None;
            self.approval_saving = false;
            cx.notify();
            return;
        }
        if let Some(snapshot) = snapshot {
            self.loaded = true;
            self.supported = snapshot.connect_devices.is_some();
            self.requests = snapshot
                .pairing_links
                .iter()
                .filter(|link| link.connect_device_request.is_some())
                .cloned()
                .collect();
            self.devices = snapshot.connect_devices.clone().unwrap_or_default();
        } else {
            self.loaded = false;
            self.supported = false;
            self.requests.clear();
            self.devices.clear();
        }
        if !self.can_write {
            self.pending.clear();
            self.busy = None;
            self.revoke_dialog = None;
            self.approval_saving = false;
        } else if !self.supported {
            self.pending
                .retain(|_, pending| matches!(pending.mutation, Mutation::SetApproval(_)));
            self.busy = None;
            self.revoke_dialog = None;
        }
        if self.config_permission {
            self.ensure_config();
        }
        cx.notify();
    }

    /// `requireConnectDeviceApproval` from the selected environment's `server.getConfig`.
    fn ensure_config(&mut self) {
        self.ensure_config_inner(false);
    }

    /// The access card needs the managed policy and environment capabilities even when the
    /// server has no connect-device list, so it asks for the config on every environment.
    pub(super) fn ensure_config_for_access(&mut self) {
        self.ensure_config_inner(true);
    }

    fn ensure_config_inner(&mut self, for_access: bool) {
        if !self.config_permission || self.config_request.is_some() {
            return;
        }
        if !for_access && !self.supported {
            return;
        }
        if self.config_loaded && self.details_loaded {
            return;
        }
        if for_access && self.details_attempted && !self.details_loaded {
            return;
        }
        if !for_access && self.config_loaded {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        self.details_attempted = true;
        let Some(sender) = self.sender_for() else {
            self.config_loaded = true;
            return;
        };
        let token = settings_access::next_token();
        let sent = sender
            .try_send(Action::Call {
                token,
                call: Call::GetConfig,
                payload: json!({}),
            })
            .is_ok();
        if sent {
            self.config_request = Some(RequestKey {
                token,
                environment,
                generation: self.generation,
            });
            self.discovery_failed = false;
        } else {
            self.config_loaded = true;
            self.discovery_failed = true;
        }
    }

    pub(super) fn config_facts(&self) -> ConfigFacts {
        ConfigFacts {
            loaded: self.details_loaded,
            managed_policy: self.managed_policy.clone(),
            environment_name: self.environment_name,
            environment_icon: self.environment_icon,
            detected_machine: self.detected_machine,
            preview_tunnel: self.preview_tunnel,
            direct_endpoints: self.direct_endpoints.clone(),
            auth_policy: self.auth_policy.clone(),
            tailscale_host: self.tailscale_host.clone(),
            mcp_approval_codes: self.mcp_approval_codes,
            discovery_failed: self.discovery_failed,
        }
    }

    pub(super) fn set_preview_tunnel(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.preview_tunnel.is_some() {
            self.preview_tunnel = Some(enabled);
            cx.notify();
        }
    }

    pub(super) fn approval_control(&self) -> Option<ApprovalControl> {
        if !self.config_loaded {
            return None;
        }
        Some(ApprovalControl {
            required: self.approval_required?,
            disabled_reason: self.approval_block(),
            saving: self.approval_saving,
            error: self.approval_error.clone(),
        })
    }

    fn approval_block(&self) -> Option<String> {
        if let Some(policy) = self.managed_policy.as_ref()
            && (policy.connect_disabled() || policy.locks("requireConnectDeviceApproval"))
        {
            return Some(policy.managed_message());
        }
        (!self.can_write).then(|| tr("Your session does not have permission to manage access."))
    }

    /// The row's write, with its own pending state so a stale reply cannot flip the switch.
    pub(super) fn set_approval_required(&mut self, required: bool, cx: &mut Context<Self>) {
        if self.approval_block().is_some()
            || !self.config_loaded
            || self.approval_required.is_none()
            || self.approval_saving
            || self.approval_required == Some(required)
        {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender_for() else {
            self.approval_error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        let sent = sender
            .try_send(Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: json!({ "patch": { "requireConnectDeviceApproval": required } }),
            })
            .is_ok();
        if sent {
            self.pending.insert(
                token,
                PendingMutation {
                    mutation: Mutation::SetApproval(required),
                    subject: String::new(),
                    environment,
                    generation: self.generation,
                },
            );
            self.approval_saving = true;
            self.approval_error = None;
        } else {
            self.approval_error = Some("The environment's connection is unavailable.".to_owned());
        }
        cx.notify();
    }

    pub(super) fn set_approval_requirement(
        &mut self,
        environment: &str,
        required: bool,
        cx: &mut Context<Self>,
    ) {
        if self.environment.as_deref() != Some(environment) || !self.can_read {
            return;
        }
        if self
            .pending
            .values()
            .any(|pending| matches!(pending.mutation, Mutation::SetApproval(_)))
        {
            return;
        }
        self.config_loaded = true;
        self.approval_from_catalog = true;
        if self.approval_required != Some(required) {
            self.approval_required = Some(required);
            cx.notify();
        }
    }

    pub(super) fn owns_token(&self, token: u64) -> bool {
        self.config_request
            .as_ref()
            .is_some_and(|request| request.token == token)
            || self.pending.contains_key(&token)
    }

    pub(super) fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if self
            .config_request
            .as_ref()
            .is_some_and(|request| request.token == token)
        {
            let Some(request) = self.config_request.take() else {
                return;
            };
            if request.environment != self.environment.clone().unwrap_or_default()
                || request.generation != self.generation
            {
                return;
            }
            self.config_loaded = true;
            self.discovery_failed = false;
            if let CallEvent::Done(config) = &event {
                self.details_loaded = true;
                if !self.approval_from_catalog {
                    self.approval_required = config
                        .pointer("/settings/requireConnectDeviceApproval")
                        .and_then(Value::as_bool);
                }
                self.managed_policy = config
                    .get("managedPolicy")
                    .cloned()
                    .and_then(|policy| serde_json::from_value(policy).ok());
                self.environment_name = config
                    .pointer("/environment/capabilities/environmentName")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.environment_icon = config
                    .pointer("/environment/capabilities/environmentIcon")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.detected_machine = config
                    .pointer("/environment/platform/machine")
                    .and_then(Value::as_str)
                    .map(MachineKind::parse);
                self.preview_tunnel = config
                    .pointer("/environment/capabilities/previewTunnelSetting")
                    .and_then(Value::as_bool)
                    .filter(|supported| *supported)
                    .map(|_| {
                        config
                            .pointer("/settings/enablePreviewTunnel")
                            .and_then(Value::as_bool)
                            .unwrap_or(true)
                    });
                self.direct_endpoints = config
                    .get("directEndpoints")
                    .and_then(Value::as_array)
                    .map(|entries| {
                        entries
                            .iter()
                            .filter_map(|entry| serde_json::from_value(entry.clone()).ok())
                            .collect()
                    })
                    .unwrap_or_default();
                self.auth_policy = config
                    .pointer("/auth/policy")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                self.tailscale_host = config
                    .get("remoteOpenTargets")
                    .and_then(Value::as_array)
                    .and_then(|targets| {
                        targets.iter().find(|target| {
                            target.get("kind").and_then(Value::as_str) == Some("tailscale")
                        })
                    })
                    .and_then(|target| target.get("host").and_then(Value::as_str))
                    .map(str::to_owned);
                self.mcp_approval_codes = config
                    .pointer("/environment/capabilities/mcpApprovalCodes")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            } else {
                self.discovery_failed = true;
            }
            cx.notify();
            return;
        }
        let pending = self.pending.get(&token).cloned();
        let result = match event {
            CallEvent::Done(settings) => match pending.map(|pending| pending.mutation) {
                Some(Mutation::SetApproval(required)) => {
                    if settings["requireConnectDeviceApproval"].as_bool() == Some(required) {
                        Ok(())
                    } else {
                        Err("The environment did not confirm the new setting.".to_owned())
                    }
                }
                _ if settings["requireConnectDeviceApproval"].as_bool() == Some(true) => Ok(()),
                _ => Err("The environment did not confirm the new setting.".to_owned()),
            },
            CallEvent::Failed(message) => Err(message),
            CallEvent::Progress(_) => return,
        };
        self.finish_mutation(token, result, cx);
    }

    pub(super) fn on_mutation(
        &mut self,
        token: u64,
        result: Result<AccessMutationResult, String>,
        cx: &mut Context<Self>,
    ) {
        let result = result.and_then(|result| match result {
            AccessMutationResult::DeviceApproved(true) | AccessMutationResult::Revoked(true) => {
                Ok(())
            }
            AccessMutationResult::DeviceApproved(false) | AccessMutationResult::Revoked(false) => {
                Err("The device or request is no longer available.".to_owned())
            }
            _ => Err("The environment's answer could not be read.".to_owned()),
        });
        self.finish_mutation(token, result, cx);
    }

    fn finish_mutation(&mut self, token: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.get(&token).cloned() else {
            return;
        };
        if pending.environment != self.environment.clone().unwrap_or_default()
            || pending.generation != self.generation
        {
            self.pending.remove(&token);
            return;
        }
        let approval_write = matches!(pending.mutation, Mutation::SetApproval(_));
        if !self.can_write || (!self.supported && !approval_write) {
            self.pending.remove(&token);
            self.busy = None;
            self.revoke_dialog = None;
            self.approval_saving = false;
            cx.notify();
            return;
        }
        self.pending.remove(&token);
        match pending.mutation {
            Mutation::Approve | Mutation::Deny => {
                if self.busy == Some(Busy::Request(pending.subject.clone())) {
                    self.busy = None;
                }
                if let Err(message) = result {
                    let verb = if pending.mutation == Mutation::Approve {
                        "approve"
                    } else {
                        "deny"
                    };
                    self.error = Some(format!("Could not {verb} the device: {message}"));
                }
            }
            Mutation::Revoke => {
                if self.busy == Some(Busy::Device(pending.subject.clone())) {
                    self.busy = None;
                }
                match result {
                    Ok(()) => self.revoke_dialog = None,
                    Err(message) => {
                        let error = format!("Could not revoke the device: {message}");
                        if let Some(dialog) = self.revoke_dialog.as_mut() {
                            dialog.busy = false;
                            dialog.error = Some(error);
                        } else {
                            self.error = Some(error);
                        }
                    }
                }
            }
            Mutation::RequireApproval => match result {
                Ok(()) => {
                    self.approval_required = Some(true);
                    if self
                        .revoke_dialog
                        .as_ref()
                        .is_some_and(|dialog| dialog.thumbprint == pending.subject)
                    {
                        self.start_revoke(pending.subject, cx);
                    }
                }
                Err(message) => {
                    if let Some(dialog) = self.revoke_dialog.as_mut() {
                        dialog.busy = false;
                        dialog.error = Some(format!("Could not require approval: {message}"));
                    }
                }
            },
            Mutation::SetApproval(required) => match result {
                Ok(()) => {
                    self.approval_required = Some(required);
                    self.approval_saving = false;
                    self.approval_error = None;
                }
                Err(message) => {
                    self.approval_saving = false;
                    self.approval_error =
                        Some(format!("Could not change device approval: {message}"));
                }
            },
        }
        cx.notify();
    }

    fn send_request(
        &mut self,
        mutation: Mutation,
        subject: String,
        request: AccessMutation,
        cx: &mut Context<Self>,
    ) {
        if !self.can_write
            || !self.supported
            || self.busy.is_some()
            || self.revoke_dialog.is_some()
            || !self.requests.iter().any(|link| link.id == subject)
        {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender_for() else {
            self.error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        match sender.try_send(Action::AccessMutation {
            token,
            mutation: request,
        }) {
            Ok(()) => {
                self.pending.insert(
                    token,
                    PendingMutation {
                        mutation,
                        subject: subject.clone(),
                        environment,
                        generation: self.generation,
                    },
                );
                self.busy = Some(Busy::Request(subject));
                self.error = None;
            }
            Err(_) => {
                self.error = Some("The environment's connection is unavailable.".to_owned());
            }
        }
        cx.notify();
    }

    fn approve(&mut self, pairing_link_id: String, cx: &mut Context<Self>) {
        self.send_request(
            Mutation::Approve,
            pairing_link_id.clone(),
            AccessMutation::ApproveConnectDevice { pairing_link_id },
            cx,
        );
    }

    fn deny(&mut self, pairing_link_id: String, cx: &mut Context<Self>) {
        self.send_request(
            Mutation::Deny,
            pairing_link_id.clone(),
            AccessMutation::RevokePairingLink {
                id: pairing_link_id,
            },
            cx,
        );
    }

    fn request_revoke(&mut self, device: &ConnectDevice, cx: &mut Context<Self>) {
        if !self.can_write || !self.supported || self.busy.is_some() {
            return;
        }
        if self.approval_required != Some(true) {
            self.revoke_dialog = Some(RevokeDialog {
                title: format!("Revoke {}?", settings_access_devices::device_name(device)),
                thumbprint: device.proof_key_thumbprint.clone(),
                environment: self.environment.clone().unwrap_or_default(),
                generation: self.generation,
                turn_on_approval: true,
                busy: false,
                error: None,
            });
            cx.notify();
        } else {
            self.start_revoke(device.proof_key_thumbprint.clone(), cx);
        }
    }

    fn start_revoke(&mut self, thumbprint: String, cx: &mut Context<Self>) {
        if !self.can_write || !self.supported || self.busy.is_some() {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender_for() else {
            self.error = Some("The environment's connection is unavailable.".to_owned());
            self.revoke_dialog = None;
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        match sender.try_send(Action::AccessMutation {
            token,
            mutation: AccessMutation::RevokeConnectDevice {
                proof_key_thumbprint: thumbprint.clone(),
            },
        }) {
            Ok(()) => {
                self.pending.insert(
                    token,
                    PendingMutation {
                        mutation: Mutation::Revoke,
                        subject: thumbprint.clone(),
                        environment,
                        generation: self.generation,
                    },
                );
                self.busy = Some(Busy::Device(thumbprint));
                self.error = None;
            }
            Err(_) => {
                self.error = Some("The environment's connection is unavailable.".to_owned());
                self.revoke_dialog = None;
            }
        }
        cx.notify();
    }

    fn set_turn_on_approval(&mut self, turn_on: bool, cx: &mut Context<Self>) {
        if let Some(dialog) = self.revoke_dialog.as_mut()
            && !dialog.busy
        {
            dialog.turn_on_approval = turn_on;
            cx.notify();
        }
    }

    fn cancel_revoke(&mut self, cx: &mut Context<Self>) {
        if self
            .revoke_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.busy)
        {
            return;
        }
        self.revoke_dialog = None;
        cx.notify();
    }

    pub(super) fn close_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        if self.revoke_dialog.is_none() {
            return false;
        }
        self.cancel_revoke(cx);
        true
    }

    fn confirm_revoke(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.revoke_dialog.as_ref() else {
            return;
        };
        if dialog.busy || !self.can_write || !self.supported {
            return;
        }
        if dialog.environment != self.environment.clone().unwrap_or_default()
            || dialog.generation != self.generation
        {
            self.revoke_dialog = None;
            cx.notify();
            return;
        }
        let thumbprint = dialog.thumbprint.clone();
        let turn_on_approval = dialog.turn_on_approval;
        if !turn_on_approval || self.approval_required == Some(true) {
            if let Some(dialog) = self.revoke_dialog.as_mut() {
                dialog.busy = true;
            }
            self.start_revoke(thumbprint, cx);
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender_for() else {
            if let Some(dialog) = self.revoke_dialog.as_mut() {
                dialog.error = Some("The environment's connection is unavailable.".to_owned());
            }
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        match sender.try_send(Action::Call {
            token,
            call: Call::UpdateSettings,
            payload: json!({ "patch": { "requireConnectDeviceApproval": true } }),
        }) {
            Ok(()) => {
                self.pending.insert(
                    token,
                    PendingMutation {
                        mutation: Mutation::RequireApproval,
                        subject: thumbprint,
                        environment,
                        generation: self.generation,
                    },
                );
                if let Some(dialog) = self.revoke_dialog.as_mut() {
                    dialog.busy = true;
                    dialog.error = None;
                }
            }
            Err(_) => {
                if let Some(dialog) = self.revoke_dialog.as_mut() {
                    dialog.error = Some("The environment's connection is unavailable.".to_owned());
                }
            }
        }
        cx.notify();
    }

    fn request_row(&self, link: &PairingLink, cx: &mut Context<Self>) -> AnyElement {
        let Some(request) = link.connect_device_request.as_ref() else {
            return div().into_any_element();
        };
        let theme = Tokens::of(cx);
        let busy = self.busy == Some(Busy::Request(link.id.clone()));
        let enabled = self.can_write && self.busy.is_none();
        let view = cx.entity();
        let mono = cx.theme().mono_font_family.clone();
        let approve_id = format!("settings-access-connect-approve-{}", link.id);
        let deny_id = format!("settings-access-connect-deny-{}", link.id);
        h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_1()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{} · ", tr("Waiting for approval")))
                            .child(
                                div()
                                    .font_family(mono)
                                    .child(request.verification_code.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(settings_access_devices::request_description(request)),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        xs_button(deny_id.clone(), Variant::DestructiveOutline, enabled, cx)
                            .debug_selector(move || deny_id.clone())
                            .child(tr("Deny"))
                            .on_click({
                                let view = view.clone();
                                let id = link.id.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| this.deny(id.clone(), cx));
                                }
                            }),
                    )
                    .child(
                        xs_button(approve_id.clone(), Variant::Primary, enabled, cx)
                            .debug_selector(move || approve_id.clone())
                            .child(if busy { tr("Saving…") } else { tr("Approve") })
                            .on_click({
                                let id = link.id.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| this.approve(id.clone(), cx));
                                }
                            }),
                    ),
            )
            .into_any_element()
    }

    fn device_row(&self, device: &ConnectDevice, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let busy = self.busy == Some(Busy::Device(device.proof_key_thumbprint.clone()));
        let enabled = self.can_write && self.busy.is_none();
        let view = cx.entity();
        let revoke_id = format!(
            "settings-access-connect-revoke-{}",
            device.proof_key_thumbprint
        );
        h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(
                        settings_access_devices::describe_client(device.client.as_ref()),
                    ))
                    .child(
                        h_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .child(device.verification_code.clone()),
                            )
                            .child(div().child("·"))
                            .child(div().child(settings_access_devices::trusted_since(
                                &device.approved_at,
                            ))),
                    ),
            )
            .child(
                xs_button(revoke_id.clone(), Variant::DestructiveOutline, enabled, cx)
                    .debug_selector(move || revoke_id.clone())
                    .child(if busy {
                        tr("Revoking…")
                    } else {
                        tr("Revoke")
                    })
                    .on_click({
                        let device = device.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.request_revoke(&device, cx));
                        }
                    }),
            )
            .into_any_element()
    }

    pub(super) fn overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.revoke_dialog.as_ref()?;
        let busy = dialog.busy;
        let title = dialog.title.clone();
        let turn_on_approval = dialog.turn_on_approval;
        let error = dialog.error.clone();
        let theme = Tokens::of(cx);
        let checkbox = Checkbox::new("settings-access-connect-require-approval")
            .checked(turn_on_approval)
            .disabled(busy)
            .label("Require approval for new devices")
            .debug_selector(|| "settings-access-connect-require-approval".to_owned())
            .on_click({
                let view = cx.entity();
                move |checked, _, cx| {
                    view.update(cx, |this, cx| this.set_turn_on_approval(*checked, cx));
                }
            });
        let body = vec![
            v_flex()
                .gap_2()
                .child(checkbox)
                .child(
                    div()
                        .pl(px(26.))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr(
                            "The device has to be approved here before it can connect again.",
                        )),
                )
                .children(error.map(|error| {
                    div()
                        .debug_selector(|| "settings-access-connect-revoke-error".to_owned())
                        .child(problem(error, cx))
                }))
                .into_any_element(),
        ];
        let footer = vec![
            button(
                "settings-access-connect-revoke-cancel",
                Variant::Outline,
                !busy,
                cx,
            )
            .debug_selector(|| "settings-access-connect-revoke-cancel".to_owned())
            .child(tr("Cancel"))
            .on_click({
                let view = cx.entity();
                move |_, _, cx| view.update(cx, |this, cx| this.cancel_revoke(cx))
            })
            .into_any_element(),
            button(
                "settings-access-connect-revoke-confirm",
                Variant::Destructive,
                !busy,
                cx,
            )
            .debug_selector(|| "settings-access-connect-revoke-confirm".to_owned())
            .child(tr("Revoke"))
            .on_click({
                let view = cx.entity();
                move |_, _, cx| view.update(cx, |this, cx| this.confirm_revoke(cx))
            })
            .into_any_element(),
        ];
        Some(dialog_of(
            "settings-access-connect-revoke-dialog",
            420.,
            title,
            "Approval for new devices is off, so a revoked device signed in to your T3 Connect account can connect again on its own.",
            body,
            footer,
            {
                let view = cx.entity();
                move |_, cx| view.update(cx, |this, cx| this.cancel_revoke(cx))
            },
            cx,
        ))
    }
}

impl Render for AccessDevicesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.can_read || !self.supported {
            return div().into_any_element();
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(error) = &self.error {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .debug_selector(|| "settings-access-connect-error".to_owned())
                    .child(problem(error.clone(), cx))
                    .into_any_element(),
            );
        }
        if self.loaded && self.requests.is_empty() && self.devices.is_empty() {
            rows.push(
                note_row(
                    tr("No device has connected through T3 Connect yet."),
                    true,
                    cx,
                )
                .debug_selector(|| "settings-access-connect-empty".to_owned())
                .into_any_element(),
            );
        } else {
            rows.extend(
                self.requests
                    .iter()
                    .map(|request| self.request_row(request, cx)),
            );
            rows.extend(
                self.devices
                    .iter()
                    .map(|device| self.device_row(device, cx)),
            );
        }
        section(tr("T3 Connect devices"), group(rows, cx))
            .id("settings-access-connect-devices")
            .debug_selector(|| "settings-access-connect-devices".to_owned())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement, SessionGrants};
    use crate::projects::MachineKind;

    fn permission(scopes: &[&str]) -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        ))
    }

    fn access_permission() -> PermissionState {
        permission(&[
            ScopeRequirement::AccessRead.as_str(),
            ScopeRequirement::AccessWrite.as_str(),
            ScopeRequirement::OrchestrationRead.as_str(),
        ])
    }

    fn environment(id: &str, permission: PermissionState) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: false,
            permission,
        }
    }

    fn request(id: &str, code: &str, label: &str) -> Value {
        json!({
            "id": id,
            "subject": "t3-connect",
            "scopes": [],
            "createdAt": "2026-01-01T00:00:00.000Z",
            "expiresAt": "2026-01-02T00:00:00.000Z",
            "connectDeviceRequest": {
                "verificationCode": code,
                "client": {"label": label, "deviceType": "mobile", "os": "iOS"}
            }
        })
    }

    fn device(thumbprint: &str, code: &str, label: &str) -> Value {
        json!({
            "proofKeyThumbprint": thumbprint,
            "verificationCode": code,
            "client": {"label": label, "deviceType": "desktop", "os": "macOS"},
            "approvedAt": "2026-01-01T00:00:00.000Z"
        })
    }

    fn make_snapshot(requests: Value, devices: Value) -> AccessSnapshot {
        let mut snapshot = AccessSnapshot::default();
        snapshot
            .apply_json(json!({
                "version": 1,
                "revision": 1,
                "type": "snapshot",
                "payload": {
                    "pairingLinks": requests,
                    "clientSessions": [],
                    "connectDevices": devices,
                }
            }))
            .expect("snapshot");
        snapshot
    }

    struct Host {
        panel: Entity<AccessDevicesPanel>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div()
                .relative()
                .size_full()
                .child(self.panel.clone())
                .children(overlay)
        }
    }

    fn make_panel(
        cx: &mut gpui::TestAppContext,
        environment: Environment,
        snapshot: AccessSnapshot,
    ) -> (Entity<AccessDevicesPanel>, async_channel::Receiver<Action>) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let panel = cx.new(|_| AccessDevicesPanel::new(actions));
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.sync(Some(&environment), 1, Some(&snapshot), cx);
            });
        });
        (panel, calls)
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call, Value) {
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call,
                payload,
            } = action
            {
                return (token, call, payload);
            }
        }
        panic!("no RPC call");
    }

    fn next_mutation(calls: &async_channel::Receiver<Action>) -> (u64, AccessMutation) {
        match calls.try_recv().expect("an access mutation") {
            Action::AccessMutation { token, mutation } => (token, mutation),
            other => panic!("expected an access mutation, got {other:?}"),
        }
    }

    #[gpui::test]
    fn renders_pending_requests_trusted_devices_and_the_empty_state(cx: &mut gpui::TestAppContext) {
        let snapshot = make_snapshot(
            json!([request("link-1", "ABCD-1234", "Phone")]),
            json!([device("thumb-1", "WXYZ-5678", "Laptop")]),
        );
        let (panel, _calls) = make_panel(cx, environment("primary", access_permission()), snapshot);
        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-access-connect-devices").is_some());
        assert!(
            cx.debug_bounds("settings-access-connect-approve-link-1")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-connect-deny-link-1")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-connect-revoke-thumb-1")
                .is_some()
        );
        let (code, description) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let request = panel.requests[0]
                .connect_device_request
                .as_ref()
                .expect("request");
            (
                request.verification_code.clone(),
                settings_access_devices::request_description(request),
            )
        });
        assert_eq!(code, "ABCD-1234");
        assert_eq!(
            description,
            "Phone · iOS. Approve only if the device in front of you shows this code."
        );

        let empty = make_snapshot(json!([]), json!([]));
        let (panel, _calls) = make_panel(cx, environment("primary", access_permission()), empty);
        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-access-connect-empty").is_some());
    }

    #[gpui::test]
    fn older_servers_hide_the_devices_section(cx: &mut gpui::TestAppContext) {
        let mut legacy = AccessSnapshot::default();
        legacy
            .apply_json(json!({
                "version": 1,
                "revision": 1,
                "type": "snapshot",
                "payload": {"pairingLinks": [], "clientSessions": []}
            }))
            .expect("legacy snapshot");
        let (panel, calls) = make_panel(cx, environment("primary", access_permission()), legacy);
        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-access-connect-devices").is_none());
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn approve_and_deny_use_the_selected_environment_and_ignore_stale_replies(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-devices";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        cx.update(gpui_component::init);
        let (actions, primary_calls) = async_channel::unbounded();
        let panel = cx.new(|_| AccessDevicesPanel::new(actions));
        let primary = environment("primary", access_permission());
        let linked_environment = environment(linked, access_permission());
        let snapshot = make_snapshot(json!([request("link-1", "ABCD-1234", "Phone")]), json!([]));
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.sync(Some(&primary), 1, Some(&snapshot), cx)
            });
        });
        let (config_token, config_call, _) = next_call(&primary_calls);
        assert_eq!(config_call, Call::GetConfig);
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    config_token,
                    crate::status::CallEvent::Done(
                        json!({"settings": {"requireConnectDeviceApproval": true}}),
                    ),
                    cx,
                );
            });
        });

        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        click(cx, "settings-access-connect-approve-link-1");
        let (approve_token, mutation) = next_mutation(&primary_calls);
        assert_eq!(
            mutation,
            AccessMutation::ApproveConnectDevice {
                pairing_link_id: "link-1".to_owned()
            }
        );
        assert_eq!(mutation.path(), "/api/auth/connect-devices/approve");
        assert_eq!(mutation.payload(), Some(json!({"pairingLinkId": "link-1"})));
        assert!(cx.update(|_, cx| panel.read(cx).busy.is_some()));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.sync(Some(&linked_environment), 2, Some(&snapshot), cx);
            });
        });
        let (linked_config, linked_call, _) = next_call(&linked_calls);
        assert_eq!(linked_call, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    linked_config,
                    crate::status::CallEvent::Done(
                        json!({"settings": {"requireConnectDeviceApproval": true}}),
                    ),
                    cx,
                );
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.deny("link-1".to_owned(), cx));
        });
        let (deny_token, mutation) = next_mutation(&linked_calls);
        assert_eq!(
            mutation,
            AccessMutation::RevokePairingLink {
                id: "link-1".to_owned()
            }
        );
        assert_eq!(mutation.payload(), Some(json!({"id": "link-1"})));
        assert!(primary_calls.try_recv().is_err());

        // The reply to the previous environment's token cannot touch the new selection.
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(!panel.owns_token(approve_token));
                panel.on_mutation(approve_token, Err("stale".to_owned()), cx);
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_mutation(deny_token, Ok(AccessMutationResult::Revoked(true)), cx);
                assert!(panel.busy.is_none());
                assert!(panel.error.is_none());
            });
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn revoke_dialog_requires_approval_before_revoking(cx: &mut gpui::TestAppContext) {
        let snapshot = make_snapshot(json!([]), json!([device("thumb-1", "WXYZ-5678", "Laptop")]));
        let (panel, calls) = make_panel(
            cx,
            environment("primary", access_permission()),
            snapshot.clone(),
        );
        let (config_token, config_call, _) = next_call(&calls);
        assert_eq!(config_call, Call::GetConfig);
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    config_token,
                    crate::status::CallEvent::Done(
                        json!({"settings": {"requireConnectDeviceApproval": false}}),
                    ),
                    cx,
                );
            });
        });
        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        click(cx, "settings-access-connect-revoke-thumb-1");
        assert!(
            cx.debug_bounds("settings-access-connect-revoke-confirm")
                .is_some()
        );

        click(cx, "settings-access-connect-revoke-confirm");
        let (settings_token, settings_call, settings_payload) = next_call(&calls);
        assert_eq!(settings_call, Call::UpdateSettings);
        assert_eq!(
            settings_payload,
            json!({"patch": {"requireConnectDeviceApproval": true}})
        );
        assert!(calls.try_recv().is_err(), "revoke waits for the setting");

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    settings_token,
                    crate::status::CallEvent::Done(json!({"requireConnectDeviceApproval": true})),
                    cx,
                );
            });
        });
        let (revoke_token, mutation) = next_mutation(&calls);
        assert_eq!(
            mutation,
            AccessMutation::RevokeConnectDevice {
                proof_key_thumbprint: "thumb-1".to_owned()
            }
        );
        assert_eq!(mutation.path(), "/api/auth/connect-devices/revoke");
        assert_eq!(
            mutation.payload(),
            Some(json!({"proofKeyThumbprint": "thumb-1"}))
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_mutation(revoke_token, Ok(AccessMutationResult::Revoked(true)), cx);
                assert!(panel.revoke_dialog.is_none());
                assert!(panel.busy.is_none());
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-connect-revoke-confirm")
                .is_none()
        );
    }

    #[gpui::test]
    fn a_failed_approval_setting_keeps_the_dialog_and_never_revokes(cx: &mut gpui::TestAppContext) {
        let snapshot = make_snapshot(json!([]), json!([device("thumb-1", "WXYZ-5678", "Laptop")]));
        let (panel, calls) = make_panel(
            cx,
            environment("primary", access_permission()),
            snapshot.clone(),
        );
        let (config_token, _, _) = next_call(&calls);
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    config_token,
                    crate::status::CallEvent::Done(
                        json!({"settings": {"requireConnectDeviceApproval": false}}),
                    ),
                    cx,
                );
            });
        });
        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        click(cx, "settings-access-connect-revoke-thumb-1");
        click(cx, "settings-access-connect-revoke-confirm");
        let (settings_token, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    settings_token,
                    crate::status::CallEvent::Failed("settings are managed".to_owned()),
                    cx,
                );
                assert!(panel.revoke_dialog.is_some());
                assert_eq!(
                    panel.revoke_dialog.as_ref().unwrap().error.as_deref(),
                    Some("Could not require approval: settings are managed")
                );
            });
        });
        assert!(calls.try_recv().is_err());
        draw(cx);
        assert!(
            cx.debug_bounds("settings-access-connect-revoke-error")
                .is_some()
        );

        click(cx, "settings-access-connect-revoke-confirm");
        let (settings_token, call, _) = next_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        panel.update(cx, |panel, cx| {
            panel.on_call(
                settings_token,
                CallEvent::Done(json!({"requireConnectDeviceApproval": false})),
                cx,
            );
            assert!(panel.revoke_dialog.as_ref().unwrap().error.is_some());
        });
        assert!(calls.try_recv().is_err(), "revoke needs confirmed approval");
    }

    #[gpui::test]
    fn approval_already_on_revokes_directly_and_unchecking_skips_the_setting(
        cx: &mut gpui::TestAppContext,
    ) {
        let snapshot = make_snapshot(json!([]), json!([device("thumb-1", "WXYZ-5678", "Laptop")]));
        let (panel, calls) = make_panel(
            cx,
            environment("primary", access_permission()),
            snapshot.clone(),
        );
        let (config_token, _, _) = next_call(&calls);
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    config_token,
                    crate::status::CallEvent::Done(
                        json!({"settings": {"requireConnectDeviceApproval": true}}),
                    ),
                    cx,
                );
            });
        });
        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        click(cx, "settings-access-connect-revoke-thumb-1");
        let (_, mutation) = next_mutation(&calls);
        assert_eq!(
            mutation,
            AccessMutation::RevokeConnectDevice {
                proof_key_thumbprint: "thumb-1".to_owned()
            }
        );
        assert!(
            cx.debug_bounds("settings-access-connect-revoke-confirm")
                .is_none()
        );

        // Approval off, but the user clears the checkbox: revoke without writing settings.
        let (panel, calls) = make_panel(cx, environment("primary", access_permission()), snapshot);
        let (config_token, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_approval_requirement("primary", false, cx);
                panel.on_call(
                    config_token,
                    crate::status::CallEvent::Done(
                        json!({"settings": {"requireConnectDeviceApproval": true}}),
                    ),
                    cx,
                );
            });
        });
        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        click(cx, "settings-access-connect-revoke-thumb-1");
        click(cx, "settings-access-connect-require-approval");
        click(cx, "settings-access-connect-revoke-confirm");
        let (_, mutation) = next_mutation(&calls);
        assert_eq!(
            mutation,
            AccessMutation::RevokeConnectDevice {
                proof_key_thumbprint: "thumb-1".to_owned()
            }
        );
    }

    #[gpui::test]
    fn read_only_sessions_cannot_mutate(cx: &mut gpui::TestAppContext) {
        let read_only = permission(&[ScopeRequirement::AccessRead.as_str()]);
        let snapshot = make_snapshot(
            json!([request("link-1", "ABCD-1234", "Phone")]),
            json!([device("thumb-1", "WXYZ-5678", "Laptop")]),
        );
        let (panel, calls) = make_panel(cx, environment("primary", read_only), snapshot);
        assert!(calls.try_recv().is_err());
        let (_host, ref mut cx) = cx.add_window_view(|_, _| Host {
            panel: panel.clone(),
        });
        draw(cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.approve("link-1".to_owned(), cx);
                panel.deny("link-1".to_owned(), cx);
                panel.request_revoke(&panel.devices[0].clone(), cx);
            });
        });
        assert!(calls.try_recv().is_err());
        assert!(cx.update(|_, cx| panel.read(cx).revoke_dialog.is_none()));
    }
}
