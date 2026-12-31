//! The Scheduled tasks tab's list: `ScheduledTasksSettings.tsx`. Each environment in the scope
//! streams its tasks; a row enables, runs, edits or deletes one, and "New task" opens the editor.

mod editor;

use super::components::{group, section_with_action, switch};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{
    Variant, button, dialog_of, icon_button, menu_item, note, problem, warning,
};
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::ScopeRequirement;
use crate::projects::ThreadTitles;
use crate::settings_labs::{Environment, Scope, resolve};
use crate::settings_scheduled_task_editor::EditorData;
use crate::settings_scheduled_tasks::{
    self as tasks, Badge, CloudLinkState, ProjectsByEnvironment, RunStatus, Task, WebhookDelivery,
    WebhookDeliverySummary, matches_scope,
};
use crate::status::CallEvent;
use crate::usage_data::Zone;
use gpui::{Anchor, EventEmitter, Subscription};
use gpui_component::popover::Popover;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

const PRIMARY: &str = "primary";

enum Load<T> {
    Loading,
    Failed(String),
    Loaded(T),
}

struct Watch {
    token: u64,
    load: Load<Vec<Task>>,
}

struct Deliveries {
    environment: String,
    task_id: String,
    task_title: String,
    list: Option<Vec<WebhookDeliverySummary>>,
    list_loading: bool,
    list_error: Option<String>,
    list_token: Option<u64>,
    selected: Option<String>,
    detail: Option<WebhookDelivery>,
    detail_loading: bool,
    detail_error: Option<String>,
    detail_token: Option<u64>,
}

/// What the panel asks of the settings dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ScheduledTasksEvent {
    OpenThread {
        environment: String,
        thread_id: String,
    },
    OpenSection(Section),
}

impl EventEmitter<ScheduledTasksEvent> for ScheduledTasksPanel {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mutation {
    SetEnabled,
    RunNow,
    Delete,
}

impl Mutation {
    fn verb(self) -> &'static str {
        match self {
            Self::SetEnabled => "update the task",
            Self::RunNow => "run the task",
            Self::Delete => "delete the task",
        }
    }

    fn call(self) -> Call {
        match self {
            Self::SetEnabled => Call::SetScheduledTaskEnabled,
            Self::RunNow => Call::RunScheduledTask,
            Self::Delete => Call::DeleteScheduledTask,
        }
    }
}

enum Pending {
    Watch(String),
    Save,
    Rotate,
    /// A page of the base branch picker's refs.
    Refs {
        query: String,
        append: bool,
    },
    /// The draft's base ref looked up on its own, for the button's remote label.
    BaseLookup {
        name: String,
    },
    /// A star, with the favorites to put back if the server refuses it.
    Favorite(Vec<(String, String)>),
    Mutation {
        environment: String,
        id: String,
        kind: Mutation,
    },
    DeliveriesList {
        environment: String,
        task_id: String,
    },
    DeliveryDetail {
        environment: String,
        task_id: String,
        delivery_id: String,
    },
    CloudLink {
        environment: String,
    },
}

type Key = (String, String);

pub struct ScheduledTasksPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    wide: bool,
    zone: Zone,
    watches: HashMap<String, Watch>,
    pending: HashMap<u64, Pending>,
    busy: HashSet<Key>,
    next_token: u64,
    projects: ProjectsByEnvironment,
    menu: Option<Key>,
    editor: Option<editor::Editor>,
    inputs: editor::Inputs,
    pickers: editor::Pickers,
    data: EditorData,
    confirm: Option<Key>,
    deliveries: Option<Deliveries>,
    cloud_link: Option<CloudLinkState>,
    cloud_link_token: Option<u64>,
    thread_titles: HashMap<String, ThreadTitles>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

impl ScheduledTasksPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![cx.observe(&scope, |this, _, cx| {
            if this
                .deliveries
                .as_ref()
                .is_some_and(|deliveries| !this.can_operate(&deliveries.environment, cx))
            {
                this.close_deliveries(cx);
            } else {
                cx.notify();
            }
        })];
        Self {
            actions,
            scope,
            wide: true,
            zone: Zone::detect(),
            watches: HashMap::new(),
            pending: HashMap::new(),
            busy: HashSet::new(),
            next_token: tasks::TOKEN_BASE,
            projects: ProjectsByEnvironment::new(),
            menu: None,
            editor: None,
            inputs: editor::Inputs::new(window, cx),
            pickers: editor::Pickers::new(window, cx),
            data: EditorData::default(),
            confirm: None,
            deliveries: None,
            cloud_link: None,
            cloud_link_token: None,
            thread_titles: HashMap::new(),
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Starts the streams the scope needs while the tab shows.
    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
        self.watch_scope(cx);
    }

    pub fn set_projects(&mut self, projects: ProjectsByEnvironment, cx: &mut Context<Self>) {
        if self.projects != projects {
            self.projects = projects;
            cx.notify();
        }
    }

    pub fn set_thread_titles(
        &mut self,
        titles: HashMap<String, ThreadTitles>,
        cx: &mut Context<Self>,
    ) {
        if self.thread_titles != titles {
            self.thread_titles = titles;
            cx.notify();
        }
    }

    /// Drops what the streams and mutations answered, as the page opens or the connection restarts.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.watches.clear();
        self.pending.clear();
        self.busy.clear();
        self.menu = None;
        self.editor = None;
        self.pickers.reset();
        self.confirm = None;
        self.deliveries = None;
        self.cloud_link = None;
        self.cloud_link_token = None;
        self.error = None;
        cx.notify();
    }

    /// Closes the editor's select or the editor, then the menu, then the confirmation; returns
    /// whether there was one, so Escape stops there.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.close_editor_layer(cx) {
            return true;
        }
        if self.deliveries.is_some() {
            self.close_deliveries(cx);
            return true;
        }
        if self.menu.take().is_some() || self.confirm.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    fn resolved(&self, cx: &App) -> (Scope, Vec<Environment>, Option<String>) {
        let bar = self.scope.read(cx);
        let scope = resolve(bar.search(), bar.data());
        let environments = tasks::environments_in_scope(&scope, bar.data())
            .into_iter()
            .cloned()
            .collect();
        (scope, environments, bar.search().project.clone())
    }

    fn sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == PRIMARY {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn send(&mut self, environment: &str, call: Call, payload: Value, pending: Pending) -> bool {
        self.send_token(environment, call, payload, pending)
            .is_some()
    }

    fn send_token(
        &mut self,
        environment: &str,
        call: Call,
        payload: Value,
        pending: Pending,
    ) -> Option<u64> {
        let Some(sender) = self.sender(environment) else {
            return None;
        };
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call,
            payload,
        };
        if sender.try_send(action).is_err() {
            return None;
        }
        self.pending.insert(token, pending);
        Some(token)
    }

    fn watch_scope(&mut self, cx: &mut Context<Self>) {
        let (_, environments, _) = self.resolved(cx);
        let mut changed = false;
        for environment in &environments {
            if !environment.connected {
                changed |= self.watches.remove(&environment.id).is_some();
                continue;
            }
            if self.watches.contains_key(&environment.id) {
                continue;
            }
            let token = self.next_token;
            let started = self.send(
                &environment.id,
                Call::WatchScheduledTasks,
                json!({}),
                Pending::Watch(environment.id.clone()),
            );
            if started {
                self.watches.insert(
                    environment.id.clone(),
                    Watch {
                        token,
                        load: Load::Loading,
                    },
                );
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.get(&token) else {
            return;
        };
        if matches!(
            pending,
            Pending::Refs { .. } | Pending::BaseLookup { .. } | Pending::Favorite(_)
        ) {
            self.on_picker_call(token, event, cx);
            return;
        }
        match pending {
            Pending::Refs { .. } | Pending::BaseLookup { .. } | Pending::Favorite(_) => {}
            Pending::Save | Pending::Rotate => {
                let save = matches!(pending, Pending::Save);
                let environment = self.editor.as_ref().map(|e| e.environment.clone());
                match event {
                    CallEvent::Progress(_) => return,
                    CallEvent::Failed(message) => {
                        self.pending.remove(&token);
                        let title = if save {
                            "Could not save the task"
                        } else {
                            "Could not rotate the webhook URL"
                        };
                        self.editor_failed(title, &message);
                    }
                    CallEvent::Done(value) => {
                        self.pending.remove(&token);
                        match (save, environment) {
                            (true, Some(environment)) => self.editor_saved(&environment, &value),
                            (false, _) => self.editor_rotated(&value),
                            _ => {}
                        }
                    }
                }
            }
            Pending::Watch(environment) => {
                let environment = environment.clone();
                match event {
                    CallEvent::Progress(value) => {
                        self.set_load(
                            &environment,
                            token,
                            Load::Loaded(tasks::decode_tasks(&value)),
                        );
                    }
                    CallEvent::Failed(message) => {
                        self.pending.remove(&token);
                        self.set_load(&environment, token, Load::Failed(message));
                    }
                    CallEvent::Done(_) => {
                        self.pending.remove(&token);
                        if !matches!(
                            self.watches.get(&environment).map(|w| &w.load),
                            Some(Load::Loaded(_))
                        ) {
                            self.set_load(
                                &environment,
                                token,
                                Load::Failed("The connection closed.".to_owned()),
                            );
                        }
                    }
                }
            }
            Pending::Mutation {
                environment,
                id,
                kind,
            } => {
                let (environment, id, kind) = (environment.clone(), id.clone(), *kind);
                if matches!(event, CallEvent::Progress(_)) {
                    return;
                }
                self.pending.remove(&token);
                self.busy.remove(&(environment.clone(), id.clone()));
                match event {
                    CallEvent::Failed(message) => {
                        self.error = Some(format!("Could not {}: {message}", kind.verb()));
                    }
                    CallEvent::Done(value) => self.apply(&environment, &id, kind, &value),
                    CallEvent::Progress(_) => {}
                }
            }
            Pending::DeliveriesList {
                environment,
                task_id,
            } => {
                let (environment, task_id) = (environment.clone(), task_id.clone());
                if !self.can_operate(&environment, cx) {
                    self.close_deliveries(cx);
                    return;
                }
                self.pending.remove(&token);
                let Some(deliveries) = self.deliveries.as_mut() else {
                    return;
                };
                if deliveries.environment != environment
                    || deliveries.task_id != task_id
                    || deliveries.list_token != Some(token)
                {
                    return;
                }
                deliveries.list_token = None;
                deliveries.list_loading = false;
                match event {
                    CallEvent::Progress(_) => return,
                    CallEvent::Failed(message) => deliveries.list_error = Some(message),
                    CallEvent::Done(value) => match tasks::decode_deliveries(&value) {
                        Some(list) => {
                            deliveries.list = Some(list);
                            deliveries.list_error = None;
                        }
                        None => {
                            deliveries.list_error =
                                Some("Could not load webhook deliveries.".to_owned())
                        }
                    },
                }
            }
            Pending::DeliveryDetail {
                environment,
                task_id,
                delivery_id,
            } => {
                let (environment, task_id, delivery_id) =
                    (environment.clone(), task_id.clone(), delivery_id.clone());
                if !self.can_operate(&environment, cx) {
                    self.close_deliveries(cx);
                    return;
                }
                self.pending.remove(&token);
                let Some(deliveries) = self.deliveries.as_mut() else {
                    return;
                };
                if deliveries.environment != environment
                    || deliveries.task_id != task_id
                    || deliveries.selected.as_deref() != Some(delivery_id.as_str())
                    || deliveries.detail_token != Some(token)
                {
                    return;
                }
                deliveries.detail_token = None;
                deliveries.detail_loading = false;
                match event {
                    CallEvent::Progress(_) => return,
                    CallEvent::Failed(message) => deliveries.detail_error = Some(message),
                    CallEvent::Done(value) => match tasks::decode_delivery(&value) {
                        Some(detail) => {
                            deliveries.detail = Some(detail);
                            deliveries.detail_error = None;
                        }
                        None => {
                            deliveries.detail_error =
                                Some("Could not load webhook delivery.".to_owned())
                        }
                    },
                }
            }
            Pending::CloudLink { environment } => {
                let environment = environment.clone();
                self.pending.remove(&token);
                if self.cloud_link_token != Some(token)
                    || !self
                        .editor
                        .as_ref()
                        .is_some_and(|editor| editor.environment == environment)
                {
                    return;
                }
                self.cloud_link_token = None;
                match event {
                    CallEvent::Progress(_) => return,
                    CallEvent::Failed(_) => self.cloud_link = None,
                    CallEvent::Done(value) => self.cloud_link = tasks::decode_cloud_link(&value),
                }
            }
        }
        cx.notify();
    }

    fn set_load(&mut self, environment: &str, token: u64, load: Load<Vec<Task>>) {
        if let Some(watch) = self.watches.get_mut(environment)
            && watch.token == token
        {
            watch.load = load;
        }
    }

    fn can_operate(&self, environment: &str, cx: &App) -> bool {
        self.resolved(cx)
            .1
            .iter()
            .find(|candidate| candidate.id == environment)
            .is_some_and(|candidate| {
                candidate.connected
                    && candidate
                        .permission
                        .grants(ScopeRequirement::OrchestrationOperate)
            })
    }

    /// Opens the delivery log for a webhook task. The server requires operate scope for it.
    fn open_deliveries(
        &mut self,
        environment: &str,
        task_id: &str,
        task_title: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.can_operate(environment, cx) {
            return;
        }
        self.menu = None;
        self.editor = None;
        self.pickers.reset();
        self.deliveries = Some(Deliveries {
            environment: environment.to_owned(),
            task_id: task_id.to_owned(),
            task_title: task_title.to_owned(),
            list: None,
            list_loading: true,
            list_error: None,
            list_token: None,
            selected: None,
            detail: None,
            detail_loading: false,
            detail_error: None,
            detail_token: None,
        });
        self.request_deliveries(cx);
    }

    fn request_deliveries(&mut self, cx: &mut Context<Self>) {
        let Some((environment, task_id)) = self
            .deliveries
            .as_ref()
            .map(|deliveries| (deliveries.environment.clone(), deliveries.task_id.clone()))
        else {
            return;
        };
        if !self.can_operate(&environment, cx) {
            self.close_deliveries(cx);
            return;
        }
        if let Some(token) = self
            .deliveries
            .as_ref()
            .and_then(|deliveries| deliveries.list_token)
        {
            self.pending.remove(&token);
        }
        let token = self.send_token(
            &environment,
            Call::ListScheduledTaskWebhookDeliveries,
            json!({ "id": task_id, "acceptAnyOutcome": true }),
            Pending::DeliveriesList {
                environment: environment.clone(),
                task_id: task_id.clone(),
            },
        );
        if let Some(deliveries) = self.deliveries.as_mut() {
            deliveries.list_loading = true;
            deliveries.list_error = None;
            deliveries.list_token = token;
            if token.is_none() {
                deliveries.list_loading = false;
                deliveries.list_error = Some(tr("The environment is not connected."));
            }
        }
        cx.notify();
    }

    fn select_delivery(&mut self, delivery_id: String, cx: &mut Context<Self>) {
        let Some(deliveries) = self.deliveries.as_ref() else {
            return;
        };
        if deliveries.selected.as_deref() == Some(delivery_id.as_str()) {
            return;
        }
        let (environment, task_id) = (deliveries.environment.clone(), deliveries.task_id.clone());
        if !self.can_operate(&environment, cx) {
            self.close_deliveries(cx);
            return;
        }
        if let Some(token) = deliveries.detail_token {
            self.pending.remove(&token);
        }
        let token = self.send_token(
            &environment,
            Call::GetScheduledTaskWebhookDelivery,
            json!({
                "id": task_id,
                "deliveryId": delivery_id,
                "acceptAnyOutcome": true,
            }),
            Pending::DeliveryDetail {
                environment: environment.clone(),
                task_id,
                delivery_id: delivery_id.clone(),
            },
        );
        if let Some(deliveries) = self.deliveries.as_mut() {
            deliveries.selected = Some(delivery_id);
            deliveries.detail = None;
            deliveries.detail_loading = true;
            deliveries.detail_error = None;
            deliveries.detail_token = token;
            if token.is_none() {
                deliveries.detail_loading = false;
                deliveries.detail_error = Some(tr("The environment is not connected."));
            }
        }
        cx.notify();
    }

    fn back_to_deliveries(&mut self, cx: &mut Context<Self>) {
        let Some(deliveries) = self.deliveries.as_mut() else {
            return;
        };
        if let Some(token) = deliveries.detail_token.take() {
            self.pending.remove(&token);
        }
        deliveries.selected = None;
        deliveries.detail = None;
        deliveries.detail_loading = false;
        deliveries.detail_error = None;
        cx.notify();
    }

    fn close_deliveries(&mut self, cx: &mut Context<Self>) {
        let Some(deliveries) = self.deliveries.take() else {
            return;
        };
        if let Some(token) = deliveries.list_token {
            self.pending.remove(&token);
        }
        if let Some(token) = deliveries.detail_token {
            self.pending.remove(&token);
        }
        cx.notify();
    }

    /// Reads the primary environment's cloud link state for the editor's delivery mode note.
    fn request_cloud_link(&mut self, environment: &str, cx: &mut Context<Self>) {
        if let Some(token) = self.cloud_link_token.take() {
            self.pending.remove(&token);
        }
        self.cloud_link = None;
        if environment != PRIMARY {
            return;
        }
        let allowed = self
            .resolved(cx)
            .1
            .iter()
            .find(|candidate| candidate.id == environment)
            .is_some_and(|candidate| candidate.permission.grants(ScopeRequirement::RelayRead));
        if !allowed {
            return;
        }
        self.cloud_link_token = self.send_token(
            environment,
            Call::CloudLinkState,
            json!({}),
            Pending::CloudLink {
                environment: environment.to_owned(),
            },
        );
        cx.notify();
    }

    /// Shows a mutation's outcome at once; the stream confirms it.
    fn apply(&mut self, environment: &str, id: &str, kind: Mutation, value: &Value) {
        let Some(Watch {
            load: Load::Loaded(list),
            ..
        }) = self.watches.get_mut(environment)
        else {
            return;
        };
        match kind {
            Mutation::Delete => list.retain(|task| task.id != id),
            Mutation::SetEnabled | Mutation::RunNow => {
                let updated = value.get("task").and_then(tasks::decode_task);
                if let (Some(updated), Some(slot)) =
                    (updated, list.iter_mut().find(|task| task.id == id))
                {
                    *slot = updated;
                }
            }
        }
    }

    fn mutate(
        &mut self,
        environment: &str,
        id: &str,
        kind: Mutation,
        payload: Value,
        cx: &mut Context<Self>,
    ) {
        let key = (environment.to_owned(), id.to_owned());
        if self.busy.contains(&key) {
            return;
        }
        self.error = None;
        let pending = Pending::Mutation {
            environment: environment.to_owned(),
            id: id.to_owned(),
            kind,
        };
        if self.send(environment, kind.call(), payload, pending) {
            self.busy.insert(key);
        } else {
            self.error = Some(format!(
                "Could not {}: the environment is not connected.",
                kind.verb()
            ));
        }
        cx.notify();
    }

    fn toggle(&mut self, environment: &str, task: &Task, cx: &mut Context<Self>) {
        let payload = json!({ "id": task.id, "enabled": !task.enabled });
        self.mutate(environment, &task.id, Mutation::SetEnabled, payload, cx);
    }

    fn run_now(&mut self, environment: &str, id: &str, cx: &mut Context<Self>) {
        self.mutate(environment, id, Mutation::RunNow, json!({ "id": id }), cx);
    }

    fn delete(&mut self, environment: &str, id: &str, cx: &mut Context<Self>) {
        self.confirm = None;
        self.mutate(environment, id, Mutation::Delete, json!({ "id": id }), cx);
    }

    fn message_row(title: String, description: Option<String>, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        v_flex()
            .px_4()
            .py_3()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .children(description.map(|text| note(text, cx).max_w(px(672.)).line_height(px(18.))))
            .into_any_element()
    }

    fn line_row(text: String, destructive: bool, cx: &App) -> AnyElement {
        let line = if destructive {
            problem(text, cx)
        } else {
            note(text, cx)
        };
        div().px_4().py_2().child(line).into_any_element()
    }

    fn environment_header(environment: &Environment, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let (dot, status) = if environment.connected {
            (gpui::rgb(0x22c55e).into(), "Connected")
        } else {
            (theme.muted_foreground.opacity(0.5), "Offline")
        };
        let subtitle = if environment.id == PRIMARY {
            tr("This machine")
        } else {
            environment.address.clone()
        };
        h_flex()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .bg(theme.muted.opacity(0.3))
            .child(
                Icon::new(crate::ui::machine_icon(environment.machine))
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .gap_2()
                    .items_baseline()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(environment.label.clone()),
                    )
                    .child(div().truncate().child(note(subtitle, cx))),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .child(div().size(px(6.)).rounded_full().bg(dot))
                    .child(note(status, cx)),
            )
            .into_any_element()
    }

    fn badge(status: RunStatus, kind: Badge, cx: &App) -> AnyElement {
        Self::badge_label(status.label().to_owned(), kind, cx)
    }

    fn badge_label(label: String, kind: Badge, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let color = match kind {
            Badge::Error => theme.destructive,
            Badge::Success => gpui::rgb(if theme.dark { 0x4ade80 } else { 0x15803d }).into(),
            Badge::Info => gpui::rgb(if theme.dark { 0x60a5fa } else { 0x1d4ed8 }).into(),
            Badge::Warning => warning(&theme),
            Badge::Outline => theme.muted_foreground,
        };
        div()
            .flex_shrink_0()
            .px(px(6.))
            .h(px(18.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .border_1()
            .border_color(if kind == Badge::Outline {
                theme.border
            } else {
                color.opacity(0.4)
            })
            .bg(if kind == Badge::Outline {
                gpui::transparent_black()
            } else {
                color.opacity(0.1)
            })
            .text_size(px(11.))
            .text_color(color)
            .child(label)
            .into_any_element()
    }

    fn delivery_badge(delivery: &WebhookDeliverySummary, cx: &App) -> AnyElement {
        Self::badge_label(
            tasks::delivery_label(delivery),
            tasks::delivery_badge(delivery),
            cx,
        )
    }

    fn task_row(
        &self,
        environment: &str,
        can_operate: bool,
        task: &Task,
        index: usize,
        now: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let key: Key = (environment.to_owned(), task.id.clone());
        let busy = self.busy.contains(&key);
        let view = cx.entity();
        let badge = tasks::badge(task.last_run_status)
            .map(|kind| Self::badge(task.last_run_status, kind, cx));
        let thread_link = task
            .thread_id
            .as_ref()
            .filter(|_| tasks::shows_thread_link(task))
            .map(|thread_id| {
                let title = self
                    .thread_titles
                    .get(environment)
                    .and_then(|titles| titles.get(thread_id))
                    .map(|title| title.trim())
                    .filter(|title| !title.is_empty())
                    .unwrap_or("Open thread")
                    .to_owned();
                let (view, environment, thread_id) =
                    (view.clone(), environment.to_owned(), thread_id.clone());
                div()
                    .id(("scheduled-task-thread-link", index))
                    .debug_selector(move || format!("scheduled-task-thread-link-{index}"))
                    .cursor_pointer()
                    .underline()
                    .text_xs()
                    .text_color(theme.foreground)
                    .child(title)
                    .on_click(move |_, _, cx| {
                        view.update(cx, |_, cx| {
                            cx.emit(ScheduledTasksEvent::OpenThread {
                                environment: environment.clone(),
                                thread_id: thread_id.clone(),
                            });
                        })
                    })
                    .into_any_element()
            });
        let text =
            v_flex()
                .min_w_0()
                .flex_1()
                .gap_1()
                .child(
                    div()
                        .min_h(px(20.))
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(task.title.clone()),
                )
                .when(!task.prompt.is_empty(), |column| {
                    column.child(
                        div()
                            .max_w(px(672.))
                            .line_clamp(2)
                            .text_xs()
                            .line_height(px(18.))
                            .text_color(theme.muted_foreground)
                            .child(task.prompt.clone()),
                    )
                })
                .child(
                    div()
                        .max_w(px(672.))
                        .text_xs()
                        .line_height(px(18.))
                        .text_color(theme.muted_foreground)
                        .child(tasks::summary_line(task, now, &self.zone)),
                )
                .when(
                    badge.is_some() || task.last_run_error.is_some() || thread_link.is_some(),
                    |column| {
                        column.child(
                            h_flex()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .children(badge)
                                .children(thread_link)
                                .children(task.last_run_error.clone().map(|error| {
                                    div().min_w_0().truncate().child(problem(error, cx))
                                })),
                        )
                    },
                );
        let toggle = {
            let (view, environment, toggled) = (view.clone(), environment.to_owned(), task.clone());
            let on_toggle = Rc::new(move |_: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| this.toggle(&environment, &toggled, cx))
            });
            div()
                .when(busy, |control| control.opacity(0.64))
                .child(switch(
                    ("scheduled-task-enabled", index),
                    task.enabled,
                    on_toggle,
                    window,
                    cx,
                ))
        };
        let more = icon_button(
            ("scheduled-task-more", index),
            Variant::GhostMuted,
            !busy,
            cx,
        )
        .debug_selector(move || format!("scheduled-task-more-{index}"))
        .child(
            Icon::new(Icons::Ellipsis)
                .size(px(16.))
                .rotate(gpui::radians(std::f32::consts::FRAC_PI_2)),
        );
        let menu = {
            let opened = view.clone();
            let (open_key, change_key) = (key.clone(), key.clone());
            let (environment, id, title, webhook) = (
                environment.to_owned(),
                task.id.clone(),
                task.title.clone(),
                task.is_webhook(),
            );
            let editable = !matches!(task.schedule, tasks::Schedule::Unknown(_));
            Popover::new(("scheduled-task-menu", index))
                .anchor(Anchor::TopRight)
                .offset(px(4.))
                .open(self.menu.as_ref() == Some(&open_key) && !busy)
                .p_0()
                .appearance(false)
                .on_open_change(move |next, _, cx| {
                    let key = change_key.clone();
                    opened.update(cx, |this, cx| {
                        this.menu = next.then_some(key);
                        cx.notify();
                    })
                })
                .trigger(PopTrigger::new(more))
                .content(move |_, _, cx| {
                    let mut menu = popup_shell(cx).min_w(px(160.)).p_1();
                    if editable {
                        let (view, environment, id) =
                            (view.clone(), environment.clone(), id.clone());
                        menu = menu.child(
                            menu_item(("scheduled-task-edit", index), "Edit", false, cx).on_click(
                                move |_, window, cx| {
                                    view.update(cx, |this, cx| {
                                        this.menu = None;
                                        this.open_edit(&environment, &id, window, cx)
                                    })
                                },
                            ),
                        );
                    }
                    if webhook && can_operate {
                        let (view, environment, id, title) =
                            (view.clone(), environment.clone(), id.clone(), title.clone());
                        menu = menu.child(
                            menu_item(
                                ("scheduled-task-deliveries", index),
                                "Deliveries",
                                false,
                                cx,
                            )
                            .debug_selector(move || format!("scheduled-task-deliveries-{index}"))
                            .on_click(move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.open_deliveries(&environment, &id, &title, cx)
                                })
                            }),
                        );
                    } else if !webhook {
                        let (view, environment, id) =
                            (view.clone(), environment.clone(), id.clone());
                        menu = menu.child(
                            menu_item(("scheduled-task-run", index), "Run now", false, cx)
                                .on_click(move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.menu = None;
                                        this.run_now(&environment, &id, cx)
                                    })
                                }),
                        );
                    }
                    let (view, key) = (view.clone(), (environment.clone(), id.clone()));
                    menu.child(
                        menu_item(("scheduled-task-delete", index), "Delete", true, cx).on_click(
                            move |_, _, cx| {
                                let key = key.clone();
                                view.update(cx, |this, cx| {
                                    this.menu = None;
                                    this.confirm = Some(key);
                                    cx.notify();
                                })
                            },
                        ),
                    )
                    .into_any_element()
                })
        };
        let controls = h_flex()
            .flex_shrink_0()
            .gap_2()
            .items_center()
            .child(toggle)
            .child(menu);
        let inner = if self.wide {
            h_flex()
                .items_start()
                .gap(px(32.))
                .child(text)
                .child(controls)
        } else {
            h_flex().items_start().gap_3().child(text).child(controls)
        };
        div().px_4().py_3().child(inner).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn environment_rows(
        &self,
        environment: &Environment,
        scope: &Scope,
        project: Option<&str>,
        multiple: bool,
        index: &mut usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let label = environment.label.clone();
        let mut rows = Vec::new();
        if multiple {
            rows.push(Self::environment_header(environment, cx));
        }
        let message = |text: String, destructive: bool, cx: &App| {
            if multiple {
                Self::line_row(text, destructive, cx)
            } else {
                Self::message_row(text, None, cx)
            }
        };
        if !environment.connected {
            if multiple {
                rows.push(message(
                    format!("Not connected: {label} (Offline)"),
                    false,
                    cx,
                ));
            } else {
                rows.push(Self::message_row(
                    tr("Environment disconnected"),
                    Some(format!("Reconnect {label} to view its scheduled tasks.")),
                    cx,
                ));
            }
            return rows;
        }
        match self.watches.get(&environment.id).map(|watch| &watch.load) {
            None | Some(Load::Loading) => {
                rows.push(message(
                    format!("Loading scheduled tasks on {label}"),
                    false,
                    cx,
                ));
            }
            Some(Load::Failed(error)) => {
                rows.push(message(
                    format!("Could not load scheduled tasks: {error}"),
                    true,
                    cx,
                ));
            }
            Some(Load::Loaded(list)) => {
                let now = now_ms();
                let shown: Vec<&Task> = list
                    .iter()
                    .filter(|task| {
                        matches_scope(scope, project, &environment.id, task, &self.projects)
                    })
                    .collect();
                if shown.is_empty() {
                    rows.push(if multiple {
                        message(format!("No tasks on {label}"), false, cx)
                    } else if list.is_empty() {
                        Self::message_row(tr("No scheduled tasks"), None, cx)
                    } else {
                        Self::message_row(
                            tr("No tasks match this environment and project selection."),
                            None,
                            cx,
                        )
                    });
                }
                let can_operate = environment
                    .permission
                    .grants(ScopeRequirement::OrchestrationOperate);
                for task in shown {
                    *index += 1;
                    rows.push(self.task_row(
                        &environment.id,
                        can_operate,
                        task,
                        *index,
                        now,
                        window,
                        cx,
                    ));
                }
            }
        }
        rows
    }

    fn delivery_block(title: String, body: String, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .max_h(px(256.))
                    .rounded(px(6.))
                    .bg(theme.muted)
                    .p_2()
                    .text_xs()
                    .line_height(px(18.))
                    .font_family("monospace")
                    .child(body),
            )
            .into_any_element()
    }

    fn delivery_detail(delivery: &WebhookDelivery, now: i64, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let summary = &delivery.summary;
        let mut column = v_flex().gap_4();
        column = column.child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .text_sm()
                .child(Self::delivery_badge(summary, cx))
                .child(format!(
                    "{} \u{b7} {}",
                    summary.method,
                    tasks::relative_label(Some(&summary.received_at), now)
                ))
                .when(summary.signature_verified, |row| {
                    row.child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(tr("Signature verified")),
                    )
                }),
        );
        if let Some(error) = &summary.error {
            column = column.child(div().text_sm().child(if summary.outcome == "filtered" {
                note(error.clone(), cx)
            } else {
                problem(error.clone(), cx)
            }));
        }
        let (prompt_title, missing_prompt) = if summary.pending_window {
            (
                "Scheduled run",
                "Run scheduled when the window closes; no run started yet.",
            )
        } else {
            (
                "Prompt sent to the agent",
                "No run was started for this request.",
            )
        };
        column = column.child(Self::delivery_block(
            prompt_title.to_owned(),
            delivery
                .rendered_prompt
                .clone()
                .unwrap_or_else(|| missing_prompt.to_owned()),
            cx,
        ));
        if !summary.missing_fields.is_empty() {
            column = column.child(note(
                format!("Empty placeholders: {}", summary.missing_fields.join(", ")),
                cx,
            ));
        }
        let headers = delivery
            .headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect::<Vec<_>>()
            .join("\n");
        column = column.child(Self::delivery_block("Headers".to_owned(), headers, cx));
        if !delivery.query.is_empty() {
            column = column.child(Self::delivery_block(
                "Query".to_owned(),
                delivery.query.clone(),
                cx,
            ));
        }
        column = column.child(Self::delivery_block(
            if delivery.body_truncated {
                "Body (truncated)".to_owned()
            } else {
                "Body".to_owned()
            },
            if delivery.body.is_empty() {
                "(empty)".to_owned()
            } else {
                delivery.body.clone()
            },
            cx,
        ));
        column.into_any_element()
    }

    fn deliveries_body(
        &self,
        deliveries: &Deliveries,
        view: &Entity<Self>,
        now: i64,
        cx: &App,
    ) -> Vec<AnyElement> {
        let mut body = Vec::new();
        let error = if deliveries.selected.is_some() {
            deliveries.detail_error.clone()
        } else {
            deliveries.list_error.clone()
        };
        if let Some(error) = error {
            body.push(problem(error, cx).into_any_element());
        }
        if deliveries.selected.is_some() {
            if let Some(delivery) = &deliveries.detail {
                body.push(Self::delivery_detail(delivery, now, cx));
            } else if deliveries.detail_loading {
                body.push(
                    div()
                        .text_sm()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(tr("Loading delivery\u{2026}"))
                        .into_any_element(),
                );
            }
            return body;
        }
        match &deliveries.list {
            Some(list) if !list.is_empty() => {
                let theme = Tokens::of(cx);
                for (index, delivery) in list.iter().enumerate() {
                    let id = delivery.id.clone();
                    let view = view.clone();
                    let missing = delivery.missing_fields.len();
                    let filtered_error = (delivery.outcome == "filtered")
                        .then(|| delivery.error.clone())
                        .flatten();
                    body.push(
                        div()
                            .id(("scheduled-delivery-row", index))
                            .debug_selector(move || format!("scheduled-delivery-row-{index}"))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .py_2()
                            .border_b_1()
                            .border_color(theme.border)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.accent.opacity(0.4)))
                            .child(Self::delivery_badge(delivery, cx))
                            .child(div().text_sm().child(delivery.method.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tasks::relative_label(Some(&delivery.received_at), now)),
                            )
                            .children(filtered_error.map(|error| {
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(error)
                            }))
                            .when(missing > 0, |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(tasks::missing_fields_label(missing)),
                                )
                            })
                            .on_click(move |_, _, cx| {
                                let id = id.clone();
                                view.update(cx, |this, cx| this.select_delivery(id, cx))
                            })
                            .into_any_element(),
                    );
                }
            }
            Some(_) => body.push(
                div()
                    .text_sm()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(tr("No requests yet."))
                    .into_any_element(),
            ),
            None if deliveries.list_loading => body.push(
                div()
                    .text_sm()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(tr("Loading deliveries\u{2026}"))
                    .into_any_element(),
            ),
            None => {}
        }
        body
    }

    fn deliveries_overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let deliveries = self.deliveries.as_ref()?;
        let view = cx.entity();
        let now = now_ms();
        let body = self.deliveries_body(deliveries, &view, now, cx);
        let (back, refresh, done, dismiss) =
            (view.clone(), view.clone(), view.clone(), view.clone());
        let mut footer = Vec::new();
        if deliveries.selected.is_some() {
            footer.push(
                button("scheduled-deliveries-back", Variant::Outline, true, cx)
                    .child(tr("Back"))
                    .debug_selector(|| "scheduled-deliveries-back".to_owned())
                    .on_click(move |_, _, cx| {
                        back.update(cx, |this, cx| this.back_to_deliveries(cx))
                    })
                    .into_any_element(),
            );
        } else {
            footer.push(
                button(
                    "scheduled-deliveries-refresh",
                    Variant::Outline,
                    !deliveries.list_loading,
                    cx,
                )
                .child(tr("Refresh"))
                .debug_selector(|| "scheduled-deliveries-refresh".to_owned())
                .on_click(move |_, _, cx| {
                    refresh.update(cx, |this, cx| this.request_deliveries(cx))
                })
                .into_any_element(),
            );
        }
        footer.push(
            button("scheduled-deliveries-done", Variant::Primary, true, cx)
                .child(tr("Done"))
                .debug_selector(|| "scheduled-deliveries-done".to_owned())
                .on_click(move |_, _, cx| done.update(cx, |this, cx| this.close_deliveries(cx)))
                .into_any_element(),
        );
        Some(dialog_of(
            "scheduled-task-deliveries",
            672.,
            format!("Deliveries \u{b7} {}", deliveries.task_title),
            tr("Recent requests to this task's webhook URL."),
            body,
            footer,
            move |_, cx| dismiss.update(cx, |this, cx| this.close_deliveries(cx)),
            cx,
        ))
    }

    fn confirm_view(
        &self,
        view: &Entity<Self>,
        key: &Key,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let Some(Watch {
            load: Load::Loaded(list),
            ..
        }) = self.watches.get(&key.0)
        else {
            return None;
        };
        let task = list.iter().find(|task| task.id == key.1)?;
        let (environment, id) = key.clone();
        let (confirm, dismiss) = (view.clone(), view.clone());
        Some(confirm_dialog(
            ConfirmSpec::from_message(
                "scheduled-task-delete",
                &format!("Delete \"{}\"?\nThis cannot be undone.", task.title),
            )
            .destructive(),
            move |_, cx| {
                let (environment, id) = (environment.clone(), id.clone());
                confirm.update(cx, |this, cx| this.delete(&environment, &id, cx))
            },
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.confirm = None;
                    cx.notify();
                })
            },
            window,
            cx,
        ))
    }

    /// The editor, else the delete confirmation, over a backdrop.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(editor) = self.editor_overlay(window, cx) {
            return Some(editor);
        }
        if let Some(deliveries) = self.deliveries_overlay(window, cx) {
            return Some(deliveries);
        }
        let key = self.confirm.clone()?;
        let view = cx.entity();
        let element = self.confirm_view(&view, &key, window, cx);
        if element.is_none() {
            self.confirm = None;
        }
        element
    }
}

impl Render for ScheduledTasksPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (scope, environments, project) = self.resolved(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(error) = self.error.clone() {
            rows.push(Self::line_row(error, true, cx));
        }
        if let Scope::Unavailable(message) = &scope {
            rows.push(Self::message_row((*message).to_owned(), None, cx));
        } else if environments.is_empty() {
            rows.push(Self::message_row(
                tr("No environments available"),
                Some(tr("Connect an environment to manage scheduled tasks.")),
                cx,
            ));
        } else {
            let multiple = environments.len() > 1;
            let mut index = 0;
            for environment in &environments {
                rows.extend(self.environment_rows(
                    environment,
                    &scope,
                    project.as_deref(),
                    multiple,
                    &mut index,
                    window,
                    cx,
                ));
            }
        }
        let view = cx.entity();
        let add = button(
            "scheduled-task-new",
            Variant::Outline,
            self.can_create(cx),
            cx,
        )
        .child(tr("New task"))
        .on_click(move |_, window, cx| view.update(cx, |this, cx| this.open_new(window, cx)))
        .into_any_element();
        section_with_action(tr("Scheduled tasks"), Some(add), group(rows, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{self, environment, expect_call};
    use super::*;
    use crate::permissions::{PermissionState, SessionGrants};
    use crate::settings_labs::ScopeData;
    use gpui::Entity;
    use serde_json::json;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::sync::Arc;

    struct Host(Entity<ScheduledTasksPanel>);

    impl gpui::Render for Host {
        fn render(
            &mut self,
            window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let overlay = self.0.update(cx, |panel, cx| panel.overlay(window, cx));
            gpui::div()
                .relative()
                .size_full()
                .child(self.0.clone())
                .children(overlay)
        }
    }

    fn fixture(name: &str) -> Value {
        let text = match name {
            "tasks" => include_str!("../../../tests/fixtures/scheduled-tasks-webhook.json"),
            "deliveries" => {
                include_str!("../../../tests/fixtures/scheduled-task-deliveries.json")
            }
            "detail" => {
                include_str!("../../../tests/fixtures/scheduled-task-delivery-detail.json")
            }
            "cloud" => include_str!("../../../tests/fixtures/cloud-link-state.json"),
            _ => panic!("unknown fixture {name}"),
        };
        serde_json::from_str(text).expect("fixture decodes")
    }

    fn grants(permissions: &[&str]) -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            permissions
                .iter()
                .map(|permission| (*permission).to_owned())
                .collect(),
        ))
    }

    fn panel(
        cx: &mut gpui::TestAppContext,
        permissions: &[&str],
    ) -> (
        Entity<ScheduledTasksPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| ScopeBar::new(window, cx));
            Host(cx.new(|cx| ScheduledTasksPanel::new(actions.clone(), scope, window, cx)))
        });
        let panel = cx.update(|_, cx| host.read(cx).0.clone());
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        scope.update(&mut cx, |scope, cx| {
            scope.set_data(
                ScopeData {
                    ready: true,
                    environments: vec![environment("primary", "Primary", grants(permissions))],
                    projects: Vec::new(),
                },
                cx,
            );
        });
        panel.update(&mut cx, |panel, cx| panel.set_wide(true, cx));
        (panel, calls, cx)
    }

    fn load_tasks(
        panel: &Entity<ScheduledTasksPanel>,
        calls: &async_channel::Receiver<Action>,
        cx: &mut gpui::VisualTestContext,
    ) {
        let (token, payload) = expect_call(calls, Call::WatchScheduledTasks);
        assert_eq!(payload, json!({}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Progress(fixture("tasks")), cx);
            });
        });
        test_support::draw(cx);
    }

    fn open_deliveries(
        _panel: &Entity<ScheduledTasksPanel>,
        calls: &async_channel::Receiver<Action>,
        cx: &mut gpui::VisualTestContext,
    ) -> u64 {
        test_support::click(cx, "scheduled-task-more-1");
        test_support::click(cx, "scheduled-task-deliveries-1");
        let (token, payload) = expect_call(calls, Call::ListScheduledTaskWebhookDeliveries);
        assert_eq!(
            payload,
            json!({ "id": "task-hook", "acceptAnyOutcome": true })
        );
        token
    }

    fn events(
        panel: &Entity<ScheduledTasksPanel>,
        cx: &mut gpui::VisualTestContext,
    ) -> Rc<RefCell<Vec<ScheduledTasksEvent>>> {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let captured = seen.clone();
        cx.update(|_, cx| {
            cx.subscribe(panel, move |_, event: &ScheduledTasksEvent, _| {
                captured.borrow_mut().push(event.clone());
            })
            .detach();
        });
        seen
    }

    #[gpui::test]
    fn rows_link_only_bound_non_new_threads(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            panel(cx, &["orchestration:read", "orchestration:operate"]);
        load_tasks(&panel, &calls, cx);
        let titles = Arc::new(HashMap::from([(
            "thread-7".to_owned(),
            "Deploy thread".to_owned(),
        )]));
        panel.update(cx, |panel, cx| {
            panel.set_thread_titles(HashMap::from([("primary".to_owned(), titles)]), cx);
        });
        test_support::draw(cx);
        assert!(cx.debug_bounds("scheduled-task-thread-link-1").is_some());
        assert!(cx.debug_bounds("scheduled-task-thread-link-2").is_none());

        let seen = events(&panel, cx);
        test_support::click(cx, "scheduled-task-thread-link-1");
        assert_eq!(
            seen.borrow().as_slice(),
            [ScheduledTasksEvent::OpenThread {
                environment: "primary".to_owned(),
                thread_id: "thread-7".to_owned(),
            }]
        );
    }

    #[gpui::test]
    fn a_linked_tasks_bound_thread_link_opens_on_its_environment(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            panel(cx, &["orchestration:read", "orchestration:operate"]);
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-task-panel", Some(linked_actions));
        test_support::draw(cx);
        while calls.try_recv().is_ok() {}
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        scope.update(cx, |scope, cx| {
            scope.set_data(
                ScopeData {
                    ready: true,
                    environments: vec![environment(
                        "linked-task-panel",
                        "Linked",
                        grants(&["orchestration:read", "orchestration:operate"]),
                    )],
                    projects: Vec::new(),
                },
                cx,
            );
        });
        panel.update(cx, |panel, cx| panel.set_wide(true, cx));
        test_support::draw(cx);
        let (token, payload) = expect_call(&linked_calls, Call::WatchScheduledTasks);
        assert_eq!(payload, json!({}));
        panel.update(cx, |panel, cx| {
            panel.on_call(token, CallEvent::Progress(fixture("tasks")), cx)
        });
        let titles = Arc::new(HashMap::from([(
            "thread-7".to_owned(),
            "Linked deploy".to_owned(),
        )]));
        panel.update(cx, |panel, cx| {
            panel.set_thread_titles(
                HashMap::from([("linked-task-panel".to_owned(), titles)]),
                cx,
            );
        });
        test_support::draw(cx);
        let seen = events(&panel, cx);

        test_support::click(cx, "scheduled-task-thread-link-1");

        assert_eq!(
            seen.borrow().as_slice(),
            [ScheduledTasksEvent::OpenThread {
                environment: "linked-task-panel".to_owned(),
                thread_id: "thread-7".to_owned(),
            }]
        );
        crate::environments::set_sender_for_test("linked-task-panel", None);
    }

    #[gpui::test]
    fn deliveries_list_detail_back_refresh_and_done(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            panel(cx, &["orchestration:read", "orchestration:operate"]);
        load_tasks(&panel, &calls, cx);
        let list_token = open_deliveries(&panel, &calls, cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(list_token, CallEvent::Done(fixture("deliveries")), cx);
            });
        });
        test_support::draw(cx);
        assert!(cx.debug_bounds("scheduled-delivery-row-0").is_some());
        assert!(cx.debug_bounds("scheduled-delivery-row-1").is_some());

        test_support::click(cx, "scheduled-delivery-row-0");
        let (detail_token, payload) = expect_call(&calls, Call::GetScheduledTaskWebhookDelivery);
        assert_eq!(
            payload,
            json!({
                "id": "task-hook",
                "deliveryId": "delivery-1",
                "acceptAnyOutcome": true
            })
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(detail_token, CallEvent::Done(fixture("detail")), cx);
            });
        });
        test_support::draw(cx);
        let detail = cx.update(|_, cx| {
            panel
                .read(cx)
                .deliveries
                .as_ref()
                .and_then(|deliveries| deliveries.detail.clone())
                .expect("detail loaded")
        });
        assert_eq!(detail.headers["x-api-key"], "[REDACTED]");
        assert_eq!(detail.query, "token=%5BREDACTED%5D");
        assert_eq!(detail.body, "{\"hello\":\"world\"}");
        assert_eq!(
            detail.rendered_prompt.as_deref(),
            Some("Handle {\"hello\":\"world\"}")
        );

        test_support::click(cx, "scheduled-deliveries-back");
        let selected = cx.update(|_, cx| {
            panel
                .read(cx)
                .deliveries
                .as_ref()
                .and_then(|deliveries| deliveries.selected.clone())
        });
        assert_eq!(selected, None);

        test_support::click(cx, "scheduled-deliveries-refresh");
        let (_, payload) = expect_call(&calls, Call::ListScheduledTaskWebhookDeliveries);
        assert_eq!(
            payload,
            json!({ "id": "task-hook", "acceptAnyOutcome": true })
        );
        test_support::click(cx, "scheduled-deliveries-done");
        assert!(cx.update(|_, cx| panel.read(cx).deliveries.is_none()));
    }

    #[gpui::test]
    fn stale_list_and_detail_replies_are_ignored(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            panel(cx, &["orchestration:read", "orchestration:operate"]);
        load_tasks(&panel, &calls, cx);
        let first = open_deliveries(&panel, &calls, cx);
        let second = cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.request_deliveries(cx));
            let (_, _) = expect_call(&calls, Call::ListScheduledTaskWebhookDeliveries);
            panel
                .read(cx)
                .deliveries
                .as_ref()
                .and_then(|d| d.list_token)
        });
        let second = second.expect("refresh token");
        let mut newer = fixture("deliveries");
        newer["deliveries"][0]["id"] = json!("newer");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(second, CallEvent::Done(newer), cx);
                panel.on_call(first, CallEvent::Done(fixture("deliveries")), cx);
            });
        });
        let first_id = cx.update(|_, cx| {
            panel
                .read(cx)
                .deliveries
                .as_ref()
                .and_then(|deliveries| deliveries.list.as_ref())
                .and_then(|list| list.first())
                .map(|delivery| delivery.id.clone())
        });
        assert_eq!(first_id.as_deref(), Some("newer"));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.select_delivery("delivery-1".to_owned(), cx)
            });
        });
        let (detail_first, _) = expect_call(&calls, Call::GetScheduledTaskWebhookDelivery);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.select_delivery("delivery-2".to_owned(), cx)
            });
        });
        let (detail_second, _) = expect_call(&calls, Call::GetScheduledTaskWebhookDelivery);
        let mut stale = fixture("detail");
        stale["delivery"]["id"] = json!("delivery-1");
        let mut fresh = fixture("detail");
        fresh["delivery"]["id"] = json!("delivery-2");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(detail_second, CallEvent::Done(fresh), cx);
                panel.on_call(detail_first, CallEvent::Done(stale), cx);
            });
        });
        let selected = cx.update(|_, cx| {
            panel
                .read(cx)
                .deliveries
                .as_ref()
                .and_then(|deliveries| deliveries.detail.as_ref())
                .map(|delivery| delivery.summary.id.clone())
        });
        assert_eq!(selected.as_deref(), Some("delivery-2"));
    }

    #[gpui::test]
    fn deliveries_require_operate_scope(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, &["orchestration:read"]);
        load_tasks(&panel, &calls, cx);
        test_support::click(cx, "scheduled-task-more-1");
        assert!(cx.debug_bounds("scheduled-task-deliveries-1").is_none());
        assert!(
            calls.try_recv().is_err(),
            "no delivery call without operate"
        );

        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        let update_permission = |cx: &mut gpui::VisualTestContext, permissions| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission("primary", grants(permissions), cx);
            });
            test_support::draw(cx);
        };
        test_support::click(cx, "scheduled-task-more-1");
        update_permission(cx, &["orchestration:read", "orchestration:operate"]);
        let token = open_deliveries(&panel, &calls, cx);
        update_permission(cx, &["orchestration:read"]);
        panel.update(cx, |panel, cx| {
            panel.on_call(token, CallEvent::Done(fixture("deliveries")), cx);
        });
        assert!(cx.update(|_, cx| panel.read(cx).deliveries.is_none()));
    }

    #[gpui::test]
    fn editor_delivery_mode_reads_primary_link_and_opens_access(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = panel(
            cx,
            &["orchestration:read", "orchestration:operate", "relay:read"],
        );
        load_tasks(&panel, &calls, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_edit("primary", "task-hook", window, cx)
            });
        });
        let (token, payload) = expect_call(&calls, Call::CloudLinkState);
        assert_eq!(payload, json!({}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(fixture("cloud")), cx);
            });
        });
        test_support::draw(cx);
        assert!(
            cx.debug_bounds("scheduled-task-delivery-mode-link")
                .is_some()
        );
        assert_eq!(
            super::editor::delivery_mode_text(true),
            "Held for up to 24 hours while this environment is offline. "
        );
        assert_eq!(
            super::editor::delivery_mode_text(false),
            "Forwarded live. Requests fail while this environment is offline. "
        );

        let seen = events(&panel, cx);
        test_support::click(cx, "scheduled-task-delivery-mode-link");
        assert_eq!(
            seen.borrow().as_slice(),
            [ScheduledTasksEvent::OpenSection(Section::Access)]
        );
        assert!(cx.update(|_, cx| panel.read(cx).editor.is_none()));
    }

    #[gpui::test]
    fn delivery_mode_needs_relay_read(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            panel(cx, &["orchestration:read", "orchestration:operate"]);
        load_tasks(&panel, &calls, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_edit("primary", "task-hook", window, cx)
            });
        });
        test_support::draw(cx);
        assert!(
            calls.try_recv().is_err(),
            "no cloud link read without relay:read"
        );
        assert!(
            cx.debug_bounds("scheduled-task-delivery-mode-link")
                .is_none()
        );
    }
}
