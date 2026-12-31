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
use crate::localization::settings_text as tr;
use crate::settings_broker_sandboxes::{
    Access, BrokerSandboxConversation, BrokerSandboxConversationPage, BrokerSandboxList,
    BrokerSandboxResource, BrokerSandboxStartConversation, CreateDraft, EnvironmentSummary,
};
use crate::settings_labs::Environment;
use crate::settings_sandboxes;
use crate::status::CallEvent;
use crate::usage_data::{Zone, format_date_time_medium};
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
    pub can_start_conversation: bool,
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
            can_start_conversation: false,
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

#[derive(Clone, Debug)]
struct ConversationAction {
    request_id: String,
    request: Option<u64>,
    error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ConversationPageState {
    Loading,
    Ready(BrokerSandboxConversationPage),
    Failed(String),
}

struct ConversationsDialog {
    environment_id: String,
    resource_id: String,
    resource_name: String,
    cursors: Vec<Option<String>>,
    request: Option<u64>,
    page: ConversationPageState,
}

impl ConversationsDialog {
    fn cursor(&self) -> Option<&str> {
        self.cursors.last().and_then(|cursor| cursor.as_deref())
    }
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
    conversations: Option<ConversationsDialog>,
    conversation_actions: HashMap<(String, String), ConversationAction>,
    zone: Zone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrokerSandboxesEvent {
    OpenThread {
        environment: String,
        thread_id: String,
    },
}

impl gpui::EventEmitter<BrokerSandboxesEvent> for BrokerSandboxesPanel {}

impl BrokerSandboxesPanel {
    pub fn new(actions: ActionSender, _cx: &mut Context<Self>) -> Self {
        Self {
            actions,
            senders: HashMap::new(),
            loads: HashMap::new(),
            create: None,
            conversations: None,
            conversation_actions: HashMap::new(),
            zone: Zone::detect(),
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
        if self.conversations.as_ref().is_some_and(|dialog| {
            !environments.iter().any(|environment| {
                environment.id == dialog.environment_id
                    && Access::from_environment(environment).can_read()
            })
        }) {
            self.conversations = None;
        }
        self.conversation_actions
            .retain(|(environment_id, _), action| {
                let Some(environment) = environments
                    .iter()
                    .find(|environment| environment.id == *environment_id)
                else {
                    return false;
                };
                if !Access::from_environment(environment)
                    .can_start_conversation(&environment.permission)
                {
                    action.request = None;
                }
                true
            });
        let mut request = Vec::new();
        for environment in environments {
            let access = Access::from_environment(environment);
            let load = self.loads.entry(environment.id.clone()).or_default();
            load.access = access;
            load.can_start_conversation = access.can_start_conversation(&environment.permission);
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
            load.can_start_conversation = access.can_start_conversation(&environment.permission);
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
        if !supported {
            if self
                .create
                .as_ref()
                .is_some_and(|dialog| dialog.environment_id == environment.id)
            {
                self.create = None;
            }
            if self
                .conversations
                .as_ref()
                .is_some_and(|dialog| dialog.environment_id == environment.id)
            {
                self.conversations = None;
            }
            self.conversation_actions
                .retain(|(environment_id, _), _| environment_id != &environment.id);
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

    fn open_conversations(
        &mut self,
        environment: &Environment,
        resource: &BrokerSandboxResource,
        cx: &mut Context<Self>,
    ) {
        let allowed = self
            .loads
            .get(&environment.id)
            .is_some_and(|load| load.support == Support::Supported && load.access.can_read());
        if !allowed {
            return;
        }
        self.create = None;
        self.conversations = Some(ConversationsDialog {
            environment_id: environment.id.clone(),
            resource_id: resource.id.clone(),
            resource_name: resource.name.clone(),
            cursors: vec![None],
            request: None,
            page: ConversationPageState::Loading,
        });
        self.request_conversations_page(false, cx);
    }

    fn refresh_conversations(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.conversations else {
            return;
        };
        dialog.request = None;
        self.request_conversations_page(true, cx);
    }

    fn previous_conversation_page(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.conversations else {
            return;
        };
        if dialog.request.is_some() || dialog.cursors.len() == 1 {
            return;
        }
        dialog.cursors.pop();
        dialog.page = ConversationPageState::Loading;
        self.request_conversations_page(false, cx);
    }

    fn next_conversation_page(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.conversations else {
            return;
        };
        if dialog.request.is_some() {
            return;
        }
        let next = match &dialog.page {
            ConversationPageState::Ready(page) => page.next_cursor.clone(),
            _ => None,
        };
        let Some(next) = next else {
            return;
        };
        dialog.cursors.push(Some(next));
        dialog.page = ConversationPageState::Loading;
        self.request_conversations_page(false, cx);
    }

    fn request_conversations_page(&mut self, keep_page: bool, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.conversations else {
            return;
        };
        if dialog.request.is_some() {
            return;
        }
        let Some(load) = self.loads.get(&dialog.environment_id) else {
            dialog.page = ConversationPageState::Failed(tr("The environment is not connected."));
            cx.notify();
            return;
        };
        if load.support != Support::Supported || !load.access.can_read() {
            dialog.page = ConversationPageState::Failed(
                "This connection needs permission to view threads to read sandbox conversations."
                    .to_owned(),
            );
            cx.notify();
            return;
        }
        let Some(sender) = self
            .senders
            .get(&dialog.environment_id)
            .cloned()
            .or_else(|| (dialog.environment_id == "primary").then(|| self.actions.clone()))
        else {
            dialog.page = ConversationPageState::Failed(tr("The environment is not connected."));
            cx.notify();
            return;
        };
        let mut payload = serde_json::json!({
            "id": dialog.resource_id,
            "limit": 20,
        });
        if let Some(cursor) = dialog.cursor() {
            payload["cursor"] = serde_json::Value::String(cursor.to_owned());
        }
        let token = settings_sandboxes::next_token();
        if !keep_page {
            dialog.page = ConversationPageState::Loading;
        }
        if sender
            .try_send(Action::Call {
                token,
                call: Call::SandboxesListConversations,
                payload,
            })
            .is_ok()
        {
            dialog.request = Some(token);
        } else {
            dialog.page = ConversationPageState::Failed(tr("The environment is not connected."));
        }
        cx.notify();
    }

    fn settle_conversations(
        &mut self,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(event, CallEvent::Progress(_)) {
            return true;
        }
        let Some(dialog) = &mut self.conversations else {
            return true;
        };
        if dialog.request != Some(token) {
            return false;
        }
        dialog.request = None;
        dialog.page = match event {
            CallEvent::Done(value) => match BrokerSandboxConversationPage::decode(value) {
                Ok(page) => ConversationPageState::Ready(page),
                Err(message) => ConversationPageState::Failed(message),
            },
            CallEvent::Failed(message) => ConversationPageState::Failed(message),
            CallEvent::Progress(_) => unreachable!("progress returned above"),
        };
        cx.notify();
        true
    }

    fn start_conversation(&mut self, environment: &str, resource_id: &str, cx: &mut Context<Self>) {
        let now = now_ms();
        let Some((usable, configured)) = self.loads.get(environment).and_then(|load| {
            let InventoryState::Ready(list) = &load.inventory else {
                return None;
            };
            let resource = list
                .resources
                .iter()
                .find(|resource| resource.id == resource_id)?;
            let usable = load.support == Support::Supported
                && load.can_start_conversation
                && resource.state == crate::settings_broker_sandboxes::ResourceState::Running
                && resource.observed_at_ms.is_some()
                && resource.deadline_ms.is_none_or(|deadline| deadline > now);
            Some((usable, list.conversation_configured == Some(true)))
        }) else {
            return;
        };
        if !usable || !configured {
            return;
        }
        let sender = self
            .senders
            .get(environment)
            .cloned()
            .or_else(|| (environment == "primary").then(|| self.actions.clone()));
        let key = (environment.to_owned(), resource_id.to_owned());
        let action = self
            .conversation_actions
            .entry(key)
            .or_insert_with(|| ConversationAction {
                request_id: command_id(),
                request: None,
                error: None,
            });
        if action.request.is_some() {
            return;
        }
        let Some(sender) = sender else {
            action.error = Some(tr("The environment is not connected."));
            cx.notify();
            return;
        };
        let token = settings_sandboxes::next_token();
        let payload = serde_json::json!({
            "id": resource_id,
            "requestId": action.request_id,
        });
        action.error = None;
        if sender
            .try_send(Action::Call {
                token,
                call: Call::SandboxesStartConversation,
                payload,
            })
            .is_ok()
        {
            action.request = Some(token);
        } else {
            action.error = Some(tr("The environment is not connected."));
        }
        cx.notify();
    }

    fn settle_conversation_start(
        &mut self,
        key: (String, String),
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(event, CallEvent::Progress(_)) {
            return true;
        }
        let Some(action) = self.conversation_actions.get_mut(&key) else {
            return true;
        };
        if action.request != Some(token) {
            return false;
        }
        action.request = None;
        let environment = key.0.clone();
        let mut opened = None;
        match event {
            CallEvent::Done(value) => match BrokerSandboxStartConversation::decode(value) {
                Ok(result) => {
                    action.error = None;
                    action.request_id = command_id();
                    opened = Some(result.thread_id);
                }
                Err(message) => action.error = Some(message),
            },
            CallEvent::Failed(message) => action.error = Some(message),
            CallEvent::Progress(_) => unreachable!("progress returned above"),
        }
        self.request_list(&environment, cx);
        if let Some(thread_id) = opened {
            cx.emit(BrokerSandboxesEvent::OpenThread {
                environment,
                thread_id,
            });
        }
        cx.notify();
        true
    }

    fn open_conversation(&mut self, environment: &str, thread_id: &str, cx: &mut Context<Self>) {
        self.conversations = None;
        cx.emit(BrokerSandboxesEvent::OpenThread {
            environment: environment.to_owned(),
            thread_id: thread_id.to_owned(),
        });
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) -> bool {
        if self
            .conversations
            .as_ref()
            .is_some_and(|dialog| dialog.request == Some(token))
        {
            return self.settle_conversations(token, event, cx);
        }
        if let Some(key) = self
            .conversation_actions
            .iter()
            .find_map(|(key, action)| (action.request == Some(token)).then(|| key.clone()))
        {
            return self.settle_conversation_start(key, token, event, cx);
        }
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
            self.conversations = None;
            self.conversation_actions.clear();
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
                .child(tr("Refresh"))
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
                    .child(tr("Create sandbox"))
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
                            tr("Environment offline"),
                            tr("Connect this environment to view its sandboxes."),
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
                            tr("Checking access…"),
                            tr("Reading this environment's sandbox capability."),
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
                            tr("Permission required"),
                            tr("This connection needs permission to view threads to read sandbox resources."),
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
                            tr("Loading sandboxes…"),
                            tr("Reading broker-managed sandbox resources."),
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
                            tr("Could not load sandboxes"),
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
                                tr("E2B is not configured on this environment"),
                                tr("Configure a sandbox connection on the managing environment to create resources."),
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
                                tr("No E2B sandboxes yet"),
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
                        rows.push(self.resource_row(
                            environment,
                            resource,
                            list.conversation_configured == Some(true),
                            wide,
                            cx,
                        ));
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
        if self.conversations.is_some() {
            return self.conversations_overlay(cx);
        }
        self.create_overlay(window, cx)
    }

    fn create_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.create.as_ref()?;
        let busy = dialog.busy;
        let valid = self.create_payload(cx).is_some();
        let error = dialog.error.clone();
        let view = cx.entity();
        let body = vec![
            v_flex()
                .gap_4()
                .child(labeled(tr("Name"), field(&dialog.name, busy, window, cx)))
                .child(labeled(
                    tr("Lifetime (minutes)"),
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
                .child(tr("Cancel"))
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
                .child(tr("Create sandbox"))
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

    fn conversations_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.conversations.as_ref()?;
        let theme = Tokens::of(cx);
        let pending = dialog.request.is_some();
        let view = cx.entity();
        let refresh = view.clone();
        let mut body = vec![
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .pb_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr("Newest first")),
                )
                .child(
                    xs_button(
                        "broker-conversations-refresh",
                        Variant::GhostMuted,
                        !pending,
                        cx,
                    )
                    .child(if pending {
                        spinner(12., theme.muted_foreground)
                    } else {
                        Icon::new(Icons::RefreshCw).size_3p5().into_any_element()
                    })
                    .child(tr("Refresh"))
                    .debug_selector(|| "broker-conversations-refresh".to_owned())
                    .when(!pending, |button| {
                        button.on_click(move |_, _, cx| {
                            refresh.update(cx, |this, cx| this.refresh_conversations(cx));
                        })
                    })
                    .into_any_element(),
                )
                .into_any_element(),
        ];
        match &dialog.page {
            ConversationPageState::Loading => {
                body.push(
                    div()
                        .debug_selector(|| "broker-conversations-loading".to_owned())
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(tr("Loading conversations…"))
                        .into_any_element(),
                );
            }
            ConversationPageState::Failed(message) => {
                body.push(
                    div()
                        .debug_selector(|| "broker-conversations-error".to_owned())
                        .child(problem(message.clone(), cx))
                        .into_any_element(),
                );
            }
            ConversationPageState::Ready(page) if page.conversations.is_empty() => {
                body.push(
                    div()
                        .debug_selector(|| "broker-conversations-empty".to_owned())
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(tr("No conversations on this page."))
                        .into_any_element(),
                );
            }
            ConversationPageState::Ready(page) => {
                let mut list = v_flex();
                for (index, conversation) in page.conversations.iter().enumerate() {
                    if index > 0 {
                        list = list.child(div().h(px(1.)).w_full().bg(theme.border.opacity(0.5)));
                    }
                    list =
                        list.child(self.conversation_row(&dialog.environment_id, conversation, cx));
                }
                body.push(list.into_any_element());
            }
        }
        let previous_enabled = !pending && dialog.cursors.len() > 1;
        let next_enabled = !pending
            && matches!(
                &dialog.page,
                ConversationPageState::Ready(page) if page.next_cursor.is_some()
            );
        let previous = view.clone();
        let next = view.clone();
        let close = view.clone();
        let dismiss = view;
        let footer = vec![
            h_flex()
                .flex_1()
                .items_center()
                .gap_1()
                .child(
                    button(
                        "broker-conversations-previous",
                        Variant::Outline,
                        previous_enabled,
                        cx,
                    )
                    .child(tr("Previous"))
                    .debug_selector(|| "broker-conversations-previous".to_owned())
                    .when(previous_enabled, |button| {
                        button.on_click(move |_, _, cx| {
                            previous.update(cx, |this, cx| this.previous_conversation_page(cx));
                        })
                    })
                    .into_any_element(),
                )
                .child(
                    button(
                        "broker-conversations-next",
                        Variant::Outline,
                        next_enabled,
                        cx,
                    )
                    .child(tr("Next"))
                    .debug_selector(|| "broker-conversations-next".to_owned())
                    .when(next_enabled, |button| {
                        button.on_click(move |_, _, cx| {
                            next.update(cx, |this, cx| this.next_conversation_page(cx));
                        })
                    })
                    .into_any_element(),
                )
                .into_any_element(),
            button("broker-conversations-close", Variant::Outline, true, cx)
                .child(tr("Close"))
                .debug_selector(|| "broker-conversations-close".to_owned())
                .on_click(move |_, _, cx| {
                    close.update(cx, |this, cx| {
                        this.conversations = None;
                        cx.notify();
                    });
                })
                .into_any_element(),
        ];
        let title = format!("Conversations in {}", dialog.resource_name);
        Some(
            div()
                .absolute()
                .inset_0()
                .debug_selector(|| "broker-conversations-dialog".to_owned())
                .child(dialog_of(
                    "broker-conversations-list",
                    512.,
                    title,
                    "Conversations share this sandbox’s files and lifetime.",
                    body,
                    footer,
                    move |_, cx| {
                        dismiss.update(cx, |this, cx| {
                            this.conversations = None;
                            cx.notify();
                        });
                    },
                    cx,
                ))
                .into_any_element(),
        )
    }

    fn conversation_row(
        &self,
        environment: &str,
        conversation: &BrokerSandboxConversation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let title = conversation.title.trim();
        let title = if title.is_empty() {
            "Untitled conversation".to_owned()
        } else {
            title.to_owned()
        };
        let created = i64::try_from(conversation.created_at_ms).map_or_else(
            |_| conversation.created_at_ms.to_string(),
            |created| format_date_time_medium(created, &self.zone),
        );
        let (label, foreground, background): (&str, gpui::Hsla, gpui::Hsla) = if conversation.active
        {
            (
                "Active",
                if theme.dark {
                    gpui::rgb(0x60a5fa)
                } else {
                    gpui::rgb(0x1d4ed8)
                }
                .into(),
                gpui::rgb(0x3b82f6).opacity(0.1).into(),
            )
        } else {
            ("Idle", theme.muted_foreground, theme.accent)
        };
        let selector = format!(
            "broker-conversation-{environment}-{}",
            conversation.thread_id
        );
        let environment = environment.to_owned();
        let thread_id = conversation.thread_id.clone();
        let view = cx.entity();
        div()
            .id(gpui::ElementId::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .cursor_pointer()
            .hover(|style| style.bg(theme.accent))
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.open_conversation(&environment, &thread_id, cx);
                });
            })
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_3()
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .gap_0p5()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(created),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .rounded_full()
                            .px_2()
                            .py_0p5()
                            .bg(background)
                            .text_xs()
                            .text_color(foreground)
                            .child(label),
                    ),
            )
            .into_any_element()
    }

    pub fn close_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        if self.conversations.take().is_some() {
            cx.notify();
            return true;
        }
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
        environment: &Environment,
        resource: &BrokerSandboxResource,
        conversation_configured: bool,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut status = resource.state.label().to_owned();
        if resource.state != crate::settings_broker_sandboxes::ResourceState::Stopped
            && resource
                .deadline_ms
                .is_some_and(|deadline| deadline <= now_ms())
        {
            status.push_str(" · Lease deadline passed");
        }
        let selector = format!("broker-resource-{}-{}", environment.id, resource.id);
        let control = self.resource_controls(environment, resource, conversation_configured, cx);
        div()
            .debug_selector(move || selector.clone())
            .child(row_with_status(
                resource.name.clone(),
                "Execution host: Not reported",
                Some(status.into()),
                control,
                wide,
                cx,
            ))
            .into_any_element()
    }

    fn resource_controls(
        &self,
        environment: &Environment,
        resource: &BrokerSandboxResource,
        conversation_configured: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (environment.id.clone(), resource.id.clone());
        let action = self.conversation_actions.get(&key);
        let can_start = self.loads.get(&environment.id).is_some_and(|load| {
            load.support == Support::Supported && load.can_start_conversation && !load.access_denied
        });
        let expired = resource
            .deadline_ms
            .is_some_and(|deadline| deadline <= now_ms());
        let usable = resource.state == crate::settings_broker_sandboxes::ResourceState::Running
            && resource.observed_at_ms.is_some()
            && !expired;
        let mut controls = h_flex().flex_wrap().items_center().gap_1();
        if resource.conversation_count > 0 {
            let target_environment = environment.clone();
            let target_resource = resource.clone();
            let view = cx.entity();
            let selector = format!("broker-conversations-{}-{}", environment.id, resource.id);
            controls = controls.child(
                xs_button(
                    format!("broker-conversations-{}-{}", environment.id, resource.id),
                    Variant::Outline,
                    true,
                    cx,
                )
                .child(Icon::new(Icons::MessageSquareText).size_3p5())
                .child(format!("Conversations ({})", resource.conversation_count))
                .debug_selector(move || selector.clone())
                .on_click(move |_, _, cx| {
                    let environment = target_environment.clone();
                    let resource = target_resource.clone();
                    view.update(cx, |this, cx| {
                        this.open_conversations(&environment, &resource, cx);
                    });
                })
                .into_any_element(),
            );
        }
        if conversation_configured && can_start {
            let environment_id = environment.id.clone();
            let resource_id = resource.id.clone();
            let view = cx.entity();
            let busy = action.is_some_and(|action| action.request.is_some());
            let selector = format!("broker-new-conversation-{}-{resource_id}", environment.id);
            controls = controls.child(
                xs_button(
                    format!("broker-new-conversation-{}-{resource_id}", environment.id),
                    Variant::Primary,
                    !busy && usable,
                    cx,
                )
                .child(if busy {
                    spinner(12., Tokens::of(cx).muted_foreground)
                } else {
                    Icon::new(Icons::Plus).size_3p5().into_any_element()
                })
                .child(tr("New conversation"))
                .debug_selector(move || selector.clone())
                .when(!busy && usable, |button| {
                    button.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.start_conversation(&environment_id, &resource_id, cx);
                        });
                    })
                })
                .into_any_element(),
            );
        }
        let error = action.and_then(|action| action.error.clone());
        let error_selector = format!(
            "broker-new-conversation-error-{}-{}",
            environment.id, resource.id
        );
        v_flex()
            .items_end()
            .gap_1()
            .child(controls)
            .children(error.map(|error| {
                let selector = error_selector.clone();
                div()
                    .debug_selector(move || selector.clone())
                    .max_w(px(288.))
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(Tokens::of(cx).destructive)
                    .child(error)
            }))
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
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Name")));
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
                dialog.error = Some(tr("The environment is not connected."));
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
            dialog.error = Some(tr("The environment is not connected."));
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
            load.inventory = InventoryState::Failed(tr("The environment is not connected."));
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
            load.inventory = InventoryState::Failed(tr("The environment is not connected."));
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
    use super::super::test_support::{click, draw, expect_call};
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
        list_value_with(name, true, 0)
    }

    fn list_value_with(
        name: &str,
        conversation_configured: bool,
        conversation_count: u64,
    ) -> serde_json::Value {
        serde_json::json!({
            "configured": true,
            "conversationConfigured": conversation_configured,
            "resources": [{
                "id": "resource-1",
                "name": name,
                "provider": "e2b",
                "leaseId": "lease-1",
                "state": "running",
                "deadlineMs": 2_000,
                "createdAtMs": 1_000,
                "observedAtMs": 1_500,
                "conversationCount": conversation_count
            }]
        })
    }

    fn conversation_page(
        conversations: &[(&str, &str, bool)],
        next_cursor: Option<&str>,
    ) -> serde_json::Value {
        serde_json::json!({
            "conversations": conversations
                .iter()
                .enumerate()
                .map(|(index, (thread_id, title, active))| serde_json::json!({
                    "threadId": thread_id,
                    "title": title,
                    "active": active,
                    "createdAtMs": 1_700_000_000_000u64 + index as u64,
                }))
                .collect::<Vec<_>>(),
            "nextCursor": next_cursor,
        })
    }

    fn panel(
        cx: &mut gpui::TestAppContext,
        environment: Environment,
    ) -> (
        gpui::Entity<TestView>,
        Entity<BrokerSandboxesPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (view, mut cx) = cx.add_window_view(|_, cx| {
            let panel = cx.new(|cx| BrokerSandboxesPanel::new(actions.clone(), cx));
            TestView {
                panel,
                environment: environment.clone(),
            }
        });
        let panel = cx.update(|_, cx| view.read(cx).panel.clone());
        (view, panel, calls, cx)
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
        let (token, payload) = expect_call(calls, Call::SandboxesList);
        assert_eq!(payload, serde_json::json!({}));
        token
    }

    #[gpui::test]
    fn renders_offline_permission_summary_and_create_gates(cx: &mut gpui::TestAppContext) {
        let offline = environment(
            false,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, offline_panel, calls, ref mut cx) = panel(cx, offline.clone());
        cx.update(|_, cx| {
            offline_panel.update(cx, |panel, cx| panel.set_supported(&offline, true, cx));
        });
        draw(cx);
        assert!(cx.debug_bounds("broker-offline-primary").is_some());
        assert!(calls.try_recv().is_err());

        let denied = environment(true, PermissionState::denied());
        let (_view, denied_panel, _calls, ref mut cx) = panel(cx, denied.clone());
        cx.update(|_, cx| {
            denied_panel.update(cx, |panel, cx| panel.set_supported(&denied, true, cx));
        });
        draw(cx);
        assert!(cx.debug_bounds("broker-permission-primary").is_some());

        let read = environment(
            true,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, read_panel, calls, ref mut cx) = panel(cx, read.clone());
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
        let (_view, writable_panel, calls, ref mut cx) = panel(cx, writable.clone());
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
        let (_view, panel, calls, ref mut cx) = panel(cx, environment.clone());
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
        let (_view, panel, calls, ref mut cx) = panel(cx, online.clone());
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
        let (_view, panel, calls, ref mut cx) = panel(cx, environment.clone());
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

    #[gpui::test]
    fn conversation_actions_follow_configuration_and_scope_gates(cx: &mut gpui::TestAppContext) {
        let read = environment(
            true,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, read_panel, calls, ref mut cx) = panel(cx, read.clone());
        cx.update(|_, cx| read_panel.update(cx, |panel, cx| panel.set_supported(&read, true, cx)));
        let token = expect_list(&calls);
        settle(
            &read_panel,
            cx,
            token,
            CallEvent::Done(list_value_with("review-sandbox", true, 2)),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("broker-conversations-primary-resource-1")
                .is_some()
        );
        assert!(
            cx.debug_bounds("broker-new-conversation-primary-resource-1")
                .is_none()
        );

        let operate =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                "orchestration:read".to_owned(),
                "orchestration:operate".to_owned(),
            ]));
        let operate = environment(true, operate);
        let (_view, operate_panel, calls, ref mut cx) = panel(cx, operate.clone());
        cx.update(|_, cx| {
            operate_panel.update(cx, |panel, cx| panel.set_supported(&operate, true, cx))
        });
        let token = expect_list(&calls);
        settle(
            &operate_panel,
            cx,
            token,
            CallEvent::Done(list_value_with("review-sandbox", true, 2)),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("broker-new-conversation-primary-resource-1")
                .is_none()
        );

        let full =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                "orchestration:read".to_owned(),
                "orchestration:operate".to_owned(),
                "terminal:operate".to_owned(),
            ]));
        let full = environment(true, full);
        let (_view, full_panel, calls, ref mut cx) = panel(cx, full.clone());
        cx.update(|_, cx| full_panel.update(cx, |panel, cx| panel.set_supported(&full, true, cx)));
        let token = expect_list(&calls);
        settle(
            &full_panel,
            cx,
            token,
            CallEvent::Done(list_value_with("review-sandbox", true, 2)),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("broker-new-conversation-primary-resource-1")
                .is_some()
        );

        cx.update(|_, cx| {
            full_panel.update(cx, |panel, cx| {
                panel.set_inventory_for_test(
                    "primary",
                    BrokerSandboxList::decode(list_value_with("review-sandbox", false, 2))
                        .expect("broker list"),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("broker-conversations-primary-resource-1")
                .is_some()
        );
        assert!(
            cx.debug_bounds("broker-new-conversation-primary-resource-1")
                .is_none()
        );
    }

    #[gpui::test]
    fn new_conversation_requires_a_running_observed_unexpired_sandbox(
        cx: &mut gpui::TestAppContext,
    ) {
        let permission =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                "orchestration:read".to_owned(),
                "orchestration:operate".to_owned(),
                "terminal:operate".to_owned(),
            ]));
        let environment = environment(true, permission);
        let (_view, panel, calls, ref mut cx) = panel(cx, environment.clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_supported(&environment, true, cx))
        });
        let token = expect_list(&calls);
        let mut expired = list_value_with("review-sandbox", true, 0);
        expired["resources"][0]["deadlineMs"] = serde_json::json!(1);
        settle(&panel, cx, token, CallEvent::Done(expired));
        draw(cx);
        click(cx, "broker-new-conversation-primary-resource-1");
        assert!(calls.try_recv().is_err());

        let mut unobserved = list_value_with("review-sandbox", true, 0);
        unobserved["resources"][0]["observedAtMs"] = serde_json::Value::Null;
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_inventory_for_test(
                    "primary",
                    BrokerSandboxList::decode(unobserved).expect("broker list"),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "broker-new-conversation-primary-resource-1");
        assert!(calls.try_recv().is_err());

        let mut stopped = list_value_with("review-sandbox", true, 0);
        stopped["resources"][0]["state"] = serde_json::json!("stopped");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_inventory_for_test(
                    "primary",
                    BrokerSandboxList::decode(stopped).expect("broker list"),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "broker-new-conversation-primary-resource-1");
        assert!(calls.try_recv().is_err());

        let mut usable = list_value_with("review-sandbox", true, 0);
        usable["resources"][0]["deadlineMs"] = serde_json::json!(u64::MAX);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_inventory_for_test(
                    "primary",
                    BrokerSandboxList::decode(usable).expect("broker list"),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "broker-new-conversation-primary-resource-1");
        let (_, payload) = expect_call(&calls, Call::SandboxesStartConversation);
        assert_eq!(payload["id"], "resource-1");
    }

    #[gpui::test]
    fn conversation_dialog_pages_refreshes_and_ignores_stale_replies(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment = environment(
            true,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, panel, calls, ref mut cx) = panel(cx, environment.clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_supported(&environment, true, cx))
        });
        let token = expect_list(&calls);
        settle(
            &panel,
            cx,
            token,
            CallEvent::Done(list_value_with("review-sandbox", false, 3)),
        );
        draw(cx);

        click(cx, "broker-conversations-primary-resource-1");
        let (first, payload) = expect_call(&calls, Call::SandboxesListConversations);
        assert_eq!(
            payload,
            serde_json::json!({"id": "resource-1", "limit": 20})
        );
        draw(cx);
        assert!(cx.debug_bounds("broker-conversations-dialog").is_some());
        assert!(cx.debug_bounds("broker-conversations-loading").is_some());

        settle(
            &panel,
            cx,
            first,
            CallEvent::Done(conversation_page(
                &[
                    ("newest", "Newest conversation", true),
                    ("middle", "Middle conversation", false),
                ],
                Some("middle"),
            )),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("broker-conversation-primary-newest")
                .is_some()
        );
        assert!(cx.debug_bounds("broker-conversations-next").is_some());

        click(cx, "broker-conversations-next");
        let (second, payload) = expect_call(&calls, Call::SandboxesListConversations);
        assert_eq!(
            payload,
            serde_json::json!({"id": "resource-1", "limit": 20, "cursor": "middle"})
        );
        settle(
            &panel,
            cx,
            second,
            CallEvent::Done(conversation_page(
                &[("oldest", "Oldest conversation", false)],
                None,
            )),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("broker-conversation-primary-oldest")
                .is_some()
        );
        assert!(
            cx.debug_bounds("broker-conversation-primary-newest")
                .is_none()
        );

        click(cx, "broker-conversations-previous");
        let (third, payload) = expect_call(&calls, Call::SandboxesListConversations);
        assert_eq!(
            payload,
            serde_json::json!({"id": "resource-1", "limit": 20})
        );
        settle(
            &panel,
            cx,
            third,
            CallEvent::Done(conversation_page(
                &[
                    ("newest", "Newest conversation", true),
                    ("middle", "Middle conversation", false),
                ],
                Some("middle"),
            )),
        );
        draw(cx);

        click(cx, "broker-conversations-refresh");
        let (refresh, _) = expect_call(&calls, Call::SandboxesListConversations);
        assert_ne!(third, refresh);
        settle(
            &panel,
            cx,
            third,
            CallEvent::Done(conversation_page(&[("stale", "Stale", false)], None)),
        );
        settle(
            &panel,
            cx,
            refresh,
            CallEvent::Done(conversation_page(
                &[("newest", "Newest conversation", true)],
                None,
            )),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("broker-conversation-primary-newest")
                .is_some()
        );
        assert!(
            cx.debug_bounds("broker-conversation-primary-stale")
                .is_none()
        );
        click(cx, "broker-conversations-close");
        assert!(cx.debug_bounds("broker-conversations-dialog").is_none());
    }

    #[gpui::test]
    fn conversation_dialog_covers_empty_and_error_states(cx: &mut gpui::TestAppContext) {
        let environment = environment(
            true,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, panel, calls, ref mut cx) = panel(cx, environment.clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_supported(&environment, true, cx))
        });
        let token = expect_list(&calls);
        settle(
            &panel,
            cx,
            token,
            CallEvent::Done(list_value_with("review-sandbox", false, 1)),
        );
        draw(cx);
        click(cx, "broker-conversations-primary-resource-1");
        let (empty, _) = expect_call(&calls, Call::SandboxesListConversations);
        settle(
            &panel,
            cx,
            empty,
            CallEvent::Done(conversation_page(&[], None)),
        );
        draw(cx);
        assert!(cx.debug_bounds("broker-conversations-empty").is_some());

        click(cx, "broker-conversations-refresh");
        let (failed, _) = expect_call(&calls, Call::SandboxesListConversations);
        settle(
            &panel,
            cx,
            failed,
            CallEvent::Failed("Broker unavailable".to_owned()),
        );
        draw(cx);
        assert!(cx.debug_bounds("broker-conversations-error").is_some());
    }

    #[gpui::test]
    fn selecting_a_conversation_opens_its_thread(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;

        let environment = environment(
            true,
            PermissionState::granted(crate::permissions::ScopeRequirement::OrchestrationRead),
        );
        let (_view, panel, calls, ref mut cx) = panel(cx, environment.clone());
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event: &BrokerSandboxesEvent, _| {
                sink.borrow_mut().push(event.clone());
            })
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_supported(&environment, true, cx))
        });
        let token = expect_list(&calls);
        settle(
            &panel,
            cx,
            token,
            CallEvent::Done(list_value_with("review-sandbox", false, 1)),
        );
        draw(cx);
        click(cx, "broker-conversations-primary-resource-1");
        let (page, _) = expect_call(&calls, Call::SandboxesListConversations);
        settle(
            &panel,
            cx,
            page,
            CallEvent::Done(conversation_page(
                &[("retained-history", "Retained history", false)],
                None,
            )),
        );
        draw(cx);
        click(cx, "broker-conversation-primary-retained-history");
        assert_eq!(
            events.borrow().as_slice(),
            &[BrokerSandboxesEvent::OpenThread {
                environment: "primary".to_owned(),
                thread_id: "retained-history".to_owned(),
            }]
        );
        assert!(cx.debug_bounds("broker-conversations-dialog").is_none());
    }

    #[gpui::test]
    fn new_conversation_reuses_failed_request_id_and_rotates_after_success(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::RefCell;
        use std::rc::Rc;

        let permission =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                "orchestration:read".to_owned(),
                "orchestration:operate".to_owned(),
                "terminal:operate".to_owned(),
            ]));
        let environment = environment(true, permission);
        let (_view, panel, calls, ref mut cx) = panel(cx, environment.clone());
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event: &BrokerSandboxesEvent, _| {
                sink.borrow_mut().push(event.clone());
            })
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_supported(&environment, true, cx))
        });
        let token = expect_list(&calls);
        let mut list = list_value_with("review-sandbox", true, 1);
        list["resources"][0]["deadlineMs"] = serde_json::json!(u64::MAX);
        settle(&panel, cx, token, CallEvent::Done(list.clone()));
        draw(cx);

        click(cx, "broker-new-conversation-primary-resource-1");
        let (first, payload) = expect_call(&calls, Call::SandboxesStartConversation);
        assert_eq!(payload["id"], "resource-1");
        let request_id = payload["requestId"]
            .as_str()
            .expect("request id")
            .to_owned();
        assert!(!request_id.is_empty());

        settle(
            &panel,
            cx,
            first,
            CallEvent::Failed("Bridge unavailable".to_owned()),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("broker-new-conversation-error-primary-resource-1")
                .is_some()
        );
        let (refresh, _) = expect_call(&calls, Call::SandboxesList);
        settle(&panel, cx, refresh, CallEvent::Done(list));

        click(cx, "broker-new-conversation-primary-resource-1");
        let (retry, retry_payload) = expect_call(&calls, Call::SandboxesStartConversation);
        assert_ne!(first, retry);
        assert_eq!(retry_payload["requestId"], request_id);
        settle(
            &panel,
            cx,
            retry,
            CallEvent::Done(serde_json::json!({
                "threadId": "sandbox-conversation",
                "projectId": "sandbox-control"
            })),
        );
        let _ = expect_call(&calls, Call::SandboxesList);
        assert_eq!(
            events.borrow().as_slice(),
            &[BrokerSandboxesEvent::OpenThread {
                environment: "primary".to_owned(),
                thread_id: "sandbox-conversation".to_owned(),
            }]
        );
        draw(cx);

        click(cx, "broker-new-conversation-primary-resource-1");
        let (_, next_payload) = expect_call(&calls, Call::SandboxesStartConversation);
        assert_ne!(next_payload["requestId"], request_id);
    }
}
