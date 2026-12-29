//! The Issue trackers section of Source control: `IssueTrackerSettings.tsx` and the
//! `issueTrackers.*` contracts. State is owned by environment, so a reply from one machine can
//! never replace another machine's accounts or bindings.

use super::super::components::{popup_shell, tab_stop};
use super::super::devices_panel::widgets::xs_button;
use super::super::secret_field::sm_field;
use super::*;
use crate::localization::{format, format_count, settings_text as tr};
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::wire::generated::{
    AccountBindings, IssueTrackersConnectSuccess, IssueTrackersListSuccess,
};
use gpui::{Anchor, ElementId, Subscription};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::popover::Popover;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

type Connection = IssueTrackersConnectSuccess;
type ConnectionList = IssueTrackersListSuccess;
type Binding = AccountBindings;

const MAX_ADDITIONAL_SCOPES: usize = 250;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct AccountKey {
    environment: String,
    tracker: String,
    account_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FormKey {
    account: AccountKey,
    adding: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BindingKey {
    account: AccountKey,
    project: String,
}

#[derive(Clone)]
struct Form {
    secret: Entity<InputState>,
    fields: Vec<(String, Entity<InputState>)>,
}

#[derive(Clone)]
struct BindingMenu {
    account: AccountKey,
    project: String,
}

#[derive(Clone, Debug)]
enum Request {
    List {
        environment: String,
    },
    Connect {
        form: FormKey,
    },
    Bind {
        environment: String,
        key: BindingKey,
        remaining: usize,
        failed: bool,
    },
}

#[derive(Clone, Default)]
struct EnvironmentTrackers {
    data: Option<ConnectionList>,
    error: Option<String>,
    loading: bool,
    pending_list: Option<u64>,
}

pub(super) struct TrackerPanel {
    environments: HashMap<String, EnvironmentTrackers>,
    requests: HashMap<u64, Request>,
    expanded: HashSet<AccountKey>,
    forms: HashMap<FormKey, Form>,
    failures: HashMap<FormKey, String>,
    adding: HashSet<AccountKey>,
    pending_connect: HashMap<FormKey, u64>,
    picks: HashMap<BindingKey, Vec<String>>,
    latest_bind: HashMap<BindingKey, u64>,
    menu: Option<BindingMenu>,
    account_support: HashSet<String>,
    managed: HashMap<String, String>,
    pub projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
    _subscriptions: Vec<Subscription>,
}

impl TrackerPanel {
    pub(super) fn new() -> Self {
        Self {
            environments: HashMap::new(),
            requests: HashMap::new(),
            expanded: HashSet::new(),
            forms: HashMap::new(),
            failures: HashMap::new(),
            adding: HashSet::new(),
            pending_connect: HashMap::new(),
            picks: HashMap::new(),
            latest_bind: HashMap::new(),
            menu: None,
            account_support: HashSet::new(),
            managed: HashMap::new(),
            projects: HashMap::new(),
            _subscriptions: Vec::new(),
        }
    }

    pub(super) fn set_facts(
        &mut self,
        environment: String,
        accounts: bool,
        managed: Option<String>,
    ) {
        if accounts {
            self.account_support.insert(environment.clone());
        } else {
            self.account_support.remove(&environment);
        }
        if let Some(managed) = managed {
            self.managed.insert(environment, managed);
        } else {
            self.managed.remove(&environment);
        }
    }

    pub(super) fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }
}

fn account_key(environment: &str, connection: &Connection) -> AccountKey {
    AccountKey {
        environment: environment.to_owned(),
        tracker: connection.tracker.clone(),
        account_id: connection.account_id.clone(),
    }
}

fn all_accounts(list: &ConnectionList) -> Vec<Connection> {
    let mut accounts = list.trackers.0.clone();
    if let Some(added) = &list.accounts {
        accounts.extend(added.0.iter().cloned());
    }
    accounts
}

fn merged_bindings(list: &ConnectionList) -> HashMap<String, Binding> {
    let mut bindings = list.bindings.0.clone();
    if let Some(added) = &list.account_bindings {
        for (project, binding) in &added.0 {
            bindings.insert(project.clone(), binding.clone());
        }
    }
    bindings
}

fn binding_scopes(binding: &Binding) -> Vec<String> {
    std::iter::once(binding.scope.clone())
        .chain(binding.additional_scopes.iter().cloned())
        .collect()
}

fn binding_is_for(binding: &Binding, account: &AccountKey) -> bool {
    binding.tracker == account.tracker && binding.account_id == account.account_id
}

fn credential_sentence(label: &str) -> String {
    label
        .split(' ')
        .map(|word| {
            if word == word.to_uppercase() {
                word.to_owned()
            } else {
                word.to_lowercase()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn summary(connection: &Connection, bindings: &HashMap<String, Binding>) -> String {
    if !connection.connected {
        let credential = credential_sentence(&connection.credential.label);
        return match credential.as_str() {
            "personal API key" => {
                tr("Not connected. Add your personal API key to list its issues.")
            }
            "API token" => tr("Not connected. Add your API token to list its issues."),
            _ => format!("Not connected. Add your {credential} to list its issues."),
        };
    }
    let Some(account) = &connection.account else {
        return connection
            .detail
            .clone()
            .unwrap_or_else(|| tr("The saved credential was rejected."));
    };
    let key = AccountKey {
        environment: String::new(),
        tracker: connection.tracker.clone(),
        account_id: connection.account_id.clone(),
    };
    let linked = bindings
        .values()
        .filter(|binding| binding_is_for(binding, &key))
        .count();
    if linked == 0 {
        return match connection.tracker.as_str() {
            "linear" => format("d1b3f4aa69283c36", &[("account", account)])
                .unwrap_or_else(|| {
                    format!(
                        "Connected as {account} · no projects linked yet. Link one to a {} {} to list its issues.",
                        connection.display_name, connection.scope_noun
                    )
                }),
            "jira" => format("020ad88a80ac8aa5", &[("account", account)])
                .unwrap_or_else(|| {
                    format!(
                        "Connected as {account} · no projects linked yet. Link one to a {} {} to list its issues.",
                        connection.display_name, connection.scope_noun
                    )
                }),
            _ => format!(
                "Connected as {account} · no projects linked yet. Link one to a {} {} to list its issues.",
                connection.display_name, connection.scope_noun
            ),
        };
    }
    format_count(
        "38eeb45ad3f80152",
        "count",
        linked as u64,
        &[("account", account)],
    )
    .unwrap_or_else(|| {
        format!(
            "Connected as {account} · {linked} project{} linked",
            if linked == 1 { "" } else { "s" }
        )
    })
}

#[derive(Clone)]
struct ScopeOption {
    key: String,
    name: String,
    addable: bool,
}

fn scope_options(connection: &Connection, bound: &[String]) -> Vec<ScopeOption> {
    let offered: HashSet<&str> = connection
        .scopes
        .iter()
        .map(|scope| scope.key.as_str())
        .collect();
    let full = bound.len() > MAX_ADDITIONAL_SCOPES;
    connection
        .scopes
        .iter()
        .map(|scope| ScopeOption {
            key: scope.key.clone(),
            name: scope.name.clone(),
            addable: !full || bound.contains(&scope.key),
        })
        .chain(
            bound
                .iter()
                .filter(|key| !offered.contains(key.as_str()))
                .map(|key| ScopeOption {
                    key: key.clone(),
                    name: key.clone(),
                    addable: !full || bound.contains(key),
                }),
        )
        .collect()
}

fn binding_for(account: &AccountKey, current: &[String], selected: &[String]) -> Option<Binding> {
    let kept: Vec<String> = current
        .iter()
        .filter(|key| selected.contains(key))
        .cloned()
        .collect();
    let mut scopes = kept.clone();
    scopes.extend(selected.iter().filter(|key| !kept.contains(key)).cloned());
    let scope = scopes.first()?.clone();
    Some(Binding {
        tracker: account.tracker.clone(),
        account_id: account.account_id.clone(),
        scope,
        additional_scopes: scopes.into_iter().skip(1).collect(),
    })
}

fn has_teams(
    connection: &Connection,
    bindings: &HashMap<String, Binding>,
    account: &AccountKey,
) -> bool {
    !connection.scopes.is_empty()
        || bindings
            .values()
            .any(|binding| binding_is_for(binding, account))
}

impl SourceControlPanel {
    fn tracker_sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn send_tracker_action(
        &self,
        environment: &str,
        call: Call,
        payload: Value,
        token: u64,
    ) -> bool {
        self.tracker_sender(environment).is_some_and(|sender| {
            sender
                .try_send(Action::Call {
                    token,
                    call,
                    payload,
                })
                .is_ok()
        })
    }

    fn tracker_read_allowed(&self, environment: &str, cx: &App) -> bool {
        self.scope.read(cx).data().environments.iter().any(|entry| {
            entry.id == environment
                && entry.connected
                && entry.permission.grants(ScopeRequirement::OrchestrationRead)
        })
    }

    fn request_tracker_list(&mut self, environment: String, cx: &mut Context<Self>) {
        if !self.tracker_read_allowed(&environment, cx) {
            return;
        }
        let token = self.next_token;
        self.next_token += 1;
        if !self.send_tracker_action(&environment, Call::IssueTrackersList, json!({}), token) {
            let state = self.trackers.environments.entry(environment).or_default();
            state.loading = false;
            state.error = Some(tr("This environment is not connected."));
            cx.notify();
            return;
        }
        let state = self
            .trackers
            .environments
            .entry(environment.clone())
            .or_default();
        state.loading = true;
        state.pending_list = Some(token);
        self.trackers
            .requests
            .insert(token, Request::List { environment });
        cx.notify();
    }

    pub(super) fn ensure_issue_trackers(&mut self, cx: &mut Context<Self>) {
        let ctx = self.ctx(cx);
        let Some(environment) = ctx.environment_id else {
            return;
        };
        if !self.tracker_read_allowed(&environment, cx) {
            self.trackers.environments.remove(&environment);
            return;
        }
        let needed = self
            .trackers
            .environments
            .get(&environment)
            .is_none_or(|state| state.data.is_none() && !state.loading && state.error.is_none());
        if needed {
            self.request_tracker_list(environment, cx);
        }
    }

    fn tracker_write_block(&self, environment: &str, cx: &App) -> Option<String> {
        if self.ctx(cx).environment_id.as_deref() != Some(environment) {
            return Some("Select this environment to change its issue trackers.".to_owned());
        }
        let data = self.scope.read(cx).data();
        let Some(entry) = data
            .environments
            .iter()
            .find(|entry| entry.id == environment)
        else {
            return Some(tr("This environment is no longer available."));
        };
        if !entry.connected {
            return Some(tr(
                "Reconnect the selected environment to change this setting.",
            ));
        }
        if let Some(message) = self.trackers.managed.get(environment) {
            return Some(message.clone());
        }
        if !self.tracker_read_allowed(environment, cx) {
            return Some("This connection lacks permission to read issue trackers.".to_owned());
        }
        match &entry.permission {
            PermissionState::Unknown => return Some(tr("Checking permissions…")),
            PermissionState::Known(grants) if !grants.grants(ScopeRequirement::SettingsWrite) => {
                return Some(
                    format("9025be40db4cc87f", &[("environment", &entry.label)]).unwrap_or_else(
                        || {
                            format!(
                                "This connection lacks permission to change settings on {}.",
                                entry.label
                            )
                        },
                    ),
                );
            }
            PermissionState::Known(_) => {}
        }
        if self.tracker_sender(environment).is_none() {
            return Some(format!(
                "Settings of {} cannot be changed from this app yet.",
                entry.label
            ));
        }
        None
    }

    fn connection_for(&self, key: &AccountKey) -> Option<Connection> {
        let state = self.trackers.environments.get(&key.environment)?;
        let list = state.data.as_ref()?;
        all_accounts(list).into_iter().find(|connection| {
            connection.tracker == key.tracker && connection.account_id == key.account_id
        })
    }

    fn ensure_form(
        &mut self,
        key: FormKey,
        connection: &Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.trackers.forms.contains_key(&key) {
            return;
        }
        let placeholder = if key.adding {
            tr("Not set")
        } else if connection.connected {
            tr("Stored secret, enter a new value to replace")
        } else {
            tr("Not set")
        };
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(placeholder)
        });
        let fields = connection
            .credential
            .fields
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|field| {
                let value = if key.adding {
                    String::new()
                } else {
                    connection
                        .fields
                        .as_ref()
                        .and_then(|values| values.get(&field.key))
                        .cloned()
                        .unwrap_or_default()
                };
                let placeholder = field.placeholder.clone().unwrap_or_default();
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(value)
                });
                (field.key, input)
            })
            .collect();
        let subscription = cx.subscribe_in(&secret, window, {
            let key = key.clone();
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    this.commit_tracker_form(key.clone(), window, cx);
                }
            }
        });
        self.trackers._subscriptions.push(subscription);
        self.trackers.forms.insert(key, Form { secret, fields });
    }

    fn commit_tracker_form(&mut self, key: FormKey, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.trackers.forms.get(&key) else {
            return;
        };
        let token = form.secret.read(cx).value().trim().to_owned();
        if token.is_empty() {
            return;
        }
        let values = form
            .fields
            .iter()
            .map(|(key, input)| (key.clone(), input.read(cx).value().trim().to_owned()))
            .collect();
        self.connect_tracker(key, Some(token), values, cx);
    }

    fn connect_tracker(
        &mut self,
        form: FormKey,
        token: Option<String>,
        values: HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        if self.trackers.pending_connect.contains_key(&form) {
            return;
        }
        let Some(connection) = self.connection_for(&form.account) else {
            return;
        };
        if let Some(reason) = self.tracker_write_block(&form.account.environment, cx) {
            self.trackers.failures.insert(form, reason);
            cx.notify();
            return;
        }
        let has_token = token.is_some();
        if has_token {
            for field in connection.credential.fields.clone().unwrap_or_default() {
                if values
                    .get(&field.key)
                    .is_none_or(|value| value.trim().is_empty())
                {
                    let field_label = field.label.to_lowercase();
                    self.trackers.failures.insert(
                        form,
                        format("81166a3a6d78cf1e", &[("field", &field_label)])
                            .unwrap_or_else(|| format!("Enter the {field_label} first.")),
                    );
                    cx.notify();
                    return;
                }
            }
        }
        let mut payload = json!({
            "tracker": connection.tracker,
            "token": token,
        });
        if form.adding {
            payload["addAccount"] = json!(true);
        } else if let Some(account_id) = &connection.account_id {
            payload["accountId"] = json!(account_id);
        }
        if has_token
            && connection
                .credential
                .fields
                .as_ref()
                .is_some_and(|fields| !fields.is_empty())
        {
            payload["fields"] = json!(values);
        }
        let request = self.next_token;
        self.next_token += 1;
        if !self.send_tracker_action(
            &form.account.environment,
            Call::IssueTrackersConnect,
            payload,
            request,
        ) {
            self.trackers
                .failures
                .insert(form, tr("This environment is not connected."));
            cx.notify();
            return;
        }
        self.trackers.failures.remove(&form);
        self.trackers.pending_connect.insert(form.clone(), request);
        self.trackers
            .requests
            .insert(request, Request::Connect { form });
        cx.notify();
    }

    fn disconnect_tracker(&mut self, key: AccountKey, cx: &mut Context<Self>) {
        self.connect_tracker(
            FormKey {
                account: key,
                adding: false,
            },
            None,
            HashMap::new(),
            cx,
        );
    }

    fn tracker_bound_scopes(
        &self,
        account: &AccountKey,
        project: &str,
        project_ids: &[String],
    ) -> Vec<String> {
        let key = BindingKey {
            account: account.clone(),
            project: project.to_owned(),
        };
        if let Some(picked) = self.trackers.picks.get(&key) {
            return picked.clone();
        }
        let Some(list) = self
            .trackers
            .environments
            .get(&account.environment)
            .and_then(|state| state.data.as_ref())
        else {
            return Vec::new();
        };
        let bindings = merged_bindings(list);
        project_ids
            .iter()
            .filter_map(|project_id| bindings.get(project_id))
            .find(|binding| binding_is_for(binding, account))
            .map(binding_scopes)
            .unwrap_or_default()
    }

    fn toggle_tracker_scope(
        &mut self,
        account: AccountKey,
        project: String,
        project_ids: Vec<String>,
        scope: String,
        cx: &mut Context<Self>,
    ) {
        if self.tracker_write_block(&account.environment, cx).is_some() {
            return;
        }
        let mut scopes = self.tracker_bound_scopes(&account, &project, &project_ids);
        if let Some(index) = scopes.iter().position(|candidate| candidate == &scope) {
            scopes.remove(index);
        } else {
            scopes.push(scope);
        }
        self.set_tracker_binding(account, project, project_ids, scopes, cx);
    }

    fn set_tracker_binding(
        &mut self,
        account: AccountKey,
        project: String,
        project_ids: Vec<String>,
        scopes: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if project_ids.is_empty() || self.tracker_write_block(&account.environment, cx).is_some() {
            return;
        }
        let key = BindingKey {
            account: account.clone(),
            project,
        };
        let binding = binding_for(
            &account,
            &self.tracker_bound_scopes(&account, &key.project, &project_ids),
            &scopes,
        );
        self.trackers.picks.insert(
            key.clone(),
            binding.as_ref().map(binding_scopes).unwrap_or_default(),
        );
        let token = self.next_token;
        self.next_token += 1;
        let mut sent = 0;
        for project_id in &project_ids {
            let mut payload = json!({ "projectId": project_id });
            match &binding {
                Some(binding) => {
                    payload["binding"] = serde_json::to_value(binding).unwrap_or(Value::Null);
                }
                None => {
                    payload["binding"] = Value::Null;
                    if let Some(account_id) = &account.account_id {
                        payload["accountId"] = json!(account_id);
                    }
                }
            }
            if self.send_tracker_action(
                &account.environment,
                Call::IssueTrackersBindProject,
                payload,
                token,
            ) {
                sent += 1;
            }
        }
        if sent == 0 {
            self.trackers.picks.remove(&key);
            return;
        }
        self.trackers.latest_bind.insert(key.clone(), token);
        self.trackers.requests.insert(
            token,
            Request::Bind {
                environment: account.environment,
                key,
                remaining: sent,
                failed: sent != project_ids.len(),
            },
        );
        cx.notify();
    }

    pub(super) fn on_tracker_call(
        &mut self,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(event, CallEvent::Progress(_)) {
            return self.trackers.requests.contains_key(&token);
        }
        let Some(request) = self.trackers.requests.remove(&token) else {
            return false;
        };
        match request {
            Request::List { environment } => {
                if !self.tracker_read_allowed(&environment, cx) {
                    self.trackers.environments.remove(&environment);
                    return true;
                }
                let Some(state) = self.trackers.environments.get_mut(&environment) else {
                    return true;
                };
                if state.pending_list != Some(token) {
                    return true;
                }
                state.pending_list = None;
                state.loading = false;
                match event {
                    CallEvent::Done(value) => {
                        match serde_json::from_value::<ConnectionList>(value) {
                            Ok(list) => {
                                state.data = Some(list);
                                state.error = None;
                                self.trackers
                                    .picks
                                    .retain(|key, _| key.account.environment != environment);
                            }
                            Err(_) => {
                                state.error =
                                    Some("The issue trackers could not be read.".to_owned());
                            }
                        }
                    }
                    CallEvent::Failed(message) => state.error = Some(message),
                    CallEvent::Progress(_) => {}
                }
            }
            Request::Connect { form } => {
                if self.trackers.pending_connect.get(&form) != Some(&token) {
                    return true;
                }
                self.trackers.pending_connect.remove(&form);
                match event {
                    CallEvent::Done(_) => {
                        self.trackers.failures.remove(&form);
                        self.trackers.forms.remove(&form);
                        if form.adding {
                            self.trackers.adding.remove(&form.account);
                        }
                        self.request_tracker_list(form.account.environment.clone(), cx);
                    }
                    CallEvent::Failed(message) => {
                        self.trackers.failures.insert(form, message);
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            Request::Bind {
                environment,
                key,
                mut remaining,
                mut failed,
            } => {
                failed |= matches!(event, CallEvent::Failed(_));
                remaining = remaining.saturating_sub(1);
                if remaining > 0 {
                    self.trackers.requests.insert(
                        token,
                        Request::Bind {
                            environment,
                            key,
                            remaining,
                            failed,
                        },
                    );
                    return true;
                }
                if self.trackers.latest_bind.get(&key) == Some(&token) {
                    self.trackers.latest_bind.remove(&key);
                    if failed {
                        self.trackers.picks.remove(&key);
                    }
                    self.request_tracker_list(environment, cx);
                }
            }
        }
        cx.notify();
        true
    }

    pub(super) fn issue_tracker_section(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let environment = ctx.environment_id.clone()?;
        if !self.tracker_read_allowed(&environment, cx) {
            return None;
        }
        let state = self
            .trackers
            .environments
            .get(&environment)
            .cloned()
            .unwrap_or_default();
        let Some(list) = state.data.clone() else {
            if state.loading {
                return Some(self.tracker_loading_section(cx));
            }
            if let Some(error) = state.error.clone() {
                return Some(self.tracker_error_section(environment, error, cx));
            }
            return Some(self.tracker_loading_section(cx));
        };
        if list.trackers.0.is_empty() {
            return None;
        }
        let bindings = merged_bindings(&list);
        let accounts = all_accounts(&list);
        let can_edit = self.tracker_write_block(&environment, cx).is_none();
        let can_add_accounts = self.trackers.account_support.contains(&environment);
        let mut rows = Vec::new();
        for tracker in &list.trackers.0 {
            let added: Vec<Connection> = accounts
                .iter()
                .filter(|account| {
                    account.tracker == tracker.tracker && account.account_id.is_some()
                })
                .cloned()
                .collect();
            let can_add = can_add_accounts && (tracker.connected || !added.is_empty());
            for account in std::iter::once(tracker.clone()).chain(added.iter().cloned()) {
                let key = account_key(&environment, &account);
                rows.push(self.tracker_row(
                    &account,
                    key,
                    can_add && account.account_id.is_none(),
                    can_edit,
                    &bindings,
                    window,
                    cx,
                ));
            }
        }
        Some(
            section(tr("Issue trackers"), group(rows, cx))
                .debug_selector(|| format!("issue-trackers-section-{}", tr("Issue trackers")))
                .into_any_element(),
        )
    }

    fn tracker_loading_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let bar = |width| {
            div()
                .h(px(14.))
                .w(px(width))
                .rounded(px(4.))
                .bg(theme.muted_foreground.opacity(0.15))
                .into_any_element()
        };
        section(
            tr("Issue trackers"),
            group(
                vec![
                    v_flex()
                        .gap_3()
                        .px_4()
                        .py_3()
                        .child(bar(160.))
                        .child(bar(320.))
                        .into_any_element(),
                ],
                cx,
            ),
        )
        .into_any_element()
    }

    fn tracker_error_section(
        &self,
        environment: String,
        error: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let retry = xs_button("issue-trackers-retry", Variant::Outline, true, cx)
            .child(tr("Retry"))
            .debug_selector(|| "issue-trackers-retry".to_owned())
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.request_tracker_list(environment.clone(), cx)
                });
            })
            .into_any_element();
        section(
            tr("Issue trackers"),
            group(
                vec![
                    row(
                        tr("Could not load issue trackers"),
                        error,
                        None,
                        retry,
                        self.wide,
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            ),
        )
        .into_any_element()
    }

    fn tracker_row(
        &mut self,
        account: &Connection,
        key: AccountKey,
        can_add_account: bool,
        can_edit: bool,
        bindings: &HashMap<String, Binding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let usable = account.connected && account.account.is_some();
        let expanded = self.trackers.expanded.contains(&key);
        let dot = if usable {
            gpui::rgb(SUCCESS).into()
        } else {
            theme.muted_foreground.opacity(0.35)
        };
        let icon =
            crate::assets::source_control_icon(&format!("tracker-{}", account.tracker), theme.dark);
        let mark = div()
            .relative()
            .size(px(20.))
            .flex_shrink_0()
            .children(icon.map(|path| {
                div()
                    .size(px(18.))
                    .opacity(0.8)
                    .child(img(path).size_full())
                    .into_any_element()
            }))
            .child(
                div()
                    .absolute()
                    .left(px(-2.))
                    .top(px(-2.))
                    .size(px(10.))
                    .rounded_full()
                    .bg(theme.background)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(6.)).rounded_full().bg(dot)),
            );
        let mut identity = h_flex()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(mark)
            .child(
                div()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(account.display_name.clone()),
            );
        if let Some(workspace) = &account.workspace {
            identity = identity.child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(workspace.clone()),
            );
        }
        if account.connected && account.account.is_none() {
            identity = identity.child(
                div()
                    .h(px(16.))
                    .px(px(3.))
                    .rounded(px(4.))
                    .bg(theme.destructive.opacity(0.15))
                    .text_size(px(10.))
                    .line_height(px(16.))
                    .text_color(theme.destructive)
                    .child(
                        div()
                            .debug_selector(|| {
                                format!(
                                    "issue-tracker-rejected-label-{}",
                                    tr("Credential rejected")
                                )
                            })
                            .child(tr("Credential rejected")),
                    )
                    .debug_selector({
                        let id = format!(
                            "issue-tracker-rejected-{}-{}",
                            account.tracker,
                            account.account_id.as_deref().unwrap_or("first")
                        );
                        move || id.clone()
                    }),
            );
        }
        let view = cx.entity();
        let toggle_key = key.clone();
        let chevron = Icon::new(Icons::ChevronDown).size(px(14.));
        let chevron = if expanded {
            chevron.rotate(gpui::radians(std::f32::consts::PI))
        } else {
            chevron
        };
        let toggle = icon_button(
            format!(
                "issue-tracker-toggle-{}-{}",
                key.tracker,
                key.account_id.as_deref().unwrap_or("first")
            ),
            Variant::GhostMuted,
            true,
            cx,
        )
        .child(chevron)
        .debug_selector({
            let id = format!(
                "issue-tracker-toggle-{}-{}",
                key.tracker,
                key.account_id.as_deref().unwrap_or("first")
            );
            move || id.clone()
        })
        .on_click(move |_, _, cx| {
            view.update(cx, |this, cx| {
                if !this.trackers.expanded.remove(&toggle_key) {
                    this.trackers.expanded.insert(toggle_key.clone());
                }
                cx.notify();
            });
        });
        let header = h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_3()
            .child(
                v_flex().min_w_0().flex_1().gap_1().child(identity).child(
                    div()
                        .text_xs()
                        .line_height(px(18.))
                        .text_color(theme.muted_foreground.opacity(0.8))
                        .child(summary(account, bindings)),
                ),
            )
            .child(toggle);
        let mut row = v_flex().child(header);
        if expanded {
            let mut details =
                self.tracker_credential_rows(account, &key, false, can_edit, window, cx);
            if usable {
                details.extend(self.tracker_project_rows(account, &key, can_edit, window, cx));
            }
            if can_add_account {
                details.extend(self.tracker_add_account_rows(account, &key, can_edit, window, cx));
            }
            row = row.child(v_flex().pb_3().children(details));
        }
        row.into_any_element()
    }

    fn tracker_credential_rows(
        &mut self,
        account: &Connection,
        key: &AccountKey,
        adding: bool,
        can_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let form_key = FormKey {
            account: key.clone(),
            adding,
        };
        self.ensure_form(form_key.clone(), account, window, cx);
        let Some(form) = self.trackers.forms.get(&form_key).cloned() else {
            return Vec::new();
        };
        let disabled = !can_edit || self.trackers.pending_connect.contains_key(&form_key);
        let mut rows = Vec::new();
        for field in account.credential.fields.clone().unwrap_or_default() {
            let Some((_, input)) = form
                .fields
                .iter()
                .find(|(candidate, _)| candidate == &field.key)
            else {
                continue;
            };
            let control = div()
                .w(px(224.))
                .child(sm_field(input, false, false, disabled, window, cx))
                .into_any_element();
            rows.push(row(field.label, "", None, control, self.wide, cx).into_any_element());
        }
        let theme = Tokens::of(cx);
        let mut description = v_flex().gap_1();
        if adding {
            description = description.child(
                div()
                    .text_xs()
                    .line_height(px(18.))
                    .text_color(theme.muted_foreground)
                    .child(
                        format("88800e359e197493", &[("tracker", &account.display_name)])
                            .unwrap_or_else(|| {
                                format!("For the new {} account.", account.display_name)
                            }),
                    ),
            );
        } else {
            description = description.child(
                div()
                    .text_xs()
                    .line_height(px(18.))
                    .text_color(theme.muted_foreground)
                    .child(tr("Stored on the server.")),
            );
        }
        if let Some(url) = account.credential.help_url.as_deref()
            && url::Url::parse(url).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
            })
        {
            let url = url.to_owned();
            let id = format!(
                "issue-tracker-help-{}-{}{}",
                key.tracker,
                key.account_id.as_deref().unwrap_or("first"),
                if adding { "-new" } else { "" },
            );
            description = description.child(
                xs_button(id.clone(), Variant::Ghost, true, cx)
                    .w(px(96.))
                    .debug_selector(move || id.clone())
                    .child(tr("Create one"))
                    .child(Icon::new(Icons::ExternalLink).size(px(12.)))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }
        if let Some(failure) = self.trackers.failures.get(&form_key) {
            description = description.child(
                div()
                    .text_xs()
                    .line_height(px(18.))
                    .text_color(theme.destructive)
                    .child(failure.clone()),
            );
        }
        let mut secret = h_flex().w(px(224.)).gap_2().child(
            div()
                .min_w_0()
                .flex_1()
                .child(sm_field(&form.secret, false, false, disabled, window, cx))
                .debug_selector({
                    let id = if adding {
                        format!("issue-tracker-add-secret-{}", key.tracker)
                    } else {
                        format!(
                            "issue-tracker-secret-{}-{}",
                            key.tracker,
                            key.account_id.as_deref().unwrap_or("first")
                        )
                    };
                    move || id.clone()
                }),
        );
        if account.connected && !adding {
            let view = cx.entity();
            let account_key = key.clone();
            let button = icon_button(
                format!(
                    "issue-tracker-disconnect-{}-{}",
                    key.tracker,
                    key.account_id.as_deref().unwrap_or("first")
                ),
                Variant::GhostDestructive,
                !disabled,
                cx,
            )
            .child(Icon::new(Icons::X).size(px(14.)))
            .debug_selector({
                let id = format!(
                    "issue-tracker-disconnect-{}-{}",
                    key.tracker,
                    key.account_id.as_deref().unwrap_or("first")
                );
                move || id.clone()
            });
            secret = secret.child(if disabled {
                button
            } else {
                button.on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.disconnect_tracker(account_key.clone(), cx)
                    });
                })
            });
        }
        rows.push(
            row(
                account.credential.label.clone(),
                description,
                None,
                secret.into_any_element(),
                self.wide,
                cx,
            )
            .into_any_element(),
        );
        rows
    }

    fn tracker_add_account_rows(
        &mut self,
        account: &Connection,
        key: &AccountKey,
        can_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.trackers.adding.contains(key) {
            let view = cx.entity();
            let add_key = key.clone();
            let add = xs_button("issue-tracker-add-account", Variant::Outline, can_edit, cx)
                .child(Icon::new(Icons::Plus).size(px(14.)))
                .child(tr("Add account"))
                .debug_selector(|| "issue-tracker-add-account".to_owned());
            let add = if can_edit {
                add.on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.trackers.adding.insert(add_key.clone());
                        cx.notify();
                    });
                })
                .into_any_element()
            } else {
                add.into_any_element()
            };
            return vec![
                row(
                    tr("Another account"),
                    format("27bc969b35a90c51", &[("tracker", &account.display_name)])
                        .unwrap_or_else(|| {
                            format!(
                                "Connect a second {} workspace or user.",
                                account.display_name
                            )
                        }),
                    None,
                    add,
                    self.wide,
                    cx,
                )
                .into_any_element(),
            ];
        }
        self.tracker_credential_rows(account, key, true, can_edit, window, cx)
    }

    fn tracker_project_rows(
        &mut self,
        account: &Connection,
        key: &AccountKey,
        can_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(list) = self
            .trackers
            .environments
            .get(&key.environment)
            .and_then(|state| state.data.as_ref())
        else {
            return Vec::new();
        };
        let bindings = merged_bindings(list);
        if !has_teams(account, &bindings, key) {
            return Vec::new();
        }
        let projects: Vec<_> = self
            .scope
            .read(cx)
            .data()
            .projects
            .iter()
            .filter(|project| project.environments.contains(&key.environment))
            .cloned()
            .collect();
        if projects.is_empty() {
            return Vec::new();
        }
        let description = format(
            "0aa4351f9b03a0f4",
            &[
                ("tracker", &account.display_name),
                ("scope", &account.scope_noun),
            ],
        )
        .unwrap_or_else(|| {
            format!(
                "Pick one or more {} {}s for each project. Their issues list beside the repository's own, and agents file new issues in the first one unless asked for another.",
                account.display_name, account.scope_noun
            )
        });
        let mut rows = vec![
            row(
                tr("Projects"),
                description,
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        for project in projects {
            let project_ids = self
                .trackers
                .projects
                .get(&key.environment)
                .and_then(|projects| projects.get(&project.key))
                .cloned()
                .unwrap_or_default();
            if project_ids.is_empty() {
                continue;
            }
            let control = self.tracker_binding_control(
                account,
                key,
                &project.key,
                &project_ids,
                can_edit,
                window,
                cx,
            );
            rows.push(row(project.name, "", None, control, self.wide, cx).into_any_element());
        }
        rows
    }

    fn tracker_binding_control(
        &mut self,
        account: &Connection,
        key: &AccountKey,
        project: &str,
        project_ids: &[String],
        can_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bound = self.tracker_bound_scopes(key, project, project_ids);
        let label = if bound.is_empty() {
            tr("Not bound")
        } else {
            bound
                .iter()
                .map(|scope| {
                    account
                        .scopes
                        .iter()
                        .find(|candidate| &candidate.key == scope)
                        .map(|candidate| candidate.name.clone())
                        .unwrap_or_else(|| scope.clone())
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let open = self
            .trackers
            .menu
            .as_ref()
            .is_some_and(|menu| menu.account == *key && menu.project == project);
        let focus = tab_stop(
            &ElementId::from(format!(
                "issue-tracker-binding-{}-{}-{}",
                key.environment, key.tracker, project
            )),
            window,
            cx,
        );
        let view = cx.entity();
        let on_key: KeyHandler = {
            let account = key.clone();
            let project = project.to_owned();
            Rc::new(move |event, _, cx| {
                if matches!(
                    event.keystroke.key.as_str(),
                    "enter" | "space" | "down" | "up"
                ) {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| {
                        this.trackers.menu = Some(BindingMenu {
                            account: account.clone(),
                            project: project.clone(),
                        });
                        cx.notify();
                    });
                }
            })
        };
        let trigger = SelectTrigger::new(
            format!(
                "issue-tracker-binding-{}-{}-{}",
                key.environment, key.tracker, project
            ),
            label,
            224.,
            focus,
            on_key,
        );
        if !can_edit {
            return div().opacity(0.64).child(trigger).into_any_element();
        }
        let view = cx.entity();
        let menu_account = key.clone();
        let menu_project = project.to_owned();
        let options = scope_options(account, &bound);
        let open_view = view.clone();
        let popover = Popover::new(format!(
            "issue-tracker-binding-menu-{}-{}-{}",
            key.environment, key.tracker, project
        ))
        .anchor(Anchor::TopRight)
        .offset(px(4.))
        .open(open)
        .p_0()
        .appearance(false)
        .on_open_change({
            let account = menu_account.clone();
            let project = menu_project.clone();
            move |opened, _, cx| {
                open_view.update(cx, |this, cx| {
                    if *opened {
                        this.trackers.menu = Some(BindingMenu {
                            account: account.clone(),
                            project: project.clone(),
                        });
                    } else if this
                        .trackers
                        .menu
                        .as_ref()
                        .is_some_and(|menu| menu.account == account && menu.project == project)
                    {
                        this.trackers.menu = None;
                    }
                    cx.notify();
                });
            }
        })
        .trigger(trigger)
        .content({
            let options = options.clone();
            let bound = bound.clone();
            let project_ids = project_ids.to_vec();
            move |_, _, cx| {
                let bound = bound.clone();
                let project_ids = project_ids.clone();
                let view = view.clone();
                let account = menu_account.clone();
                let project = menu_project.clone();
                popup_shell(288., cx).children(options.clone().into_iter().enumerate().map(
                    move |(index, option)| {
                        let selected = bound.contains(&option.key);
                        let disabled = !option.addable && !selected;
                        let view = view.clone();
                        let account = account.clone();
                        let click_project = project.clone();
                        let debug_project = project.clone();
                        let project_ids = project_ids.clone();
                        let scope = option.key.clone();
                        h_flex()
                            .id(("issue-tracker-scope-option", index))
                            .min_h(px(28.))
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .text_sm()
                            .when(disabled, |row| row.opacity(0.5))
                            .when(!disabled, |row| row.cursor_pointer())
                            .when(!disabled, |row| {
                                row.on_click(move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.toggle_tracker_scope(
                                            account.clone(),
                                            click_project.clone(),
                                            project_ids.clone(),
                                            scope.clone(),
                                            cx,
                                        );
                                    });
                                })
                            })
                            .child(div().w(px(16.)).flex_shrink_0().child(if selected {
                                Icon::new(Icons::Check).size(px(14.)).into_any_element()
                            } else {
                                div().into_any_element()
                            }))
                            .child(format!("{} ({})", option.name, option.key))
                            .debug_selector({
                                let id =
                                    format!("issue-tracker-scope-{}-{}", debug_project, option.key);
                                move || id.clone()
                            })
                    },
                ))
            }
        });
        div()
            .debug_selector({
                let id = format!("issue-tracker-binding-{}-{}", key.tracker, project);
                move || id.clone()
            })
            .child(popover)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement, SessionGrants};
    use crate::projects::{MachineKind, ProjectIcon};
    use crate::settings_labs::{Environment, Project, ScopeData, ScopeSearch};
    use crate::status::CallEvent;
    use gpui::{EntityInputHandler, Modifiers, TestAppContext, VisualTestContext};

    struct Host {
        panel: Entity<SourceControlPanel>,
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().child(self.panel.clone())
        }
    }

    fn environment(permission: PermissionState) -> Environment {
        Environment {
            id: "primary".to_owned(),
            label: "Primary".to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission,
        }
    }

    fn scope_data(permission: PermissionState) -> ScopeData {
        ScopeData {
            ready: true,
            environments: vec![environment(permission)],
            projects: vec![Project {
                key: "repo".to_owned(),
                name: "Repo".to_owned(),
                root: "/tmp/repo".to_owned(),
                icon: ProjectIcon::for_title("Repo"),
                archived: false,
                environments: vec!["primary".to_owned()],
            }],
        }
    }

    fn tracker_writer() -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::OrchestrationRead.as_str().to_owned(),
            ScopeRequirement::SettingsWrite.as_str().to_owned(),
        ]))
    }

    fn tracker(
        tracker: &str,
        account_id: Option<&str>,
        connected: bool,
        account: Option<&str>,
        scopes: &[(&str, &str)],
    ) -> Value {
        let mut value = json!({
            "tracker": tracker,
            "displayName": if tracker == "linear" { "Linear" } else { "Jira" },
            "host": format!("{tracker}.example"),
            "scopeNoun": if tracker == "linear" { "team" } else { "project" },
            "credential": {
                "label": if tracker == "linear" { "Personal API key" } else { "API token" },
                "helpUrl": format!("https://{tracker}.example/credentials"),
            },
            "connected": connected,
            "account": account,
            "detail": null,
            "scopes": scopes
                .iter()
                .map(|(key, name)| json!({"key": key, "name": name}))
                .collect::<Vec<_>>(),
        });
        if let Some(account_id) = account_id {
            value["accountId"] = json!(account_id);
        }
        value
    }

    fn list(trackers: Vec<Value>, accounts: Vec<Value>, bindings: Value) -> Value {
        json!({
            "trackers": trackers,
            "accounts": accounts,
            "bindings": bindings,
        })
    }

    fn open_panel(
        cx: &mut TestAppContext,
        permission: PermissionState,
    ) -> (
        Entity<SourceControlPanel>,
        async_channel::Receiver<Action>,
        VisualTestContext,
    ) {
        open_panel_with(
            cx,
            scope_data(permission),
            ScopeSearch::default().select_environment("primary"),
        )
    }

    fn open_panel_with(
        cx: &mut TestAppContext,
        data: ScopeData,
        search: ScopeSearch,
    ) -> (
        Entity<SourceControlPanel>,
        async_channel::Receiver<Action>,
        VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar.set_search_for_test(search, cx);
                bar
            });
            let panel = cx.new(|cx| {
                let mut panel = SourceControlPanel::new(actions.clone(), scope, window, cx);
                panel.set_issue_tracker_facts("primary".to_owned(), true, None, cx);
                panel.set_environment_projects(
                    HashMap::from([(
                        "primary".to_owned(),
                        HashMap::from([("repo".to_owned(), vec!["p1".to_owned()])]),
                    )]),
                    cx,
                );
                panel.set_data(SourceControlConfig::default(), HashMap::new(), cx);
                panel
            });
            Host { panel }
        });
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        cx.simulate_resize(gpui::size(px(1200.), px(1800.)));
        draw(&mut cx);
        (panel, calls, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked_with_frame();
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked_with_frame();
        draw(cx);
    }

    fn take_call(calls: &async_channel::Receiver<Action>, wanted: Call) -> (u64, Value) {
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call,
                payload,
            } = action
                && call == wanted
            {
                return (token, payload);
            }
        }
        panic!("no {wanted:?}");
    }

    fn key(tracker: &str, account_id: Option<&str>, adding: bool) -> FormKey {
        FormKey {
            account: AccountKey {
                environment: "primary".to_owned(),
                tracker: tracker.to_owned(),
                account_id: account_id.map(str::to_owned),
            },
            adding,
        }
    }

    fn set_text(cx: &mut VisualTestContext, input: &Entity<InputState>, text: &str) {
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, text, window, cx);
            });
        });
        cx.run_until_parked();
        draw(cx);
    }

    fn submit_input(cx: &mut VisualTestContext, input: &Entity<InputState>) {
        cx.update(|window, cx| {
            window.focus(&input.read(cx).focus_handle(cx), cx);
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        draw(cx);
    }

    #[gpui::test]
    fn issue_tracker_rows_retry_credentials_and_disconnect(cx: &mut TestAppContext) {
        let permission = tracker_writer();
        let (panel, calls, ref mut cx) = open_panel(cx, permission);
        let (list_token, payload) = take_call(&calls, Call::IssueTrackersList);
        assert_eq!(payload, json!({}));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(list_token, CallEvent::Failed("offline".to_owned()), cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("issue-trackers-retry").is_some());
        click(cx, "issue-trackers-retry");
        let (list_token, _) = take_call(&calls, Call::IssueTrackersList);

        let linear = tracker("linear", None, true, Some("Ada"), &[("ENG", "Engineering")]);
        let jira = tracker("jira", None, true, None, &[]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    list_token,
                    CallEvent::Done(list(vec![linear, jira], Vec::new(), json!({}))),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("issue-tracker-rejected-jira-first")
                .is_some()
        );
        click(cx, "issue-tracker-toggle-linear-first");
        click(cx, "issue-tracker-help-linear-first");
        assert_eq!(
            cx.platform().opened_url().as_deref(),
            Some("https://linear.example/credentials"),
        );
        assert!(
            cx.debug_bounds("issue-tracker-secret-linear-first")
                .is_some()
        );
        assert!(
            cx.debug_bounds("issue-tracker-disconnect-linear-first")
                .is_some()
        );

        let form = key("linear", None, false);
        let secret = cx.update(|_, cx| {
            panel
                .read(cx)
                .trackers
                .forms
                .get(&form)
                .expect("credential form")
                .secret
                .clone()
        });
        set_text(cx, &secret, "test-token");
        submit_input(cx, &secret);
        let (connect_token, payload) = take_call(&calls, Call::IssueTrackersConnect);
        assert_eq!(payload["tracker"], "linear");
        assert_eq!(payload["token"], "test-token");
        assert!(payload.get("accountId").is_none());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    connect_token,
                    CallEvent::Failed("bad credential".to_owned()),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).trackers.failures.get(&form).cloned()),
            Some("bad credential".to_owned())
        );

        click(cx, "issue-tracker-disconnect-linear-first");
        let (_, payload) = take_call(&calls, Call::IssueTrackersConnect);
        assert!(payload["token"].is_null());
        assert_eq!(payload["tracker"], "linear");
    }

    #[gpui::test]
    fn issue_tracker_binding_multiselect_binds_and_unbinds(cx: &mut TestAppContext) {
        let permission = tracker_writer();
        let (panel, calls, ref mut cx) = open_panel(cx, permission);
        let (list_token, _) = take_call(&calls, Call::IssueTrackersList);
        let linear = tracker(
            "linear",
            None,
            true,
            Some("Ada"),
            &[("ENG", "Engineering"), ("OPS", "Operations")],
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    list_token,
                    CallEvent::Done(list(vec![linear], Vec::new(), json!({}))),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "issue-tracker-toggle-linear-first");
        assert!(
            cx.debug_bounds("issue-tracker-binding-linear-repo")
                .is_some()
        );
        click(cx, "issue-tracker-binding-linear-repo");
        assert!(cx.debug_bounds("issue-tracker-scope-repo-ENG").is_some());
        click(cx, "issue-tracker-scope-repo-ENG");
        let (bind_token, payload) = take_call(&calls, Call::IssueTrackersBindProject);
        assert_eq!(
            payload,
            json!({"projectId": "p1", "binding": {"tracker": "linear", "scope": "ENG"}})
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(bind_token, CallEvent::Done(Value::Null), cx);
            });
        });
        let (list_token, _) = take_call(&calls, Call::IssueTrackersList);
        let linear = tracker(
            "linear",
            None,
            true,
            Some("Ada"),
            &[("ENG", "Engineering"), ("OPS", "Operations")],
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    list_token,
                    CallEvent::Done(list(
                        vec![linear],
                        Vec::new(),
                        json!({"p1": {"tracker": "linear", "scope": "ENG"}}),
                    )),
                    cx,
                );
            });
        });
        draw(cx);
        let bound = cx.update(|_, cx| {
            panel.read(cx).tracker_bound_scopes(
                &AccountKey {
                    environment: "primary".to_owned(),
                    tracker: "linear".to_owned(),
                    account_id: None,
                },
                "repo",
                &["p1".to_owned()],
            )
        });
        assert_eq!(bound, vec!["ENG".to_owned()]);

        if cx.debug_bounds("issue-tracker-scope-repo-ENG").is_none() {
            click(cx, "issue-tracker-binding-linear-repo");
        }
        click(cx, "issue-tracker-scope-repo-ENG");
        let (_, payload) = take_call(&calls, Call::IssueTrackersBindProject);
        assert_eq!(payload, json!({"projectId": "p1", "binding": null}));
    }

    #[gpui::test]
    fn issue_tracker_add_account_uses_the_add_account_rpc(cx: &mut TestAppContext) {
        let permission = tracker_writer();
        let (panel, calls, ref mut cx) = open_panel(cx, permission);
        let (list_token, _) = take_call(&calls, Call::IssueTrackersList);
        let linear = tracker("linear", None, true, Some("Ada"), &[("ENG", "Engineering")]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    list_token,
                    CallEvent::Done(list(vec![linear], Vec::new(), json!({}))),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "issue-tracker-toggle-linear-first");
        assert!(cx.update(|_, cx| panel.read(cx).trackers.account_support.contains("primary")));
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).tracker_write_block("primary", cx)),
            None
        );
        click(cx, "issue-tracker-add-account");
        assert!(cx.update(|_, cx| {
            panel.read(cx).trackers.adding.contains(&AccountKey {
                environment: "primary".to_owned(),
                tracker: "linear".to_owned(),
                account_id: None,
            })
        }));
        draw(cx);
        assert!(cx.debug_bounds("issue-tracker-add-secret-linear").is_some());
        let form = key("linear", None, true);
        let secret = cx.update(|_, cx| {
            panel
                .read(cx)
                .trackers
                .forms
                .get(&form)
                .expect("add-account form")
                .secret
                .clone()
        });
        set_text(cx, &secret, "second-token");
        submit_input(cx, &secret);
        let (connect_token, payload) = take_call(&calls, Call::IssueTrackersConnect);
        assert_eq!(payload["tracker"], "linear");
        assert_eq!(payload["addAccount"], true);
        assert!(payload.get("accountId").is_none());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(connect_token, CallEvent::Done(json!({})), cx);
            });
        });
        let (list_token, _) = take_call(&calls, Call::IssueTrackersList);
        let first = tracker("linear", None, true, Some("Ada"), &[("ENG", "Engineering")]);
        let second = tracker(
            "linear",
            Some("second"),
            true,
            Some("Bob"),
            &[("OPS", "Operations")],
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    list_token,
                    CallEvent::Done(list(vec![first], vec![second], json!({}))),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("issue-tracker-toggle-linear-second")
                .is_some()
        );
        assert!(!cx.update(|_, cx| {
            panel
                .read(cx)
                .trackers
                .adding
                .contains(&key("linear", None, true).account)
        }));
    }

    #[gpui::test]
    fn issue_tracker_denial_and_stale_replies_leave_state_untouched(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = open_panel(cx, PermissionState::denied());
        assert!(!std::iter::from_fn(|| calls.try_recv().ok()).any(|action| {
            matches!(
                action,
                Action::Call {
                    call: Call::IssueTrackersList,
                    ..
                }
            )
        }));
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        scope.update(cx, |scope, cx| {
            scope.set_environment_permission(
                "primary",
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
                cx,
            );
        });
        draw(cx);
        let (first_token, _) = take_call(&calls, Call::IssueTrackersList);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.request_tracker_list("primary".to_owned(), cx);
            });
        });
        let (second_token, _) = take_call(&calls, Call::IssueTrackersList);
        let connected = tracker("linear", None, true, Some("New"), &[("ENG", "Engineering")]);
        let stale = tracker("linear", None, false, None, &[]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    second_token,
                    CallEvent::Done(list(vec![connected], Vec::new(), json!({}))),
                    cx,
                );
                panel.on_tracker_call(
                    first_token,
                    CallEvent::Done(list(vec![stale], Vec::new(), json!({}))),
                    cx,
                );
            });
        });
        draw(cx);
        let state = cx.update(|_, cx| panel.read(cx).trackers.environments.get("primary").cloned());
        assert_eq!(
            state
                .and_then(|state| state.data)
                .and_then(|list| list.trackers.0.first().cloned())
                .and_then(|tracker| tracker.account),
            Some("New".to_owned())
        );

        click(cx, "issue-tracker-toggle-linear-first");
        assert!(cx.debug_bounds("issue-tracker-add-account").is_some());
        click(cx, "issue-tracker-add-account");
        assert!(!cx.update(
            |_, cx| panel.read(cx).trackers.adding.contains(&AccountKey {
                environment: "primary".to_owned(),
                tracker: "linear".to_owned(),
                account_id: None,
            })
        ));
        assert!(calls.try_recv().is_err());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_issue_tracker_facts(
                    "primary".to_owned(),
                    true,
                    Some("Managed by Example.".to_owned()),
                    cx,
                );
                panel.connect_tracker(
                    key("linear", None, false),
                    Some("denied-token".to_owned()),
                    HashMap::new(),
                    cx,
                );
            });
        });
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn issue_tracker_state_stays_with_its_environment(cx: &mut TestAppContext) {
        let permission = tracker_writer();
        let linked = "linked-issue-trackers-test";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let mut data = scope_data(permission);
        data.environments.push(Environment {
            id: linked.to_owned(),
            label: "Linked".to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Laptop,
            connected: true,
            writable: true,
            permission: tracker_writer(),
        });
        data.projects[0].environments.push(linked.to_owned());
        let (panel, primary_calls, ref mut cx) =
            open_panel_with(cx, data, ScopeSearch::default().select_environment(linked));
        let (linked_token, _) = take_call(&linked_calls, Call::IssueTrackersList);
        let linked_tracker = tracker("linear", None, true, Some("Linked"), &[]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    linked_token,
                    CallEvent::Done(list(vec![linked_tracker], Vec::new(), json!({}))),
                    cx,
                );
            });
        });
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_scope(ScopeSearch::default().select_environment("primary"), cx);
            });
        });
        cx.run_until_parked();
        let (primary_token, _) = take_call(&primary_calls, Call::IssueTrackersList);
        let primary = tracker("jira", None, true, Some("Primary"), &[]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    primary_token,
                    CallEvent::Done(list(vec![primary], Vec::new(), json!({}))),
                    cx,
                );
            });
        });
        let (linked_account, primary_account) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let account = |environment: &str| {
                panel
                    .trackers
                    .environments
                    .get(environment)
                    .and_then(|state| state.data.as_ref())
                    .and_then(|list| list.trackers.0.first())
                    .and_then(|tracker| tracker.account.clone())
            };
            (account(linked), account("primary"))
        });
        assert_eq!(linked_account.as_deref(), Some("Linked"));
        assert_eq!(primary_account.as_deref(), Some("Primary"));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[test]
    fn account_bindings_stay_with_their_account() {
        let mut value = list(
            Vec::new(),
            Vec::new(),
            json!({"p1": {"tracker": "linear", "scope": "ENG"}}),
        );
        value["accountBindings"] = json!({
            "p2": {"tracker": "linear", "accountId": "second", "scope": "OPS"}
        });
        let list: ConnectionList = serde_json::from_value(value).expect("connection list");
        let bindings = merged_bindings(&list);
        let first = AccountKey {
            environment: "primary".to_owned(),
            tracker: "linear".to_owned(),
            account_id: None,
        };
        let second = AccountKey {
            account_id: Some("second".to_owned()),
            ..first.clone()
        };
        assert!(binding_is_for(&bindings["p1"], &first));
        assert!(!binding_is_for(&bindings["p1"], &second));
        assert!(!binding_is_for(&bindings["p2"], &first));
        assert!(binding_is_for(&bindings["p2"], &second));

        let binding = binding_for(
            &first,
            &["OPS".to_owned()],
            &["ENG".to_owned(), "OPS".to_owned()],
        )
        .expect("binding");
        assert_eq!(binding.scope, "OPS");
        assert_eq!(binding.additional_scopes, vec!["ENG".to_owned()]);
    }

    #[test]
    fn issue_tracker_rpc_payloads_decode_from_their_wire_shape() {
        let _: crate::wire::generated::AgentSessionsScanPayload =
            serde_json::from_value(json!({})).expect("list payload");
        let connect: crate::wire::generated::IssueTrackersConnectPayload =
            serde_json::from_value(json!({"tracker": "linear", "token": null}))
                .expect("connect payload");
        assert!(connect.token.is_none());
        let bind: crate::wire::generated::IssueTrackersBindProjectPayload =
            serde_json::from_value(json!({"projectId": "p1", "binding": null}))
                .expect("bind payload");
        assert!(bind.binding.is_none());
    }

    #[gpui::test]
    fn issue_tracker_labels_follow_a_runtime_language_switch(cx: &mut TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (panel, calls, ref mut cx) = open_panel(cx, tracker_writer());
        let (list_token, _) = take_call(&calls, Call::IssueTrackersList);
        let jira = tracker("jira", None, true, None, &[]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_tracker_call(
                    list_token,
                    CallEvent::Done(list(vec![jira], Vec::new(), json!({}))),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("issue-trackers-section-Issue trackers")
                .is_some()
        );
        assert!(
            cx.debug_bounds("issue-tracker-rejected-label-Credential rejected")
                .is_some()
        );

        let _german = crate::localization::test_locale("de");
        cx.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        draw(cx);
        assert!(
            cx.debug_bounds("issue-trackers-section-Issue-Tracker")
                .is_some()
        );
        assert!(
            cx.debug_bounds("issue-tracker-rejected-label-Anmeldedaten abgelehnt")
                .is_some()
        );
    }
}
