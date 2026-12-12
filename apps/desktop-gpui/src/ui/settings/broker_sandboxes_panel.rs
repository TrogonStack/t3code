//! Broker-managed E2B sandboxes for the Sandboxes tab. This panel owns only the
//! `sandboxes.*` app RPCs; the existing workspace inventory stays in
//! `sandboxes_panel.rs`.

use super::components::{group, note_row, row, row_with_status, section_with_action};
use super::devices_panel::widgets::{
    Variant, button, dialog_of, field, labeled, problem, spinner, xs_button,
};
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call, command_id};
use crate::settings_broker_sandboxes::{
    Access, BrokerSandboxList, BrokerSandboxResource, CreateDraft, EnvironmentSummary,
};
use crate::settings_labs::Environment;
use crate::settings_sandboxes;
use crate::status::CallEvent;
use gpui::{AnyElement, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div};
use gpui_component::input::{InputEvent, InputState};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Support {
    #[default]
    Unknown,
    Supported,
    Unsupported,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum InventoryState {
    #[default]
    Idle,
    Loading,
    Ready(BrokerSandboxList),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Load {
    pub support: Support,
    pub inventory: InventoryState,
    pub access: Access,
    pub list_request: Option<u64>,
    pub create_request: Option<u64>,
    pub access_denied: bool,
}

impl Default for Load {
    fn default() -> Self {
        Self {
            support: Support::Unknown,
            inventory: InventoryState::Idle,
            access: Access::Checking,
            list_request: None,
            create_request: None,
            access_denied: false,
        }
    }
}

struct CreateDialog {
    environment_id: String,
    environment_label: String,
    name: Entity<gpui_component::input::InputState>,
    lifetime: Entity<gpui_component::input::InputState>,
    draft: CreateDraft,
    busy: bool,
    error: Option<String>,
    _subscriptions: Vec<gpui::Subscription>,
}

#[derive(Clone, Copy)]
enum Reply {
    List,
    Create,
}

enum View<'a> {
    Hidden,
    Offline,
    CheckingAccess,
    PermissionRequired,
    Loading,
    Error(&'a str),
    Ready(&'a BrokerSandboxList),
}

pub struct BrokerSandboxesPanel {
    actions: ActionSender,
    senders: HashMap<String, ActionSender>,
    loads: HashMap<String, Load>,
    create: Option<CreateDialog>,
}

impl BrokerSandboxesPanel {
    pub fn new(actions: ActionSender, _cx: &mut Context<Self>) -> Self {
        Self {
            actions,
            senders: HashMap::new(),
            loads: HashMap::new(),
            create: None,
        }
    }

    pub fn sync_environments(
        &mut self,
        environments: &[Environment],
        senders: HashMap<String, ActionSender>,
        cx: &mut Context<Self>,
    ) {
        self.senders = senders;
        let ids: HashSet<&str> = environments
            .iter()
            .map(|environment| environment.id.as_str())
            .collect();
        self.loads.retain(|id, _| ids.contains(id.as_str()));
        if self.create.as_ref().is_some_and(|dialog| {
            !ids.contains(dialog.environment_id.as_str())
                || environments
                    .iter()
                    .find(|environment| environment.id == dialog.environment_id)
                    .is_some_and(|environment| !Access::from_environment(environment).can_create())
        }) {
            self.create = None;
        }
        let mut request = Vec::new();
        for environment in environments {
            let access = Access::from_environment(environment);
            let load = self.loads.entry(environment.id.clone()).or_default();
            load.access = access;
            if !access.can_create() {
                load.create_request = None;
            }
            if !access.can_read() {
                load.list_request = None;
                load.inventory = InventoryState::Idle;
                load.access_denied = false;
            } else if load.support == Support::Supported
                && matches!(load.inventory, InventoryState::Idle)
            {
                request.push(environment.id.clone());
            }
        }
        for environment in request {
            self.request_list(&environment, cx);
        }
        cx.notify();
    }

    pub fn set_supported(
        &mut self,
        environment: &Environment,
        supported: bool,
        cx: &mut Context<Self>,
    ) {
        let access = Access::from_environment(environment);
        let mut request = false;
        {
            let load = self.loads.entry(environment.id.clone()).or_default();
            load.access = access;
            load.support = if supported {
                Support::Supported
            } else {
                Support::Unsupported
            };
            if !supported {
                load.inventory = InventoryState::Idle;
                load.list_request = None;
                load.create_request = None;
            } else if access.can_read()
                && matches!(
                    load.inventory,
                    InventoryState::Idle | InventoryState::Failed(_)
                )
            {
                request = true;
            }
        }
        if !supported
            && self
                .create
                .as_ref()
                .is_some_and(|dialog| dialog.environment_id == environment.id)
        {
            self.create = None;
        }
        if request {
            self.request_list(&environment.id, cx);
        }
        cx.notify();
    }

    pub fn refresh(&mut self, environment: &str, cx: &mut Context<Self>) {
        let Some(load) = self.loads.get_mut(environment) else {
            return;
        };
        if !load.access.can_read() || load.support != Support::Supported {
            return;
        }
        load.list_request = None;
        self.request_list(environment, cx);
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) -> bool {
        let owner = self.loads.iter().find_map(|(environment, load)| {
            if load.list_request == Some(token) {
                Some((environment.clone(), Reply::List))
            } else if load.create_request == Some(token) {
                Some((environment.clone(), Reply::Create))
            } else {
                None
            }
        });
        let Some((environment, reply)) = owner else {
            return false;
        };
        if matches!(event, CallEvent::Progress(_)) {
            return true;
        }
        match reply {
            Reply::List => {
                let Some(load) = self.loads.get_mut(&environment) else {
                    return true;
                };
                load.list_request = None;
                match event {
                    CallEvent::Done(value) => {
                        load.access_denied = false;
                        load.inventory = match BrokerSandboxList::decode(value) {
                            Ok(list) => InventoryState::Ready(list),
                            Err(message) => InventoryState::Failed(message),
                        };
                    }
                    CallEvent::Failed(message) => {
                        if settings_sandboxes::permission_denied(&message) {
                            load.access_denied = true;
                            load.inventory = InventoryState::Idle;
                        } else {
                            load.inventory = InventoryState::Failed(message);
                        }
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            Reply::Create => {
                let mut refresh = false;
                if let Some(load) = self.loads.get_mut(&environment) {
                    load.create_request = None;
                }
                match event {
                    CallEvent::Done(value) => match BrokerSandboxResource::decode(value) {
                        Ok(resource) => {
                            if let Some(load) = self.loads.get_mut(&environment)
                                && let InventoryState::Ready(list) = &mut load.inventory
                            {
                                if let Some(existing) = list
                                    .resources
                                    .iter_mut()
                                    .find(|existing| existing.id == resource.id)
                                {
                                    *existing = resource;
                                } else {
                                    list.resources.insert(0, resource);
                                }
                            }
                            self.create = None;
                            refresh = true;
                        }
                        Err(message) => {
                            if let Some(dialog) = &mut self.create {
                                dialog.busy = false;
                                dialog.error = Some(message);
                            }
                        }
                    },
                    CallEvent::Failed(message) => {
                        if let Some(dialog) = &mut self.create {
                            dialog.busy = false;
                            dialog.error = Some(message);
                        }
                    }
                    CallEvent::Progress(_) => {}
                }
                if refresh {
                    self.request_list(&environment, cx);
                }
            }
        }
        cx.notify();
        true
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if !active {
            self.loads.clear();
            self.senders.clear();
            self.create = None;
            cx.notify();
        }
    }

    pub fn render_environment(
        &mut self,
        environment: &Environment,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if matches!(self.view(environment), View::Hidden) {
            return Vec::new();
        }
        let access = Access::from_environment(environment);
        let load = self.loads.get(&environment.id);
        let pending = load.is_some_and(|load| load.list_request.is_some());
        let mut actions = Vec::new();
        if access.can_read() && load.is_some_and(|load| load.support == Support::Supported) {
            let refresh_id = format!("broker-refresh-{}", environment.id);
            let environment_id = environment.id.clone();
            let view = cx.entity();
            actions.push(
                xs_button(
                    format!("broker-refresh-{}", environment.id),
                    Variant::GhostMuted,
                    !pending,
                    cx,
                )
                .child(if pending {
                    spinner(12., Tokens::of(cx).muted_foreground)
                } else {
                    Icon::new(Icons::RefreshCw).size_3p5().into_any_element()
                })
                .child("Refresh")
                .debug_selector(move || refresh_id.clone())
                .when(!pending, |button| {
                    button.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.refresh(&environment_id, cx));
                    })
                })
                .into_any_element(),
            );
            if access.can_create()
                && load.is_some_and(|load| {
                    matches!(&load.inventory, InventoryState::Ready(list) if list.configured)
                })
            {
                let create_id = format!("broker-create-{}", environment.id);
                let environment_id = environment.id.clone();
                let environment_label = environment.label.clone();
                let view = cx.entity();
                actions.push(
                    xs_button(
                        format!("broker-create-{}", environment.id),
                        Variant::Primary,
                        true,
                        cx,
                    )
                    .child(Icon::new(Icons::Plus).size_3p5())
                    .child("Create sandbox")
                    .debug_selector(move || create_id.clone())
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.open_create(
                                &environment_id,
                                &environment_label,
                                window,
                                cx,
                            );
                        });
                    })
                    .into_any_element(),
                );
            }
        }
        let actions =
            (!actions.is_empty()).then(|| h_flex().gap_1().children(actions).into_any_element());
        let mut rows = Vec::new();
        match self.view(environment) {
            View::Hidden => {}
            View::Offline => {
                let selector = format!("broker-offline-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            "Environment offline",
                            "Connect this environment to view its sandboxes.",
                            None,
                            div().into_any_element(),
                            wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::CheckingAccess => {
                let selector = format!("broker-checking-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            "Checking access…",
                            "Reading this environment's sandbox capability.",
                            None,
                            div().into_any_element(),
                            wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::PermissionRequired => {
                let selector = format!("broker-permission-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            "Permission required",
                            "This connection needs permission to view threads to read sandbox resources.",
                            None,
                            div().into_any_element(),
                            wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::Loading => {
                let selector = format!("broker-loading-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            "Loading sandboxes…",
                            "Reading broker-managed sandbox resources.",
                            None,
                            div().into_any_element(),
                            wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::Error(message) => {
                let selector = format!("broker-error-{}", environment.id);
                rows.push(
                    div()
                        .debug_selector(move || selector.clone())
                        .child(row(
                            "Could not load sandboxes",
                            message.to_owned(),
                            None,
                            div().into_any_element(),
                            wide,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
            View::Ready(list) => {
                if list.summary_visible() {
                    let summary = list.summary(now_ms());
                    let mut text = format!("{} · {}", summary.label(), summary.running_label());
                    if let Some(unknown) = summary.unknown_label() {
                        text.push_str(" · ");
                        text.push_str(&unknown);
                    }
                    let selector = format!("broker-summary-{}", environment.id);
                    rows.push(
                        div()
                            .debug_selector(move || selector.clone())
                            .child(note_row(text, true, cx))
                            .into_any_element(),
                    );
                }
                if !list.configured {
                    let selector = format!("broker-not-configured-{}", environment.id);
                    rows.push(
                        div()
                            .debug_selector(move || selector.clone())
                            .child(row(
                                "E2B is not configured on this environment",
                                "Configure a sandbox connection on the managing environment to create resources.",
                                None,
                                div().into_any_element(),
                                wide,
                                cx,
                            ))
                            .into_any_element(),
                    );
                }
                if list.resources.is_empty() {
                    let description = if access.can_create() && list.configured {
                        "Create a sandbox to run commands in an isolated workspace."
                    } else {
                        "Sandbox resources created through this environment appear here."
                    };
                    let selector = format!("broker-empty-{}", environment.id);
                    rows.push(
                        div()
                            .debug_selector(move || selector.clone())
                            .child(row(
                                "No E2B sandboxes yet",
                                description,
                                None,
                                div().into_any_element(),
                                wide,
                                cx,
                            ))
                            .into_any_element(),
                    );
                } else {
                    for resource in &list.resources {
                        rows.push(self.resource_row(&environment.id, resource, wide, cx));
                    }
                }
                rows.push(
                    note_row(
                        if list.conversation_configured == Some(true) {
                            "Conversations share this sandbox’s files and lifetime. State is checked on refresh; the execution host is not reported."
                        } else {
                            "Creating a sandbox does not start a coding thread. State is checked on refresh; the execution host is not reported."
                        },
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        vec![
            section_with_action(
                format!("E2B sandboxes managed by {}", environment.label),
                actions,
                group(rows, cx),
            )
            .into_any_element(),
        ]
    }

    pub fn environment_summary(
        &self,
        environment: &Environment,
        now_ms: u64,
        _cx: &gpui::App,
    ) -> Option<EnvironmentSummary> {
        let load = self.loads.get(&environment.id)?;
        if load.support != Support::Supported
            || load.access_denied
            || !Access::from_environment(environment).can_read()
        {
            return None;
        }
        match &load.inventory {
            InventoryState::Failed(_) => Some(EnvironmentSummary::Unavailable),
            InventoryState::Ready(list) if list.summary_visible() => {
                Some(EnvironmentSummary::Available(list.summary(now_ms)))
            }
            _ => None,
        }
    }

    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.create.as_ref()?;
        let busy = dialog.busy;
        let valid = self.create_payload(cx).is_some();
        let error = dialog.error.clone();
        let view = cx.entity();
        let body = vec![
            v_flex()
                .gap_4()
                .child(labeled("Name", field(&dialog.name, busy, window, cx)))
                .child(labeled(
                    "Lifetime (minutes)",
                    field(&dialog.lifetime, busy, window, cx),
                ))
                .children(error.map(|error| problem(error, cx)))
                .into_any_element(),
        ];
        let cancel = view.clone();
        let submit = view.clone();
        let dismiss = view;
        let footer = vec![
            button("broker-create-cancel", Variant::Outline, !busy, cx)
                .child("Cancel")
                .debug_selector(|| "broker-create-cancel".to_owned())
                .when(!busy, |button| {
                    button.on_click(move |_, _, cx| {
                        cancel.update(cx, |this, cx| {
                            this.create = None;
                            cx.notify();
                        });
                    })
                })
                .into_any_element(),
            button("broker-create-submit", Variant::Primary, !busy && valid, cx)
                .child(if busy {
                    spinner(12., Tokens::of(cx).muted_foreground)
                } else {
                    Icon::new(Icons::Plus).size_3p5().into_any_element()
                })
                .child("Create sandbox")
                .debug_selector(|| "broker-create-submit".to_owned())
                .on_click(move |_, _, cx| {
                    submit.update(cx, |this, cx| this.submit_create(cx));
                })
                .into_any_element(),
        ];
        let description = format!(
            "Managed through {}. The sandbox has its own temporary filesystem.",
            dialog.environment_label
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .debug_selector(|| "broker-create-dialog".to_owned())
                .child(dialog_of(
                    "broker-create-sandbox",
                    448.,
                    "Create E2B sandbox",
                    description,
                    body,
                    footer,
                    move |_, cx| {
                        dismiss.update(cx, |this, cx| {
                            if this.create.as_ref().is_some_and(|dialog| !dialog.busy) {
                                this.create = None;
                                cx.notify();
                            }
                        });
                    },
                    cx,
                ))
                .into_any_element(),
        )
    }

    pub fn close_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        if self.create.is_none() {
            return false;
        }
        if self.create.as_ref().is_some_and(|dialog| !dialog.busy) {
            self.create = None;
            cx.notify();
        }
        true
    }

    #[cfg(test)]
    pub fn set_inventory_for_test(
        &mut self,
        environment: &str,
        list: BrokerSandboxList,
        cx: &mut Context<Self>,
    ) {
        let load = self.loads.entry(environment.to_owned()).or_default();
        load.support = Support::Supported;
        load.inventory = InventoryState::Ready(list);
        cx.notify();
    }

    fn view(&self, environment: &Environment) -> View<'_> {
        let Some(load) = self.loads.get(&environment.id) else {
            return View::Hidden;
        };
        if load.support == Support::Unsupported {
            return View::Hidden;
        }
        let access = Access::from_environment(environment);
        if access == Access::Offline {
            return View::Offline;
        }
        if load.support == Support::Unknown {
            return if access == Access::Denied {
                View::PermissionRequired
            } else {
                View::Hidden
            };
        }
        if load.access_denied {
            return View::PermissionRequired;
        }
        match access {
            Access::Offline => View::Offline,
            Access::Checking => View::CheckingAccess,
            Access::Denied => View::PermissionRequired,
            Access::ReadOnly | Access::ReadWrite => match &load.inventory {
                InventoryState::Ready(list) => View::Ready(list),
                InventoryState::Failed(message) => View::Error(message),
                InventoryState::Idle | InventoryState::Loading => View::Loading,
            },
        }
    }

    fn resource_row(
        &self,
        environment: &str,
        resource: &BrokerSandboxResource,
        wide: bool,
        cx: &App,
    ) -> AnyElement {
        let mut status = resource.state.label().to_owned();
        if resource.state != crate::settings_broker_sandboxes::ResourceState::Stopped
            && resource
                .deadline_ms
                .is_some_and(|deadline| deadline <= now_ms())
        {
            status.push_str(" · Lease deadline passed");
        }
        let selector = format!("broker-resource-{environment}-{}", resource.id);
        div()
            .debug_selector(move || selector.clone())
            .child(row_with_status(
                resource.name.clone(),
                "Execution host: Not reported",
                Some(status.into()),
                div().into_any_element(),
                wide,
                cx,
            ))
            .into_any_element()
    }

    fn open_create(
        &mut self,
        environment_id: &str,
        environment_label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let allowed = self.loads.get(environment_id).is_some_and(|load| {
            load.support == Support::Supported
                && load.access.can_create()
                && matches!(&load.inventory, InventoryState::Ready(list) if list.configured)
        });
        if !allowed {
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let lifetime = cx.new(|cx| InputState::new(window, cx).default_value("15"));
        let subscriptions = vec![
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.create_input_changed(cx);
                }
            }),
            cx.subscribe_in(&lifetime, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.create_input_changed(cx);
                } else if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_create(cx);
                }
            }),
        ];
        self.create = Some(CreateDialog {
            environment_id: environment_id.to_owned(),
            environment_label: environment_label.to_owned(),
            name,
            lifetime,
            draft: CreateDraft::new(command_id()),
            busy: false,
            error: None,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn create_input_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.create {
            dialog.draft.request_id = command_id();
            dialog.error = None;
        }
        cx.notify();
    }

    fn create_payload(&self, cx: &App) -> Option<serde_json::Value> {
        let dialog = self.create.as_ref()?;
        let mut draft = dialog.draft.clone();
        draft.name = dialog.name.read(cx).value().to_string();
        draft.lifetime_minutes = dialog.lifetime.read(cx).value().to_string();
        draft.payload()
    }

    fn submit_create(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &self.create else {
            return;
        };
        if dialog.busy {
            return;
        }
        let environment_id = dialog.environment_id.clone();
        let Some(payload) = self.create_payload(cx) else {
            return;
        };
        let allowed = self.loads.get(&environment_id).is_some_and(|load| {
            load.access.can_create()
                && load.support == Support::Supported
                && !load.access_denied
                && matches!(&load.inventory, InventoryState::Ready(list) if list.configured)
        });
        if !allowed {
            if let Some(dialog) = &mut self.create {
                dialog.error = Some(
                    "This connection needs permission to create sandbox resources.".to_owned(),
                );
            }
            cx.notify();
            return;
        }
        let token = settings_sandboxes::next_token();
        let sender = self
            .senders
            .get(&environment_id)
            .cloned()
            .or_else(|| (environment_id == "primary").then(|| self.actions.clone()));
        let Some(sender) = sender else {
            if let Some(dialog) = &mut self.create {
                dialog.error = Some("The environment is not connected.".to_owned());
            }
            cx.notify();
            return;
        };
        if sender
            .try_send(Action::Call {
                token,
                call: Call::SandboxesCreate,
                payload,
            })
            .is_ok()
        {
            if let Some(load) = self.loads.get_mut(&environment_id) {
                load.create_request = Some(token);
            }
            if let Some(dialog) = &mut self.create {
                dialog.busy = true;
                dialog.error = None;
            }
        } else if let Some(dialog) = &mut self.create {
            dialog.error = Some("The environment is not connected.".to_owned());
        }
        cx.notify();
    }

    fn request_list(&mut self, environment: &str, cx: &mut Context<Self>) {
        let Some(load) = self.loads.get_mut(environment) else {
            return;
        };
        if load.support != Support::Supported
            || !load.access.can_read()
            || load.list_request.is_some()
        {
            return;
        }
        let sender = self
            .senders
            .get(environment)
            .cloned()
            .or_else(|| (environment == "primary").then(|| self.actions.clone()));
        let Some(sender) = sender else {
            load.inventory = InventoryState::Failed("The environment is not connected.".to_owned());
            cx.notify();
            return;
        };
        let token = settings_sandboxes::next_token();
        if !matches!(load.inventory, InventoryState::Ready(_)) {
            load.inventory = InventoryState::Loading;
        }
        if sender
            .try_send(Action::Call {
                token,
                call: Call::SandboxesList,
                payload: serde_json::json!({}),
            })
            .is_ok()
        {
            load.list_request = Some(token);
        } else {
            load.inventory = InventoryState::Failed("The environment is not connected.".to_owned());
        }
        cx.notify();
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

impl Render for BrokerSandboxesPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::PermissionState;
    use crate::projects::MachineKind;
    use crate::settings_broker_sandboxes::BrokerSummary;
    use gpui::div;

    struct TestView {
        panel: Entity<BrokerSandboxesPanel>,
        environment: Environment,
    }

    impl Render for TestView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let body = self.panel.update(cx, |panel, cx| {
                panel.render_environment(&self.environment, true, cx)
            });
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div().children(body).children(overlay)
        }
    }

    fn environment(connected: bool, permission: PermissionState) -> Environment {
        Environment {
            id: "primary".to_owned(),
            label: "Primary".to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: true,
            permission,
        }
    }

    fn list_value(name: &str) -> serde_json::Value {
        serde_json::json!({
            "configured": true,
            "conversationConfigured": true,
            "resources": [{
                "id": "resource-1",
                "name": name,
                "provider": "e2b",
                "leaseId": "lease-1",
                "state": "running",
                "deadlineMs": 2_000,
                "createdAtMs": 1_000,
                "observedAtMs": 1_500,
                "conversationCount": 0
            }]
        })
    }

    fn panel(
        cx: &mut gpui::TestAppContext,
        environment: Environment,
    ) -> (
        gpui::Entity<TestView>,
        Entity<BrokerSandboxesPanel>,
        async_channel::Receiver<Action>,
        &mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|_, cx| {
            let panel = cx.new(|cx| BrokerSandboxesPanel::new(actions.clone(), cx));
            TestView {
                panel,
                environment: environment.clone(),
            }
        });
        let panel = cx.update(|_, cx| view.read(cx).panel.clone());
        (view, panel, calls, cx)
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

    fn settle(
        panel: &Entity<BrokerSandboxesPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        event: CallEvent,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, event, cx);
            });
        });
    }

    fn expect_list(calls: &async_channel::Receiver<Action>) -> u64 {
        match calls.try_recv().expect("sandboxes.list call") {
            Action::Call {
                token,
                call: Call::SandboxesList,
                payload,
            } => {
                assert_eq!(payload, serde_json::json!({}));
                token
            }
            other => panic!("expected sandboxes.list, got {other:?}"),
        }
    }

    #[gpui::test]
    fn renders_offline_permission_summary_and_create_gates(cx: &mut gpui::TestAppContext) {
        let offline = environment(
            false,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, offline_panel, calls, cx) = panel(cx, offline.clone());
        cx.update(|_, cx| {
            offline_panel.update(cx, |panel, cx| panel.set_supported(&offline, true, cx));
        });
        draw(cx);
        assert!(cx.debug_bounds("broker-offline-primary").is_some());
        assert!(calls.try_recv().is_err());

        let denied = environment(true, PermissionState::denied());
        let (_view, denied_panel, _calls, cx) = panel(cx, denied.clone());
        cx.update(|_, cx| {
            denied_panel.update(cx, |panel, cx| panel.set_supported(&denied, true, cx));
        });
        draw(cx);
        assert!(cx.debug_bounds("broker-permission-primary").is_some());

        let read = environment(
            true,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, read_panel, calls, cx) = panel(cx, read.clone());
        cx.update(|_, cx| {
            read_panel.update(cx, |panel, cx| panel.set_supported(&read, true, cx));
        });
        let token = expect_list(&calls);
        settle(
            &read_panel,
            cx,
            token,
            CallEvent::Done(list_value("review-sandbox")),
        );
        draw(cx);
        assert!(cx.debug_bounds("broker-summary-primary").is_some());
        assert!(cx.debug_bounds("broker-create-primary").is_none());

        let operate =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                "orchestration:read".to_owned(),
                "orchestration:operate".to_owned(),
            ]));
        let writable = environment(true, operate);
        let (_view, writable_panel, calls, cx) = panel(cx, writable.clone());
        cx.update(|_, cx| {
            writable_panel.update(cx, |panel, cx| panel.set_supported(&writable, true, cx));
        });
        let token = expect_list(&calls);
        settle(
            &writable_panel,
            cx,
            token,
            CallEvent::Done(list_value("review-sandbox")),
        );
        draw(cx);
        assert!(cx.debug_bounds("broker-create-primary").is_some());
        assert_eq!(
            cx.update(|_, cx| writable_panel
                .read(cx)
                .environment_summary(&writable, 1_500, cx)),
            Some(EnvironmentSummary::Available(BrokerSummary {
                count: 1,
                running: 1,
                unknown: 0
            }))
        );
        cx.update(|_, cx| {
            writable_panel.update(cx, |panel, cx| {
                panel.set_inventory_for_test(
                    "primary",
                    BrokerSandboxList {
                        configured: false,
                        conversation_configured: None,
                        resources: Vec::new(),
                    },
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("broker-create-primary").is_none());
    }

    #[gpui::test]
    fn refresh_keeps_ready_resources_and_ignores_stale_replies(cx: &mut gpui::TestAppContext) {
        let environment = environment(
            true,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, panel, calls, cx) = panel(cx, environment.clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_supported(&environment, true, cx));
        });
        let first = expect_list(&calls);
        settle(&panel, cx, first, CallEvent::Done(list_value("before")));
        draw(cx);
        assert!(cx.debug_bounds("broker-summary-primary").is_some());

        click(cx, "broker-refresh-primary");
        let second = expect_list(&calls);
        assert_ne!(first, second);
        assert!(matches!(
            cx.update(|_, cx| panel.read(cx).loads["primary"].inventory.clone()),
            InventoryState::Ready(_)
        ));

        settle(&panel, cx, first, CallEvent::Done(list_value("stale")));
        assert!(matches!(
            cx.update(|_, cx| panel.read(cx).loads["primary"].inventory.clone()),
            InventoryState::Ready(ref list) if list.resources[0].name == "before"
        ));
        settle(&panel, cx, second, CallEvent::Done(list_value("after")));
        assert!(matches!(
            cx.update(|_, cx| panel.read(cx).loads["primary"].inventory.clone()),
            InventoryState::Ready(ref list) if list.resources[0].name == "after"
        ));
    }

    #[gpui::test]
    fn reconnect_restarts_an_interrupted_broker_inventory_load(cx: &mut gpui::TestAppContext) {
        let online = environment(
            true,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, panel, calls, cx) = panel(cx, online.clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_supported(&online, true, cx));
        });
        let old = expect_list(&calls);
        let offline = Environment {
            connected: false,
            ..online.clone()
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.sync_environments(&[offline], HashMap::new(), cx);
                panel.sync_environments(&[online], HashMap::new(), cx);
            })
        });
        let current = expect_list(&calls);
        assert_ne!(old, current);
        settle(&panel, cx, old, CallEvent::Done(list_value("stale")));
        settle(&panel, cx, current, CallEvent::Done(list_value("current")));
        assert!(matches!(
            cx.update(|_, cx| panel.read(cx).loads["primary"].inventory.clone()),
            InventoryState::Ready(ref list) if list.resources[0].name == "current"
        ));
    }

    #[gpui::test]
    fn create_dialog_emits_the_existing_rpc_without_provisioning(cx: &mut gpui::TestAppContext) {
        let operate =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                "orchestration:read".to_owned(),
                "orchestration:operate".to_owned(),
            ]));
        let environment = environment(true, operate);
        let (_view, panel, calls, cx) = panel(cx, environment.clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_supported(&environment, true, cx));
        });
        let token = expect_list(&calls);
        settle(&panel, cx, token, CallEvent::Done(list_value("existing")));

        click(cx, "broker-create-primary");
        assert!(cx.debug_bounds("broker-create-dialog").is_some());
        let name = cx.update(|_, cx| panel.read(cx).create.as_ref().expect("dialog").name.clone());
        cx.update(|window, cx| {
            name.update(cx, |name, cx| name.set_value("review-sandbox", window, cx))
        });
        let (name_value, lifetime_value, payload) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let dialog = panel.create.as_ref().expect("dialog");
            (
                dialog.name.read(cx).value().to_string(),
                dialog.lifetime.read(cx).value().to_string(),
                panel.create_payload(cx),
            )
        });
        assert_eq!(name_value, "review-sandbox");
        assert_eq!(lifetime_value, "15");
        assert!(payload.is_some());
        click(cx, "broker-create-submit");

        match calls.try_recv().expect("sandboxes.create call") {
            Action::Call {
                call: Call::SandboxesCreate,
                payload,
                ..
            } => {
                assert_eq!(payload["name"], "review-sandbox");
                assert_eq!(payload["timeoutMs"], 900_000);
                assert!(
                    payload["requestId"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty())
                );
            }
            other => panic!("expected sandboxes.create, got {other:?}"),
        }
        assert!(cx.debug_bounds("broker-create-dialog").is_some());
    }
}
