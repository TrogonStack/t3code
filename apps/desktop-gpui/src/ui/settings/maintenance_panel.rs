//! The Maintenance tab: `MaintenanceSettingsPanel` under the scope sentence. The panel owns its
//! server reads, optimistic writes and resets; the dialog drives it.

use super::add_to_machine::Notice;
use super::components::{group, reset_button_labeled, row, row_with_status_reset, section, switch};
use super::scope_pickers::ScopeBar;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::settings_labs::{Scope, ScopeData};
use crate::settings_maintenance::{self as maintenance, Reach, ServerConfig, ServerKey};
use crate::status::CallEvent;
use gpui::EventEmitter;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const CONTINUE_SUPPORT: &str =
    "All selected connected environments must support restart continuation.";

struct PendingWrite {
    environment: String,
    key: ServerKey,
    /// `None` is a project reset to the inherited value.
    requested: Option<bool>,
}

pub struct MaintenancePanel {
    actions: ActionSender,
    configs: HashMap<String, ServerConfig>,
    projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
    scope: Entity<ScopeBar>,
    active: bool,
    wide: bool,
    /// Server writes in flight; the displayed value is the base plus these in token order.
    pending: HashMap<u64, PendingWrite>,
    /// `server.getConfig` requests in flight, by token and environment.
    config_requests: HashMap<u64, String>,
    loading: HashSet<String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Notice> for MaintenancePanel {}

impl MaintenancePanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let observed = cx.observe(&scope, |this, _, cx| {
            this.refresh_configs(cx);
            cx.notify();
        });
        Self {
            actions,
            configs: HashMap::new(),
            projects: crate::settings_scheduled_tasks::ProjectsByEnvironment::new(),
            scope,
            active: false,
            wide: true,
            pending: HashMap::new(),
            config_requests: HashMap::new(),
            loading: HashSet::new(),
            _subscriptions: vec![observed],
        }
    }

    /// The tab only loads other environments' settings while it is on screen.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            if active {
                self.refresh_configs(cx);
            }
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.configs.is_empty()
            && self.pending.is_empty()
            && self.config_requests.is_empty()
            && self.loading.is_empty()
        {
            return;
        }
        self.configs.clear();
        self.pending.clear();
        self.config_requests.clear();
        self.loading.clear();
        cx.notify();
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub fn set_projects(
        &mut self,
        projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        if self.projects != projects {
            self.projects = projects;
            cx.notify();
        }
    }

    /// The attached environment's decoded `server.getConfig`.
    pub fn set_primary_config(&mut self, config: Option<ServerConfig>, cx: &mut Context<Self>) {
        let changed = match &config {
            Some(config) => self.configs.get("primary") != Some(config),
            None => self.configs.contains_key("primary"),
        };
        if let Some(config) = config {
            self.configs.insert("primary".to_owned(), config);
        } else {
            self.configs.remove("primary");
        }
        self.refresh_configs(cx);
        if changed {
            cx.notify();
        }
    }

    /// The scope data with `writable` meaning this app holds a write channel for the environment.
    fn writable_data(&self, cx: &App) -> ScopeData {
        let mut data = self.scope.read(cx).data().clone();
        for environment in &mut data.environments {
            environment.writable = environment.connected
                && (environment.id == "primary"
                    || crate::environments::sender(&environment.id).is_some());
        }
        data
    }

    fn sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn project_ids(&self, environment: &str, cx: &App) -> Vec<String> {
        let Some(project) = self.scope.read(cx).search().project.as_ref() else {
            return Vec::new();
        };
        self.projects
            .get(environment)
            .and_then(|projects| projects.get(project))
            .cloned()
            .unwrap_or_default()
    }

    fn refresh_configs(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let data = self.scope.read(cx).data().clone();
        let connected: HashSet<String> = data
            .environments
            .iter()
            .filter(|environment| environment.connected)
            .map(|environment| environment.id.clone())
            .collect();
        self.configs
            .retain(|id, _| id == "primary" || connected.contains(id));
        self.loading.retain(|id| connected.contains(id));
        for id in connected {
            if self.configs.contains_key(&id) || self.loading.contains(&id) {
                continue;
            }
            let Some(sender) = self.sender(&id) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::GetConfig,
                payload: serde_json::json!({}),
            };
            if sender.try_send(action).is_ok() {
                self.loading.insert(id.clone());
                self.config_requests.insert(token, id);
            }
        }
    }

    /// The outcome of a config read or a settings write.
    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if let Some(environment) = self.config_requests.remove(&token) {
            self.loading.remove(&environment);
            if let CallEvent::Done(config) = event {
                self.configs
                    .insert(environment, ServerConfig::from_config(&config));
            }
            cx.notify();
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        match event {
            CallEvent::Done(settings) => {
                if let Some(config) = self.configs.get_mut(&pending.environment) {
                    config.apply_settings(&settings);
                }
            }
            CallEvent::Failed(message) => self.report(&pending.environment, message, cx),
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn report(&mut self, environment: &str, message: String, cx: &mut Context<Self>) {
        let label = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| candidate.label.clone())
            .unwrap_or_else(|| environment.to_owned());
        let detail = if message.is_empty() {
            "An error occurred.".to_owned()
        } else {
            message
        };
        cx.emit(Notice {
            title: "Setting not saved".to_owned(),
            description: Some(format!("Could not save on {label}: {detail}")),
            error: true,
        });
    }

    /// The environments a write reaches, after the scope, capability data and loaded config.
    fn target_ids(&self, key: ServerKey, cx: &App) -> Result<Vec<String>, String> {
        let data = self.writable_data(cx);
        let scope = self.scope.read(cx);
        let search = scope.search();
        let resolved = crate::settings_labs::resolve(search, &data);
        let in_project = matches!(resolved, Scope::Project(_));
        let ids = match maintenance::reach(key, search, &data) {
            Reach::Inert(message) => return Err(message),
            Reach::Targets(ids) => ids,
        };
        if let Some(message) = maintenance::permission_block(&data, &ids) {
            return Err(message);
        }
        let project = search.project.clone();
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| {
                if !self.configs.contains_key(id) {
                    return false;
                }
                if in_project && key.project_scoped() {
                    project
                        .as_ref()
                        .and_then(|project| self.projects.get(id)?.get(project))
                        .is_some_and(|ids| !ids.is_empty())
                } else {
                    true
                }
            })
            .collect();
        if ids.is_empty() {
            return Err(if in_project {
                "Connect the selected checkouts, or update their environments, to save a project override."
                    .to_owned()
            } else {
                "Loading server settings…".to_owned()
            });
        }
        Ok(ids)
    }

    fn preferred(ids: &[String]) -> Option<String> {
        ids.iter()
            .find(|id| id.as_str() == "primary")
            .cloned()
            .or_else(|| ids.first().cloned())
    }

    /// The representative environment whose value the row shows.
    fn representative(&self, cx: &App) -> Option<String> {
        let data = self.writable_data(cx);
        let ids = match crate::settings_labs::resolve(self.scope.read(cx).search(), &data) {
            Scope::Unavailable(_) => return None,
            Scope::Environment(id) => vec![id],
            Scope::Project(ids) => ids,
            Scope::All => data
                .environments
                .iter()
                .filter(|environment| environment.connected)
                .map(|environment| environment.id.clone())
                .collect(),
        };
        Self::preferred(
            &ids.into_iter()
                .filter(|id| self.configs.contains_key(id))
                .collect::<Vec<_>>(),
        )
    }

    /// The value a row shows: the server's value with this tab's pending writes applied in order.
    fn displayed(&self, key: ServerKey, environment: &str, cx: &App) -> bool {
        let Some(config) = self.configs.get(environment) else {
            return key.default_value();
        };
        let in_project = matches!(
            crate::settings_labs::resolve(self.scope.read(cx).search(), &self.writable_data(cx)),
            Scope::Project(_)
        );
        let mut value = if in_project && key.project_scoped() {
            config.effective(key, &self.project_ids(environment, cx)).0
        } else {
            config.flags.get(key)
        };
        let mut pending: Vec<(u64, &PendingWrite)> = self
            .pending
            .iter()
            .filter(|(_, pending)| pending.environment == environment && pending.key == key)
            .map(|(token, pending)| (*token, pending))
            .collect();
        pending.sort_by_key(|(token, _)| *token);
        for (_, pending) in pending {
            value = match pending.requested {
                Some(requested) => requested,
                None => config.flags.get(key),
            };
        }
        value
    }

    fn managed_lock(&self, key: ServerKey, targets: &[String]) -> Option<String> {
        targets.iter().find_map(|id| {
            self.configs
                .get(id)
                .filter(|config| config.is_locked(key))
                .map(|config| config.managed_message())
        })
    }

    fn continuation_supported(&self, targets: &[String]) -> bool {
        targets.iter().all(|id| {
            self.configs
                .get(id)
                .is_some_and(|config| config.thread_restart_continuation)
        })
    }

    fn continuation_status(&self, cx: &App) -> Option<SharedString> {
        if !maintenance::has_server_targets(&self.writable_data(cx)) {
            return Some(SharedString::new_static(CONTINUE_SUPPORT));
        }
        match self.target_ids(ServerKey::ContinueThreadsAfterServerUpdate, cx) {
            Ok(targets) if !targets.is_empty() && self.continuation_supported(&targets) => None,
            _ => Some(SharedString::new_static(CONTINUE_SUPPORT)),
        }
    }

    fn toggle_server(&mut self, key: ServerKey, cx: &mut Context<Self>) {
        let Ok(targets) = self.target_ids(key, cx) else {
            return;
        };
        if self.managed_lock(key, &targets).is_some()
            || (key == ServerKey::ContinueThreadsAfterServerUpdate
                && !self.continuation_supported(&targets))
        {
            return;
        }
        let Some(representative) = Self::preferred(&targets) else {
            return;
        };
        let requested = !self.displayed(key, &representative, cx);
        let in_project = matches!(
            crate::settings_labs::resolve(self.scope.read(cx).search(), &self.writable_data(cx)),
            Scope::Project(_)
        );
        if in_project && key.project_scoped() {
            self.write_project(key, &targets, Some(requested), cx);
        } else {
            self.write_environment(key, &targets, requested, cx);
        }
    }

    fn reset_server(&mut self, key: ServerKey, cx: &mut Context<Self>) {
        let Ok(targets) = self.target_ids(key, cx) else {
            return;
        };
        if self.managed_lock(key, &targets).is_some()
            || (key == ServerKey::ContinueThreadsAfterServerUpdate
                && !self.continuation_supported(&targets))
        {
            return;
        }
        let in_project = matches!(
            crate::settings_labs::resolve(self.scope.read(cx).search(), &self.writable_data(cx)),
            Scope::Project(_)
        );
        if in_project && key.project_scoped() {
            self.write_project(key, &targets, None, cx);
        } else {
            self.write_environment(key, &targets, key.default_value(), cx);
        }
    }

    fn write_environment(
        &mut self,
        key: ServerKey,
        targets: &[String],
        value: bool,
        cx: &mut Context<Self>,
    ) {
        for environment in targets {
            let Some(sender) = self.sender(environment) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: key.patch(value),
            };
            if sender.try_send(action).is_ok() {
                self.pending.insert(
                    token,
                    PendingWrite {
                        environment: environment.clone(),
                        key,
                        requested: Some(value),
                    },
                );
            } else {
                self.report(environment, "the connection is unavailable.".to_owned(), cx);
            }
        }
        cx.notify();
    }

    fn write_project(
        &mut self,
        key: ServerKey,
        targets: &[String],
        value: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        for environment in targets {
            let project_ids = self.project_ids(environment, cx);
            if project_ids.is_empty() {
                continue;
            }
            let Some(config) = self.configs.get(environment) else {
                continue;
            };
            let payload =
                maintenance::project_patch(&config.project_entries(&project_ids), key, value);
            let Some(sender) = self.sender(environment) else {
                continue;
            };
            let token = maintenance::next_token();
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload,
            };
            if sender.try_send(action).is_ok() {
                self.pending.insert(
                    token,
                    PendingWrite {
                        environment: environment.clone(),
                        key,
                        requested: value,
                    },
                );
            } else {
                self.report(environment, "the connection is unavailable.".to_owned(), cx);
            }
        }
        cx.notify();
    }

    /// `SettingResetButton`: the environment default, or the inherited value for a project
    /// override, shown only while the row's value is not already that.
    fn reset_button(
        &self,
        id: &'static str,
        key: ServerKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let targets = self.target_ids(key, cx).ok()?;
        if targets.is_empty()
            || self.managed_lock(key, &targets).is_some()
            || (key == ServerKey::ContinueThreadsAfterServerUpdate
                && !self.continuation_supported(&targets))
        {
            return None;
        }
        let data = self.writable_data(cx);
        let scope = crate::settings_labs::resolve(self.scope.read(cx).search(), &data);
        let (label, visible) = match scope {
            Scope::Project(_) if !key.project_scoped() => return None,
            Scope::Project(_) => {
                let overridden = targets.iter().any(|environment| {
                    let ids = self.project_ids(environment, cx);
                    self.configs
                        .get(environment)
                        .is_some_and(|config| config.has_override(key, &ids))
                });
                ("Reset to inherited value", overridden)
            }
            _ => {
                let representative = Self::preferred(&targets)?;
                (
                    "Reset to default",
                    self.displayed(key, &representative, cx) != key.default_value(),
                )
            }
        };
        if !visible {
            return None;
        }
        let view = cx.entity();
        Some(reset_button_labeled(
            id,
            label,
            move |_, _, cx| {
                view.update(cx, |this, cx| this.reset_server(key, cx));
            },
            window,
            cx,
        ))
    }

    /// `ScopedSwitch`: inert, at half opacity under a tooltip, when the scope, capability or
    /// managed policy does not let this app write it.
    fn server_switch(
        &self,
        id: &'static str,
        key: ServerKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let checked = self
            .representative(cx)
            .map(|environment| self.displayed(key, &environment, cx))
            .unwrap_or_else(|| key.default_value());
        let reason = match self.target_ids(key, cx) {
            Err(message) => Some(message),
            Ok(targets) => self.managed_lock(key, &targets).or_else(|| {
                (key == ServerKey::ContinueThreadsAfterServerUpdate
                    && !self.continuation_supported(&targets))
                .then(|| CONTINUE_SUPPORT.to_owned())
            }),
        };
        match reason {
            None => switch(
                id,
                checked,
                Rc::new(move |_, cx| view.update(cx, |this, cx| this.toggle_server(key, cx))),
                window,
                cx,
            ),
            Some(message) => div()
                .id((id, 1usize))
                .opacity(0.5)
                .tooltip(tooltip(message))
                .child(switch(id, checked, Rc::new(|_, _| {}), window, cx))
                .into_any_element(),
        }
    }
}

impl Render for MaintenancePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.wide;
        let rows = |items: Vec<gpui::Div>| -> Vec<AnyElement> {
            items
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };
        let updates = group(
            rows(vec![
                row(
                    "Check provider versions",
                    "Check installed provider CLIs for newer available versions and fetch model catalog updates. When off, new models may not appear.",
                    self.reset_button(
                        "settings-provider-update-checks-reset",
                        ServerKey::EnableProviderUpdateChecks,
                        window,
                        cx,
                    ),
                    self.server_switch(
                        "settings-provider-update-checks",
                        ServerKey::EnableProviderUpdateChecks,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                row_with_status_reset(
                    "Continue threads after restarts",
                    "Automatically resume interrupted threads after an update, crash, or machine restart on the selected environments.",
                    self.continuation_status(cx),
                    self.reset_button(
                        "settings-continue-threads-reset",
                        ServerKey::ContinueThreadsAfterServerUpdate,
                        window,
                        cx,
                    ),
                    self.server_switch(
                        "settings-continue-threads-after-server-update",
                        ServerKey::ContinueThreadsAfterServerUpdate,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
            ]),
            cx,
        );
        let background = group(
            rows(vec![row(
                "Keep awake while agents work",
                "Stop the computer from going to sleep while agents are working, and let it sleep once they finish. Closing a laptop lid still puts it to sleep.",
                self.reset_button(
                    "settings-keep-awake-while-agents-work-reset",
                    ServerKey::KeepAwakeWhileAgentsWork,
                    window,
                    cx,
                ),
                self.server_switch(
                    "settings-keep-awake-while-agents-work",
                    ServerKey::KeepAwakeWhileAgentsWork,
                    window,
                    cx,
                ),
                wide,
                cx,
            )]),
            cx,
        );
        v_flex().w_full().gap_8().children(vec![
            section("Updates", updates),
            section("Background activity", background),
        ])
    }
}
