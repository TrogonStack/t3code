//! Settings > Sharing & access (`ConnectionsSettings.tsx` with `view="access"`): the environment
//! picker, the current session's permissions, and authorized-client management.

mod dialogs;

use super::access_devices_panel::AccessDevicesPanel;
use super::components::{group, note_row, section, section_with_action};
use super::devices_panel::widgets::{Variant, problem, xs_button};
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::scope_pickers::{Picker, PickerStyle, picker};
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::settings_access::{
    self, AccessMutation, AccessMutationResult, AccessSnapshot, ClientSession, PRIMARY_ENVIRONMENT,
    PairingCredential, PairingLink,
};
use crate::settings_labs::{self, Environment};
use gpui::{Anchor, ClipboardItem, FontWeight, Subscription};
use gpui_component::popover::Popover;
use serde_json::json;
use std::collections::HashMap;

struct AccessRequest {
    token: u64,
    environment: String,
    generation: u64,
}

struct PendingAccessMutation {
    token: u64,
    environment: String,
    generation: u64,
    mutation: AccessMutation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MutationTarget {
    Create,
    Pairing(String),
    Client(String),
    Device(String),
    Others,
}

impl From<&AccessMutation> for MutationTarget {
    fn from(mutation: &AccessMutation) -> Self {
        match mutation {
            AccessMutation::CreatePairing { .. } => Self::Create,
            AccessMutation::RevokePairingLink { id } => Self::Pairing(id.clone()),
            AccessMutation::RevokeClient { session_id } => Self::Client(session_id.clone()),
            AccessMutation::RevokeOtherClients => Self::Others,
            AccessMutation::ApproveConnectDevice { pairing_link_id } => {
                Self::Pairing(pairing_link_id.clone())
            }
            AccessMutation::RevokeConnectDevice {
                proof_key_thumbprint,
            } => Self::Device(proof_key_thumbprint.clone()),
        }
    }
}

#[derive(Clone)]
struct CreatedPairing {
    credential: PairingCredential,
    scopes: Vec<String>,
}

#[derive(Clone)]
struct CreatePairingDialog {
    label: Entity<InputState>,
    scopes: Vec<String>,
    focus_label: bool,
}

#[derive(Clone)]
struct RevealDialog {
    link_id: String,
    value: String,
    is_url: bool,
}

#[derive(Clone)]
enum AccessConfirm {
    RevokeOthers,
    RevokeClient { session_id: String, label: String },
}

pub(super) struct AccessPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    devices: Entity<AccessDevicesPanel>,
    search: Entity<InputState>,
    requested_environment: Option<String>,
    environment: Option<String>,
    generation: u64,
    request: Option<AccessRequest>,
    snapshot: Option<AccessSnapshot>,
    error: Option<String>,
    mutation_error: Option<String>,
    mutation_notice: Option<String>,
    pending_mutations: Vec<PendingAccessMutation>,
    created: HashMap<String, CreatedPairing>,
    create_dialog: Option<CreatePairingDialog>,
    reveal: Option<RevealDialog>,
    confirm: Option<AccessConfirm>,
    last_permission: Option<crate::permissions::PermissionState>,
    permissions_open: bool,
    scopes_open: Option<String>,
    picker_open: bool,
    active: bool,
    _subscriptions: Vec<Subscription>,
}

impl AccessPanel {
    pub(super) fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search environments"));
        let devices = cx.new(|_| AccessDevicesPanel::new(actions.clone()));
        let observed_scope = cx.observe(&scope, |this, _, cx| this.scope_changed(cx));
        let search_changes = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            actions,
            scope,
            devices,
            search,
            requested_environment: None,
            environment: None,
            generation: 0,
            request: None,
            snapshot: None,
            error: None,
            mutation_error: None,
            mutation_notice: None,
            pending_mutations: Vec::new(),
            created: HashMap::new(),
            create_dialog: None,
            reveal: None,
            confirm: None,
            last_permission: None,
            permissions_open: false,
            scopes_open: None,
            picker_open: false,
            active: false,
            _subscriptions: vec![observed_scope, search_changes],
        }
    }

    pub(super) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.sync_selection(cx);
            self.sync_access(cx);
        } else {
            self.stop_request();
            self.snapshot = None;
            self.error = None;
            self.scopes_open = None;
            self.clear_mutations();
            self.last_permission = None;
            self.sync_devices(cx);
        }
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .devices
            .update(cx, |devices, cx| devices.close_overlay(cx))
        {
            return true;
        }
        let picker_open = std::mem::take(&mut self.picker_open);
        let scopes_open = self.scopes_open.take().is_some();
        let dialog_open = self.create_dialog.take().is_some();
        let reveal_open = self.reveal.take().is_some();
        let confirm_open = self.confirm.take().is_some();
        let was_open = picker_open || scopes_open || dialog_open || reveal_open || confirm_open;
        if was_open {
            cx.notify();
        }
        was_open
    }

    fn scope_changed(&mut self, cx: &mut Context<Self>) {
        if self.active {
            self.sync_selection(cx);
            self.sync_access(cx);
        }
        cx.notify();
    }

    fn candidates(&self, cx: &App) -> Vec<Environment> {
        let data = self.scope.read(cx).data().clone();
        let prefs = crate::environment_prefs::load();
        settings_access::candidates(&data, self.requested_environment.as_deref(), |id| {
            prefs.enabled(id)
        })
    }

    fn selected_environment(&self, cx: &App) -> Option<Environment> {
        let id = self.environment.as_deref()?;
        self.candidates(cx)
            .into_iter()
            .find(|environment| environment.id == id)
    }

    fn sync_devices(&mut self, cx: &mut Context<Self>) {
        let environment = self.active.then(|| self.selected_environment(cx)).flatten();
        let snapshot = self.snapshot.as_ref();
        let generation = self.generation;
        self.devices.update(cx, |devices, cx| {
            devices.sync(environment.as_ref(), generation, snapshot, cx);
        });
    }

    pub(super) fn set_device_approval(
        &mut self,
        environment: &str,
        required: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.active
            || !self.selected_environment(cx).is_some_and(|selected| {
                selected.id == environment
                    && selected.connected
                    && selected
                        .permission
                        .grants(crate::permissions::ScopeRequirement::OrchestrationRead)
            })
        {
            return;
        }
        self.devices.update(cx, |devices, cx| {
            devices.set_approval_requirement(environment, required, cx)
        });
    }

    fn sync_selection(&mut self, cx: &mut Context<Self>) {
        let candidates = self.candidates(cx);
        let resolved = settings_access::resolve_environment(
            &candidates,
            self.requested_environment.as_deref(),
        );
        if self.environment == resolved {
            return;
        }
        self.environment = resolved;
        self.generation = self.generation.wrapping_add(1);
        self.permissions_open = false;
        self.scopes_open = None;
        self.snapshot = None;
        self.error = None;
        self.clear_mutations();
        self.last_permission = None;
        self.stop_request();
        self.sync_devices(cx);
        cx.notify();
    }

    fn clear_mutations(&mut self) {
        self.pending_mutations.clear();
        self.created.clear();
        self.create_dialog = None;
        self.reveal = None;
        self.confirm = None;
        self.mutation_error = None;
        self.mutation_notice = None;
    }

    fn sender_for(&self, environment: &str) -> Option<ActionSender> {
        if environment == PRIMARY_ENVIRONMENT {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn sync_access(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            self.stop_request();
            self.clear_mutations();
            self.sync_devices(cx);
            return;
        };
        if !environment.connected {
            self.clear_mutations();
        }
        let permission = environment.permission.clone();
        if let Some(previous) = self.last_permission.replace(permission.clone()) {
            if previous != permission {
                self.created.clear();
                self.reveal = None;
                self.pending_mutations.clear();
                self.mutation_error = None;
                self.mutation_notice = None;
                if !settings_access::can_write(&permission, environment.connected) {
                    self.create_dialog = None;
                    self.confirm = None;
                }
                cx.notify();
            }
        }
        if !settings_access::can_read(&environment.permission, environment.connected) {
            self.stop_request();
            self.scopes_open = None;
            if self.snapshot.is_some() || self.error.is_some() {
                self.snapshot = None;
                self.error = None;
            }
            self.sync_devices(cx);
            cx.notify();
            return;
        }
        if self.request.as_ref().is_some_and(|request| {
            request.environment == environment.id && request.generation == self.generation
        }) {
            self.sync_devices(cx);
            return;
        }
        self.stop_request();
        let Some(sender) = self.sender_for(&environment.id) else {
            self.snapshot = None;
            self.error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        let sent = sender
            .try_send(Action::Call {
                token,
                call: Call::SubscribeAuthAccess,
                payload: json!({}),
            })
            .is_ok();
        if sent {
            self.request = Some(AccessRequest {
                token,
                environment: environment.id,
                generation: self.generation,
            });
            self.snapshot = None;
            self.error = None;
        } else {
            self.snapshot = None;
            self.error = Some("The environment's connection is unavailable.".to_owned());
        }
        self.sync_devices(cx);
        cx.notify();
    }

    fn stop_request(&mut self) {
        let Some(request) = self.request.take() else {
            return;
        };
        if let Some(sender) = self.sender_for(&request.environment) {
            let _ = sender.try_send(Action::EndCall {
                token: request.token,
            });
        }
    }

    fn mutation_allowed(environment: &Environment, mutation: &AccessMutation) -> bool {
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return false;
        }
        match mutation {
            AccessMutation::CreatePairing { scopes, .. } => {
                !scopes.is_empty()
                    && scopes
                        .iter()
                        .all(|scope| environment.permission.grants_named(scope))
            }
            _ => true,
        }
    }

    fn mutation_pending(&self, target: MutationTarget) -> bool {
        self.pending_mutations.iter().any(|pending| {
            pending.generation == self.generation
                && self.environment.as_deref() == Some(pending.environment.as_str())
                && MutationTarget::from(&pending.mutation) == target
        })
    }

    fn start_mutation(&mut self, mutation: AccessMutation, cx: &mut Context<Self>) -> bool {
        let Some(environment) = self.selected_environment(cx) else {
            return false;
        };
        if !Self::mutation_allowed(&environment, &mutation)
            || self.mutation_pending(MutationTarget::from(&mutation))
        {
            return false;
        }
        let Some(sender) = self.sender_for(&environment.id) else {
            self.mutation_error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return false;
        };
        let token = settings_access::next_token();
        if sender
            .try_send(Action::AccessMutation {
                token,
                mutation: mutation.clone(),
            })
            .is_err()
        {
            self.mutation_error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return false;
        }
        self.pending_mutations.push(PendingAccessMutation {
            token,
            environment: environment.id,
            generation: self.generation,
            mutation,
        });
        self.mutation_error = None;
        self.mutation_notice = None;
        cx.notify();
        true
    }

    /// The HTTP reply of a mutation. A changed environment, permission, or generation drops it.
    pub(super) fn on_access_mutation(
        &mut self,
        token: u64,
        result: Result<AccessMutationResult, String>,
        cx: &mut Context<Self>,
    ) {
        if self.devices.read(cx).owns_token(token) {
            self.sync_devices(cx);
            self.devices
                .update(cx, |devices, cx| devices.on_mutation(token, result, cx));
            return;
        }
        let Some(index) = self
            .pending_mutations
            .iter()
            .position(|pending| pending.token == token)
        else {
            return;
        };
        let pending = self.pending_mutations.remove(index);
        let allowed = self.active
            && pending.generation == self.generation
            && self.environment.as_deref() == Some(pending.environment.as_str())
            && self
                .selected_environment(cx)
                .is_some_and(|environment| Self::mutation_allowed(&environment, &pending.mutation));
        if !allowed {
            return;
        }
        match result {
            Ok(AccessMutationResult::PairingCreated(credential)) => {
                let AccessMutation::CreatePairing { scopes, .. } = &pending.mutation else {
                    return;
                };
                let id = credential.id.clone();
                self.created.insert(
                    id.clone(),
                    CreatedPairing {
                        credential,
                        scopes: scopes.clone(),
                    },
                );
                self.create_dialog = None;
                self.mutation_error = None;
                self.mutation_notice = Some("Pairing link created.".to_owned());
                self.open_reveal(id, true, cx);
            }
            Ok(AccessMutationResult::DeviceApproved(_)) => {}
            Ok(AccessMutationResult::Revoked(revoked)) => {
                if let AccessMutation::RevokePairingLink { id } = &pending.mutation {
                    self.forget_pairing(id);
                    self.mutation_notice = Some(if revoked {
                        "Pairing link revoked.".to_owned()
                    } else {
                        "No active pairing link was found.".to_owned()
                    });
                } else {
                    self.mutation_notice = Some(if revoked {
                        "Client access revoked.".to_owned()
                    } else {
                        "No active client session was found.".to_owned()
                    });
                }
                self.mutation_error = None;
            }
            Ok(AccessMutationResult::OtherClientsRevoked(count)) => {
                self.mutation_error = None;
                self.mutation_notice = Some(match count {
                    0 => "No other clients were signed in.".to_owned(),
                    1 => "Revoked 1 other client.".to_owned(),
                    count => format!("Revoked {count} other clients."),
                });
            }
            Err(message) => {
                self.mutation_error = Some(message);
                self.mutation_notice = None;
            }
        }
        cx.notify();
    }

    fn open_create_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mutation_pending(MutationTarget::Create) {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return;
        }
        let scopes = settings_access::preset_scopes(
            settings_access::STANDARD_CLIENT_SCOPES,
            &environment.permission,
        );
        self.create_dialog = Some(CreatePairingDialog {
            label: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Living room iPad")),
            scopes,
            focus_label: true,
        });
        self.mutation_error = None;
        self.mutation_notice = None;
        cx.notify();
    }

    fn set_dialog_preset(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.mutation_pending(MutationTarget::Create) {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let Some(dialog) = self.create_dialog.as_mut() else {
            return;
        };
        let preset = if read_only {
            settings_access::READ_ONLY_SCOPES
        } else {
            settings_access::STANDARD_CLIENT_SCOPES
        };
        dialog.scopes = settings_access::preset_scopes(preset, &environment.permission);
        cx.notify();
    }

    fn toggle_dialog_scope(&mut self, scope: &str, checked: bool, cx: &mut Context<Self>) {
        if self.mutation_pending(MutationTarget::Create) {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !environment.permission.grants_named(scope) {
            return;
        }
        let Some(dialog) = self.create_dialog.as_mut() else {
            return;
        };
        dialog.scopes = settings_access::toggle_scope(&dialog.scopes, scope, checked);
        cx.notify();
    }

    fn create_pairing(&mut self, cx: &mut Context<Self>) {
        if self.mutation_pending(MutationTarget::Create) {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let Some(dialog) = self.create_dialog.as_ref() else {
            return;
        };
        let label = dialog.label.read(cx).value().trim().to_owned();
        let scopes = dialog
            .scopes
            .iter()
            .filter(|scope| environment.permission.grants_named(scope))
            .cloned()
            .collect::<Vec<_>>();
        if scopes.is_empty() {
            return;
        }
        self.start_mutation(
            AccessMutation::CreatePairing {
                label: (!label.is_empty()).then_some(label),
                scopes,
            },
            cx,
        );
    }

    fn open_reveal(&mut self, link_id: String, prefer_url: bool, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let Some(created) = self.live_pairing(&link_id) else {
            return;
        };
        let url = settings_access::shareable_pairing_url(
            &environment.display_url,
            &created.credential.credential,
        );
        let (value, is_url) = match (prefer_url, url) {
            (true, Some(url)) => (url, true),
            _ => (created.credential.credential.clone(), false),
        };
        self.reveal = Some(RevealDialog {
            link_id,
            value,
            is_url,
        });
        cx.notify();
    }

    fn live_pairing(&self, id: &str) -> Option<&CreatedPairing> {
        self.created.get(id).filter(|created| {
            crate::usage::parse_timestamp(&created.credential.expires_at)
                .is_some_and(|expires| expires > crate::auth::now_ms() as i64)
        })
    }

    fn forget_pairing(&mut self, id: &str) {
        self.created.remove(id);
        if self
            .reveal
            .as_ref()
            .is_some_and(|reveal| reveal.link_id == id)
        {
            self.reveal = None;
        }
    }

    fn copy_reveal(&mut self, id: &str, copy_link: bool, cx: &mut Context<Self>) {
        let Some(reveal) = self.reveal.as_ref().filter(|reveal| reveal.link_id == id) else {
            return;
        };
        let Some(created) = self.live_pairing(id) else {
            self.forget_pairing(id);
            cx.notify();
            return;
        };
        let value = if copy_link && reveal.is_url {
            &reveal.value
        } else {
            &created.credential.credential
        };
        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
        self.mutation_notice = Some(
            if copy_link {
                "Pairing link copied."
            } else {
                "Pairing code copied."
            }
            .to_owned(),
        );
        cx.notify();
    }

    fn revoke_pairing_link(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return;
        }
        self.start_mutation(AccessMutation::RevokePairingLink { id }, cx);
    }

    fn request_revoke_client(&mut self, session_id: String, label: String, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return;
        }
        if self.mutation_pending(MutationTarget::Client(session_id.clone())) {
            return;
        }
        self.confirm = Some(AccessConfirm::RevokeClient { session_id, label });
        cx.notify();
    }

    fn can_revoke_others(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot
                .client_sessions
                .iter()
                .any(|session| !session.current)
        })
    }

    fn request_revoke_others(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !settings_access::can_write(&environment.permission, environment.connected) {
            return;
        }
        if !self.can_revoke_others() || self.mutation_pending(MutationTarget::Others) {
            return;
        }
        self.confirm = Some(AccessConfirm::RevokeOthers);
        cx.notify();
    }

    fn confirm_current(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm.clone() else {
            return;
        };
        let mutation = match confirm {
            AccessConfirm::RevokeOthers => AccessMutation::RevokeOtherClients,
            AccessConfirm::RevokeClient { session_id, .. } => {
                AccessMutation::RevokeClient { session_id }
            }
        };
        if self.start_mutation(mutation, cx) {
            self.confirm = None;
        }
        cx.notify();
    }

    fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        cx.notify();
    }

    /// A response for a selection that has since changed must not replace the new environment.
    pub(super) fn on_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        if self.devices.read(cx).owns_token(token) {
            self.sync_devices(cx);
            self.devices
                .update(cx, |devices, cx| devices.on_call(token, event, cx));
            return;
        }
        let Some(request) = self.request.as_ref() else {
            return;
        };
        if request.token != token || request.generation != self.generation {
            return;
        }
        let allowed = self.active
            && self.selected_environment(cx).is_some_and(|environment| {
                environment.id == request.environment
                    && settings_access::can_read(&environment.permission, environment.connected)
            });
        if !allowed {
            self.stop_request();
            self.snapshot = None;
            self.error = None;
            self.scopes_open = None;
            self.sync_devices(cx);
            cx.notify();
            return;
        }
        match event {
            crate::status::CallEvent::Progress(value) => {
                match self
                    .snapshot
                    .get_or_insert_with(AccessSnapshot::default)
                    .apply_json(value)
                {
                    Ok(removed) => {
                        self.error = None;
                        if let Some(id) = removed {
                            self.forget_pairing(&id);
                        }
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            crate::status::CallEvent::Done(_) => {
                self.request = None;
            }
            crate::status::CallEvent::Failed(message) => {
                self.request = None;
                self.snapshot = None;
                self.error = Some(message);
            }
        }
        self.sync_devices(cx);
        cx.notify();
    }

    fn choose_environment(&mut self, id: String, cx: &mut Context<Self>) {
        self.requested_environment = Some(id);
        self.picker_open = false;
        self.sync_selection(cx);
        self.sync_access(cx);
        cx.notify();
    }

    fn environment_picker(
        &self,
        candidates: &[Environment],
        selected: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let label = settings_labs::environment_label(selected, candidates);
        let choices = candidates
            .iter()
            .map(|environment| settings_labs::Choice {
                value: environment.id.clone(),
                label: settings_labs::environment_label(environment, candidates),
                secondary: String::new(),
                offline: !environment.connected,
                icon: settings_labs::ChoiceIcon::Machine(environment.machine),
            })
            .collect();
        let search = self.search.clone();
        let query = search.read(cx).value().to_string();
        let on_open = {
            let view = view.clone();
            let search = search.clone();
            Rc::new(move |opened, window: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.picker_open = opened;
                    if opened {
                        let handle = search.read(cx).focus_handle(cx);
                        window.focus(&handle, cx);
                    }
                    cx.notify();
                });
            })
        };
        let on_pick = {
            let view = view.clone();
            Rc::new(move |value: String, _: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| this.choose_environment(value, cx));
            })
        };
        picker(
            Picker {
                id: "settings-access-environment",
                label,
                icon: Some(settings_labs::ChoiceIcon::Machine(selected.machine)),
                all: None,
                choices,
                selected: selected.id.clone(),
                open: self.picker_open,
                search,
                query,
                on_open,
                on_pick,
                style: PickerStyle::default(),
            },
            window,
            cx,
        )
    }

    fn permissions_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let open = self.permissions_open;
        h_flex()
            .id("settings-access-permissions")
            .debug_selector(|| "settings-access-permissions".to_owned())
            .min_h(px(44.))
            .w_full()
            .items_center()
            .gap_2()
            .px_4()
            .cursor_pointer()
            .child(
                Icon::new(Icons::ChevronRight)
                    .size(px(14.))
                    .text_color(theme.muted_foreground)
                    .when(open, |icon| icon.rotate(gpui::percentage(0.25))),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Permissions"),
            )
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.permissions_open = !this.permissions_open;
                    cx.notify();
                });
            })
            .into_any_element()
    }

    fn permissions_detail(&self, environment: &Environment, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let body = if !environment.connected {
            div()
                .text_color(theme.muted_foreground)
                .child("Connect to this environment to view this session's permissions.")
                .into_any_element()
        } else {
            match environment.permission.authenticated() {
                None => div()
                    .text_color(theme.muted_foreground)
                    .child("Checking permissions…")
                    .into_any_element(),
                Some(false) => div()
                    .text_color(theme.muted_foreground)
                    .child("This environment did not accept your session. Reconnect to try again.")
                    .into_any_element(),
                Some(true) => v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child("These permissions apply to this client's current connection."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(24.))
                            .gap_y(px(8.))
                            .children(settings_access::SCOPE_OPTIONS.iter().map(
                                |(scope, title)| {
                                    let granted = environment.permission.grants_named(scope);
                                    h_flex()
                                        .w(px(280.))
                                        .items_start()
                                        .justify_between()
                                        .gap_3()
                                        .child(div().child(*title))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(theme.muted_foreground)
                                                .child(if granted {
                                                    "Allowed"
                                                } else {
                                                    "Not granted"
                                                }),
                                        )
                                },
                            )),
                    )
                    .into_any_element(),
            }
        };
        div()
            .px_4()
            .py_3()
            .text_xs()
            .line_height(px(16.))
            .child(body)
            .into_any_element()
    }

    fn environment_section(&self, environment: &Environment, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = vec![self.permissions_trigger(cx)];
        if self.permissions_open {
            rows.push(self.permissions_detail(environment, cx));
        }
        section(environment.label.clone(), group(rows, cx)).into_any_element()
    }

    fn scope_summary(&self, key: String, scopes: &[String], cx: &mut Context<Self>) -> AnyElement {
        if scopes.is_empty() {
            return div()
                .child(settings_access::scope_count_label(scopes))
                .into_any_element();
        }
        let view = cx.entity();
        let open = self.scopes_open.as_ref() == Some(&key);
        let trigger_id = format!("settings-access-scopes-{key}");
        let trigger = xs_button(
            SharedString::from(trigger_id.clone()),
            Variant::GhostMuted,
            true,
            cx,
        )
        .debug_selector(move || trigger_id.clone())
        .child(settings_access::scope_count_label(scopes));
        let labels: Vec<String> = scopes
            .iter()
            .map(|scope| {
                settings_access::SCOPE_OPTIONS
                    .iter()
                    .find_map(|(id, label)| (*id == scope).then_some(*label))
                    .unwrap_or(scope)
                    .to_owned()
            })
            .collect();
        Popover::new(SharedString::from(format!(
            "settings-access-scope-list-{key}"
        )))
        .anchor(Anchor::TopLeft)
        .open(open)
        .p_0()
        .appearance(false)
        .on_open_change(move |opened, _, cx| {
            view.update(cx, |this, cx| {
                if *opened {
                    this.scopes_open = Some(key.clone());
                } else if this.scopes_open.as_ref() == Some(&key) {
                    this.scopes_open = None;
                }
                cx.notify();
            });
        })
        .trigger(PopTrigger::new(trigger.into_any_element()))
        .content(move |_, _, cx| {
            popup_shell(cx).child(
                v_flex()
                    .id("settings-access-scope-list")
                    .debug_selector(|| "settings-access-scope-list".to_owned())
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .children(labels.iter().cloned().map(|label| div().child(label))),
            )
        })
        .into_any_element()
    }

    fn pairing_link_row(
        &self,
        link: &PairingLink,
        can_write: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let now = crate::auth::now_ms() as i64;
        let expires = settings_access::expires_label(&link.expires_at, now);
        let created_at = Some(link.created_at.as_str());
        let created = crate::usage::parse_timestamp(&link.created_at).map(|_| {
            format!(
                "Created {}",
                crate::settings_scheduled_tasks::relative_label(created_at, now)
            )
        });
        let details = created
            .into_iter()
            .chain([expires])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let scopes = self.scope_summary(format!("link-{}", link.id), &link.scopes, cx);
        let view = cx.entity();
        let created = self.live_pairing(&link.id);
        let mut actions = h_flex().gap_2().flex_wrap().items_center();
        if let Some(created) = created {
            let environment = self.selected_environment(cx);
            let shareable = environment.as_ref().is_some_and(|environment| {
                settings_access::shareable_pairing_url(
                    &environment.display_url,
                    &created.credential.credential,
                )
                .is_some()
            });
            let share_id = format!("settings-access-share-link-{}", link.id);
            let link_id = link.id.clone();
            actions = actions.child(
                xs_button(
                    SharedString::from(share_id.clone()),
                    Variant::Outline,
                    true,
                    cx,
                )
                .debug_selector(move || share_id.clone())
                .child(if shareable { "Share" } else { "Show code" })
                .on_click({
                    let view = view.clone();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.open_reveal(link_id.clone(), true, cx));
                    }
                }),
            );
            if shareable {
                let show_id = format!("settings-access-show-link-{}", link.id);
                let link_id = link.id.clone();
                actions = actions.child(
                    xs_button(
                        SharedString::from(show_id.clone()),
                        Variant::Outline,
                        true,
                        cx,
                    )
                    .debug_selector(move || show_id.clone())
                    .child("Show code")
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.open_reveal(link_id.clone(), false, cx));
                    }),
                );
            }
        }
        if can_write {
            let revoking = self.mutation_pending(MutationTarget::Pairing(link.id.clone()));
            let revoke_id = format!("settings-access-revoke-link-{}", link.id);
            let link_id = link.id.clone();
            actions = actions.child(
                xs_button(
                    SharedString::from(revoke_id.clone()),
                    Variant::DestructiveOutline,
                    !revoking,
                    cx,
                )
                .debug_selector(move || revoke_id.clone())
                .child(if revoking { "Revoking…" } else { "Revoke" })
                .on_click({
                    let view = cx.entity();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.revoke_pairing_link(link_id.clone(), cx));
                    }
                }),
            );
        }
        let details = v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                div().text_sm().font_weight(FontWeight::MEDIUM).child(
                    link.label
                        .clone()
                        .unwrap_or_else(|| "Pairing link".to_owned()),
                ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().child(details))
                    .child(scopes),
            );
        let details = if created.is_some() {
            details
        } else {
            details.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Create a new link to share from this client."),
            )
        };
        v_flex()
            .px_4()
            .py_3()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(details)
                    .child(actions),
            )
            .into_any_element()
    }

    fn client_row(
        &self,
        session: &ClientSession,
        can_write: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let live = session.current || session.connected;
        let mut title = h_flex()
            .min_h(px(20.))
            .items_center()
            .gap_2()
            .child(
                div()
                    .size(px(8.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if live {
                        gpui::rgb(0x22c55e).into()
                    } else {
                        theme.muted_foreground.opacity(0.4)
                    }),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(settings_access::client_primary_label(session)),
            );
        if session.current {
            title = title.child(
                div()
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .px_1()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("This device"),
            );
        }
        let mut details = settings_access::client_details(&session.client);
        details.push(settings_access::session_age_label(
            session,
            crate::auth::now_ms() as i64,
        ));
        let scopes = self.scope_summary(
            format!("session-{}", session.session_id),
            &session.scopes,
            cx,
        );
        let mut actions = h_flex().gap_2().items_center();
        if can_write && !session.current {
            let revoking =
                self.mutation_pending(MutationTarget::Client(session.session_id.clone()));
            let revoke_id = format!("settings-access-revoke-client-{}", session.session_id);
            let session_id = session.session_id.clone();
            let label = settings_access::client_primary_label(session);
            actions = actions.child(
                xs_button(
                    SharedString::from(revoke_id.clone()),
                    Variant::DestructiveOutline,
                    !revoking,
                    cx,
                )
                .debug_selector(move || revoke_id.clone())
                .child(if revoking { "Revoking…" } else { "Revoke" })
                .on_click({
                    let view = cx.entity();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.request_revoke_client(session_id.clone(), label.clone(), cx)
                        });
                    }
                }),
            );
        }
        v_flex()
            .px_4()
            .py_3()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex().flex_1().min_w_0().gap_1().child(title).child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .items_center()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(div().child(details.join(" · ")))
                                .child(scopes),
                        ),
                    )
                    .child(actions),
            )
            .into_any_element()
    }

    fn authorized_clients(
        &self,
        environment: &Environment,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let can_read = settings_access::can_read(&environment.permission, environment.connected);
        let can_write = settings_access::can_write(&environment.permission, environment.connected);
        if !can_read && !can_write {
            return None;
        }
        let theme = Tokens::of(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut pairing_links = if can_read {
            self.snapshot
                .as_ref()
                .map(|snapshot| {
                    snapshot
                        .pairing_links
                        .iter()
                        .filter(|link| link.connect_device_request.is_none())
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if !can_read || self.snapshot.is_none() {
            for created in self.created.values() {
                if pairing_links
                    .iter()
                    .any(|link| link.id == created.credential.id)
                {
                    continue;
                }
                pairing_links.push(PairingLink {
                    id: created.credential.id.clone(),
                    label: created.credential.label.clone(),
                    scopes: created.scopes.clone(),
                    created_at: String::new(),
                    expires_at: created.credential.expires_at.clone(),
                    connect_device_request: None,
                });
            }
        }
        if !can_read {
            rows.push(
                note_row(
                    "This connection can create access links but cannot view authorized clients.",
                    true,
                    cx,
                )
                .into_any_element(),
            );
        } else if let Some(error) = &self.error {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .child(problem(error.clone(), cx))
                    .into_any_element(),
            );
        } else if let Some(snapshot) = &self.snapshot {
            if snapshot.is_empty() && pairing_links.is_empty() {
                rows.push(
                    note_row("No pairing links or client sessions.", true, cx).into_any_element(),
                );
            }
        } else {
            rows.push(note_row("Loading…", true, cx).into_any_element());
        }
        if !pairing_links.is_empty() || self.snapshot.is_some() {
            rows.extend(
                pairing_links
                    .iter()
                    .map(|link| self.pairing_link_row(link, can_write, cx)),
            );
        }
        if let Some(snapshot) = &self.snapshot {
            if can_read {
                rows.extend(
                    snapshot
                        .client_sessions
                        .iter()
                        .map(|session| self.client_row(session, can_write, cx)),
                );
            }
        }
        if let Some(error) = &self.mutation_error {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .child(problem(error.clone(), cx))
                    .into_any_element(),
            );
        } else if let Some(notice) = &self.mutation_notice {
            rows.push(note_row(notice.clone(), true, cx).into_any_element());
        }
        let summary = self.snapshot.as_ref().filter(|_| can_read).map(|snapshot| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(snapshot.summary())
                .into_any_element()
        });
        let mut actions = h_flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .justify_end()
            .children(summary);
        if can_write {
            let creating = self.mutation_pending(MutationTarget::Create);
            actions = actions.child(
                xs_button(
                    "settings-access-create-link",
                    Variant::Primary,
                    !creating,
                    cx,
                )
                .debug_selector(|| "settings-access-create-link".to_owned())
                .child(if creating {
                    "Creating…"
                } else {
                    "Create link"
                })
                .on_click({
                    let view = cx.entity();
                    move |_, window, cx| {
                        view.update(cx, |this, cx| this.open_create_dialog(window, cx));
                    }
                }),
            );
            let revoking = self.mutation_pending(MutationTarget::Others);
            actions = actions.child(
                xs_button(
                    "settings-access-revoke-others",
                    Variant::DestructiveOutline,
                    self.can_revoke_others() && !revoking,
                    cx,
                )
                .debug_selector(|| "settings-access-revoke-others".to_owned())
                .child(if revoking {
                    "Revoking…"
                } else {
                    "Revoke others"
                })
                .on_click({
                    let view = cx.entity();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.request_revoke_others(cx));
                    }
                }),
            );
        }
        Some(
            section_with_action(
                "Authorized clients",
                Some(actions.into_any_element()),
                group(rows, cx),
            )
            .id("settings-access-authorized")
            .debug_selector(|| "settings-access-authorized".to_owned())
            .into_any_element(),
        )
    }
}

impl Render for AccessPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let candidates = self.candidates(cx);
        let selected = self.selected_environment(cx);
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(selected) = selected.as_ref() {
            if candidates.len() > 1 {
                let theme = Tokens::of(cx);
                children.push(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .px_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(div().flex_shrink_0().child("Showing access for"))
                        .child(
                            div()
                                .debug_selector(|| "settings-access-environment".to_owned())
                                .child(self.environment_picker(&candidates, selected, window, cx)),
                        )
                        .into_any_element(),
                );
            }
            children.push(self.environment_section(selected, cx));
            children.extend(self.authorized_clients(selected, cx));
            if settings_access::can_read(&selected.permission, selected.connected) {
                children.push(self.devices.clone().into_any_element());
            }
        }
        v_flex().gap(px(24.)).children(children)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement, SessionGrants};
    use crate::projects::MachineKind;
    use crate::settings_labs::ScopeData;

    fn environment(id: &str, connected: bool, permission: PermissionState) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: false,
            permission,
        }
    }

    fn scope_data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn access_permission() -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::AccessRead.as_str().to_owned(),
            ScopeRequirement::AccessWrite.as_str().to_owned(),
        ]))
    }

    fn full_permission() -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            settings_access::SCOPE_OPTIONS
                .iter()
                .map(|(scope, _)| (*scope).to_owned())
                .collect(),
        ))
    }

    struct AccessHost {
        panel: Entity<AccessPanel>,
    }

    impl Render for AccessHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let panel = self.panel.clone().into_any_element();
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div().size_full().child(panel).children(overlay)
        }
    }

    fn open_panel<'a>(
        cx: &'a mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<AccessPanel>,
        Entity<ScopeBar>,
        async_channel::Receiver<Action>,
        &'a mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let mut scope = None;
        let mut panel = None;
        let (_host, cx) = cx.add_window_view(|window, cx| {
            let bar = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar
            });
            scope = Some(bar.clone());
            let access = cx.new(|cx| AccessPanel::new(actions, bar, window, cx));
            panel = Some(access.clone());
            AccessHost { panel: access }
        });
        let panel = panel.expect("access panel");
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        (panel, scope.expect("scope"), calls, cx)
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call) {
        while let Ok(action) = calls.try_recv() {
            if let Action::Call { token, call, .. } = action {
                return (token, call);
            }
        }
        panic!("no RPC call");
    }

    fn next_mutation(calls: &async_channel::Receiver<Action>) -> (u64, AccessMutation) {
        while let Ok(action) = calls.try_recv() {
            if let Action::AccessMutation { token, mutation } = action {
                return (token, mutation);
            }
        }
        panic!("no access mutation");
    }

    fn has_mutation(calls: &async_channel::Receiver<Action>) -> bool {
        let mut found = false;
        while let Ok(action) = calls.try_recv() {
            found |= matches!(action, Action::AccessMutation { .. });
        }
        found
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
    }

    fn snapshot(label: &str) -> serde_json::Value {
        json!({
            "version": 1,
            "revision": 1,
            "type": "snapshot",
            "payload": {
                "pairingLinks": [],
                "clientSessions": [{
                    "sessionId": label,
                    "subject": label,
                    "scopes": ["access:read"],
                    "permissions": ["access:read"],
                    "method": "bearer-access-token",
                    "client": {"deviceType": "desktop", "label": label},
                    "issuedAt": "2026-01-01T00:00:00.000Z",
                    "expiresAt": "2026-01-02T00:00:00.000Z",
                    "lastConnectedAt": null,
                    "connected": true,
                    "current": true
                }]
            }
        })
    }

    #[gpui::test]
    fn renders_the_picker_permissions_and_authorized_clients(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment("offline", false, PermissionState::Unknown),
            ]),
        );
        let (token, _) = next_call(&calls);
        let mut event = snapshot("This Mac");
        event["payload"]["pairingLinks"] = json!([{
            "id": "fixture-link",
            "label": "Fixture link",
            "scopes": ["access:read"],
            "createdAt": "2026-01-01T00:00:00.000Z",
            "expiresAt": "2099-01-01T00:00:00.000Z",
        }]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Progress(event), cx);
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-access-environment").is_some());
        assert!(cx.debug_bounds("settings-access-permissions").is_some());
        assert!(cx.debug_bounds("settings-access-authorized").is_some());

        let point = cx
            .debug_bounds("settings-access-permissions")
            .unwrap()
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        assert!(cx.update(|_, cx| panel.read(cx).permissions_open));
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds("settings-access-scopes-link-fixture-link")
                .is_some()
        );
        let scopes = cx
            .debug_bounds("settings-access-scopes-session-This Mac")
            .unwrap()
            .center();
        cx.simulate_click(scopes, gpui::Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("settings-access-scope-list").is_some());
    }

    #[gpui::test]
    fn renders_connect_devices_and_loads_their_approval_setting(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let (token, _) = next_call(&calls);
        let mut event = snapshot("This Mac");
        event["payload"]["pairingLinks"] = json!([{
            "id": "connect-link",
            "subject": "t3-connect",
            "scopes": [],
            "createdAt": "2026-01-01T00:00:00.000Z",
            "expiresAt": "2026-01-02T00:00:00.000Z",
            "connectDeviceRequest": {
                "verificationCode": "ABCD-1234",
                "client": {"label": "Phone", "deviceType": "mobile"}
            }
        }]);
        event["payload"]["connectDevices"] = json!([{
            "proofKeyThumbprint": "thumb-1",
            "verificationCode": "WXYZ-5678",
            "client": {"label": "Laptop", "deviceType": "desktop", "os": "macOS"},
            "approvedAt": "2026-01-01T00:00:00.000Z"
        }]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Progress(event), cx);
            });
        });
        let (config_token, config_call) = next_call(&calls);
        assert_eq!(config_call, Call::GetConfig);
        cx.update(|_, cx| {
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
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-access-connect-devices").is_some());
        assert!(
            cx.debug_bounds("settings-access-connect-approve-connect-link")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-access-connect-revoke-thumb-1")
                .is_some()
        );
    }

    #[gpui::test]
    fn linked_selection_subscribes_on_the_linked_transport(cx: &mut gpui::TestAppContext) {
        let linked = "linked-access";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment(linked, true, access_permission()),
            ]),
        );
        let (primary_token, primary_call) = next_call(&primary_calls);
        assert_eq!(primary_call, Call::SubscribeAuthAccess);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx);
            });
        });
        let (linked_token, linked_call) = next_call(&linked_calls);
        assert_eq!(linked_call, Call::SubscribeAuthAccess);
        assert_ne!(linked_token, primary_token);
        assert!(
            !primary_calls
                .try_recv()
                .is_ok_and(|action| matches!(action, Action::Call { .. })),
            "selection must not fall back to the primary transport"
        );
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn scope_loss_ends_the_stream_clears_clients_and_ignores_late_replies(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, scope, calls, cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, access_permission())]),
        );
        let (token, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("one")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_some()));

        let write_only = PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::AccessWrite.as_str().to_owned(),
        ]));
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_data(
                    scope_data(vec![environment("primary", true, write_only)]),
                    cx,
                );
            });
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("revoked")),
                    cx,
                );
                assert!(panel.snapshot.is_none());
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.request.is_none() && panel.snapshot.is_none()
        }));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("stale")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_none()));
    }

    #[gpui::test]
    fn stale_replies_from_the_previous_environment_are_ignored(cx: &mut gpui::TestAppContext) {
        let linked = "linked-stale";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment(linked, true, access_permission()),
            ]),
        );
        let (old_token, _) = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (new_token, _) = next_call(&linked_calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    old_token,
                    crate::status::CallEvent::Progress(snapshot("old")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_none()));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    new_token,
                    crate::status::CallEvent::Progress(snapshot("new")),
                    cx,
                );
            });
        });
        let label = cx.update(|_, cx| {
            panel
                .read(cx)
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.client_sessions.first())
                .and_then(|session| session.client.label.clone())
        });
        assert_eq!(label.as_deref(), Some("new"));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn create_link_presets_payload_reveal_and_duplicate_clicks(cx: &mut gpui::TestAppContext) {
        let linked = "linked-create";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let mut linked_environment = environment(linked, true, full_permission());
        linked_environment.display_url = "https://fixture.example".to_owned();
        let (panel, _scope, primary_calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                linked_environment,
            ]),
        );
        let _ = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (stream, _) = next_call(&linked_calls);
        draw(cx);
        click(cx, "settings-access-create-link");
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).create_dialog.is_some()));

        let input = cx.update(|_, cx| {
            panel
                .read(cx)
                .create_dialog
                .as_ref()
                .expect("create dialog")
                .label
                .clone()
        });
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.set_value("Fixture iPad".to_owned(), window, cx)
            });
        });
        click(cx, "settings-access-preset-read-only");
        assert!(cx.update(|_, cx| {
            panel.read(cx).create_dialog.as_ref().is_some_and(|dialog| {
                dialog.scopes
                    == settings_access::READ_ONLY_SCOPES
                        .iter()
                        .map(|scope| (*scope).to_owned())
                        .collect::<Vec<_>>()
            })
        }));
        click(cx, "settings-access-scope-terminal:operate");
        assert!(cx.update(|_, cx| {
            panel.read(cx).create_dialog.as_ref().is_some_and(|dialog| {
                dialog
                    .scopes
                    .iter()
                    .any(|scope| scope == "terminal:operate")
                    && dialog.scopes.iter().any(|scope| scope == "terminal:read")
            })
        }));
        click(cx, "settings-access-scope-terminal:read");
        assert!(cx.update(|_, cx| {
            panel.read(cx).create_dialog.as_ref().is_some_and(|dialog| {
                !dialog
                    .scopes
                    .iter()
                    .any(|scope| scope == "terminal:operate")
                    && !dialog.scopes.iter().any(|scope| scope == "terminal:read")
            })
        }));
        click(cx, "settings-access-preset-standard");
        assert!(cx.update(|_, cx| {
            panel.read(cx).create_dialog.as_ref().is_some_and(|dialog| {
                dialog.scopes
                    == settings_access::STANDARD_CLIENT_SCOPES
                        .iter()
                        .map(|scope| (*scope).to_owned())
                        .collect::<Vec<_>>()
            })
        }));
        click(cx, "settings-access-preset-read-only");
        click(cx, "settings-access-create-submit");

        let (token, mutation) = next_mutation(&linked_calls);
        assert_eq!(
            mutation,
            AccessMutation::CreatePairing {
                label: Some("Fixture iPad".to_owned()),
                scopes: settings_access::READ_ONLY_SCOPES
                    .iter()
                    .map(|scope| (*scope).to_owned())
                    .collect(),
            }
        );
        assert!(!has_mutation(&primary_calls));

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.create_pairing(cx)));
        assert!(!has_mutation(&linked_calls), "duplicate create was sent");

        let credential = PairingCredential {
            id: "fixture-link".to_owned(),
            credential: "FIXTURE-CODE".to_owned(),
            label: Some("Fixture iPad".to_owned()),
            expires_at: "2099-01-01T00:00:00.000Z".to_owned(),
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::PairingCreated(credential)),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.create_dialog.is_none()
                && panel.created.contains_key("fixture-link")
                && panel.reveal.as_ref().is_some_and(|reveal| {
                    reveal.is_url
                        && reveal.value == "https://fixture.example/pair#token=FIXTURE-CODE"
                })
        }));
        click(cx, "settings-access-copy-link");
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(
            copied.as_deref(),
            Some("https://fixture.example/pair#token=FIXTURE-CODE")
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.reveal = None;
                cx.notify();
            });
        });
        draw(cx);
        click(cx, "settings-access-share-link-fixture-link");
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .reveal
                .as_ref()
                .is_some_and(|reveal| reveal.is_url)
        }));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    stream,
                    crate::status::CallEvent::Progress(json!({
                        "type": "pairingLinkRemoved", "payload": {"id": "fixture-link"}
                    })),
                    cx,
                );
                assert!(panel.reveal.is_none());
                assert!(!panel.created.contains_key("fixture-link"));
            });
        });
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn pairing_and_client_revocation_use_the_selected_environment(cx: &mut gpui::TestAppContext) {
        let linked = "linked-revoke";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let _ = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (token, _) = next_call(&linked_calls);
        let mut event = snapshot("This Mac");
        event["payload"]["pairingLinks"] = json!([{
            "id": "fixture-link",
            "label": "Fixture link",
            "scopes": ["access:read"],
            "createdAt": "2026-01-01T00:00:00.000Z",
            "expiresAt": "2099-01-01T00:00:00.000Z",
        }]);
        event["payload"]["clientSessions"]
            .as_array_mut()
            .expect("sessions")
            .push(json!({
                "sessionId": "other-session",
                "subject": "other",
                "scopes": ["access:read"],
                "permissions": ["access:read"],
                "method": "bearer-access-token",
                "client": {"deviceType": "mobile", "label": "Fixture phone"},
                "issuedAt": "2026-01-01T00:00:00.000Z",
                "expiresAt": "2099-01-01T00:00:00.000Z",
                "lastConnectedAt": null,
                "connected": true,
                "current": false
            }));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Progress(event), cx);
            });
        });
        draw(cx);
        click(cx, "settings-access-revoke-link-fixture-link");
        let (_, mutation) = next_mutation(&linked_calls);
        assert_eq!(
            mutation,
            AccessMutation::RevokePairingLink {
                id: "fixture-link".to_owned()
            }
        );
        assert!(!has_mutation(&primary_calls));

        click(cx, "settings-access-revoke-client-other-session");
        assert!(cx.update(|_, cx| {
            matches!(
                panel.read(cx).confirm,
                Some(AccessConfirm::RevokeClient { .. })
            )
        }));
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.confirm_current(cx)));
        let (_, mutation) = next_mutation(&linked_calls);
        assert_eq!(
            mutation,
            AccessMutation::RevokeClient {
                session_id: "other-session".to_owned()
            }
        );

        click(cx, "settings-access-revoke-others");
        assert!(cx.update(|_, cx| {
            matches!(panel.read(cx).confirm, Some(AccessConfirm::RevokeOthers))
        }));
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.confirm_current(cx)));
        let (_, mutation) = next_mutation(&linked_calls);
        assert_eq!(mutation, AccessMutation::RevokeOtherClients);
        assert!(!has_mutation(&primary_calls));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn scope_loss_discards_pending_and_cached_pairing_credentials(cx: &mut gpui::TestAppContext) {
        let (panel, scope, calls, cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, full_permission())]),
        );
        let _ = next_call(&calls);
        draw(cx);
        click(cx, "settings-access-create-link");
        draw(cx);
        click(cx, "settings-access-create-submit");
        let (token, _) = next_mutation(&calls);
        let credential = PairingCredential {
            id: "fixture-link".to_owned(),
            credential: "FIXTURE-CODE".to_owned(),
            label: None,
            expires_at: "2099-01-01T00:00:00.000Z".to_owned(),
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::PairingCreated(credential.clone())),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).created.contains_key("fixture-link")));

        let reduced = PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::AccessRead.as_str().to_owned(),
            ScopeRequirement::AccessWrite.as_str().to_owned(),
        ]));
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_data(scope_data(vec![environment("primary", true, reduced)]), cx);
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.created.is_empty() && panel.reveal.is_none() && panel.pending_mutations.is_empty()
        }));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::PairingCreated(credential)),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).created.is_empty()));
    }

    #[gpui::test]
    fn stale_mutation_reply_after_environment_switch_is_ignored(cx: &mut gpui::TestAppContext) {
        let linked = "linked-stale-mutation";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, full_permission()),
                environment(linked, true, full_permission()),
            ]),
        );
        let _ = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let _ = next_call(&linked_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.start_mutation(AccessMutation::RevokeOtherClients, cx);
            });
        });
        let (token, _) = next_mutation(&linked_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment("primary".to_owned(), cx);
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_access_mutation(
                    token,
                    Ok(AccessMutationResult::OtherClientsRevoked(2)),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.mutation_notice.is_none() && panel.pending_mutations.is_empty()
        }));
        assert!(!has_mutation(&primary_calls));
        crate::environments::set_sender_for_test(linked, None);
    }
}
