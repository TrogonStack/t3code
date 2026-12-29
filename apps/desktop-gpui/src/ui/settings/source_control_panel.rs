//! The Source control tab: the Repositories rows of `ProjectDefaultsSettings` (440-535), then
//! `SourceControlSettingsPanel` (SourceControlSettings.tsx:337-527) and
//! `SourceControlWritingSettingsSection` (SourceControlWritingSettings.tsx:88-615). The panel owns
//! its menus, text areas and requests; server-settings writes are optimistic and put back when
//! the call fails.

use super::components::{
    HoverHandler, KeyHandler, Menu, PickHandler, SelectTrigger, Toggle, disclosure, group,
    reset_button_labeled, scoped_switch, section, section_with_action, select_menu, switch,
};
use super::devices_panel::widgets::{Variant, button, icon_button, note, spinner, warning};
use super::model_chips::{ChipCtx, ChipHost, Chips, Slot};
use super::scope_inheritance::{Marker, marker_row_with};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::permissions::ScopeRequirement;
use crate::providers::{Catalog, Pick as ModelChoice, PickerInstance};
use crate::settings_labs::{Scope, ScopeSearch, resolve};
use crate::settings_provider_extras::{self as ext, ModelList};
use crate::settings_source_control::{
    self as sc, Badge, Discovery, Dot, Field, Item, MERGE_METHODS, STYLE_MODES,
    SourceControlConfig, Span,
};
use crate::status::CallEvent;
use gpui::{FocusHandle, KeyDownEvent, SharedString, Subscription};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

mod github_app;
mod hosts;
mod trackers;

/// One environment's slice of the scope, with the project ids it writes when the scope is a
/// project group.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ScopeTarget {
    environment: String,
    members: Vec<String>,
}

#[derive(Clone, Debug)]
struct PendingWrite {
    environment: String,
    previous: SourceControlConfig,
    generation: u64,
    /// A settings snapshot that arrived while the write was in flight.
    confirmed: Option<SourceControlConfig>,
}

#[derive(Clone, Debug)]
struct CachedModelList {
    config: String,
    models: ModelList,
}

/// `emerald-500` and `amber-500`, the `--success` and `--warning` tokens (index.css:1162-1165).
const SUCCESS: u32 = 0x10b981;
const WARNING: u32 = 0xf59e0b;
/// `max-w-2xl`.
const TEXT_AREA_MAX: f32 = 672.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Merge,
    Style,
}

impl Pick {
    fn index(self) -> usize {
        match self {
            Self::Merge => 0,
            Self::Style => 1,
        }
    }

    fn count(self) -> usize {
        match self {
            Self::Merge => MERGE_METHODS.len(),
            Self::Style => STYLE_MODES.len(),
        }
    }
}

pub struct SourceControlPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    wide: bool,
    time_format: TimeFormat,
    config: SourceControlConfig,
    projects: crate::settings_devices::ProjectIds,
    /// Each linked environment's settings, read through its own connection.
    configs: HashMap<String, SourceControlConfig>,
    /// Every environment's project ids, keyed by scope environment id.
    environment_projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
    /// Provider catalogs by scope environment id, for the model pickers.
    catalogs: HashMap<String, Catalog>,
    /// The primary environment's text targets, including configured text generators.
    text_targets: Vec<PickerInstance>,
    /// Linked text generators' models, fetched through the environment that owns them.
    text_models: HashMap<(String, String), CachedModelList>,
    /// Model-list requests in flight, with the config each one asked about.
    text_model_requests: HashMap<u64, (String, String, String)>,
    /// `GetConfig` requests in flight, by token and environment.
    config_requests: HashMap<u64, String>,
    /// Linked environments whose config this panel already asked for.
    config_attempted: HashSet<String>,
    /// Bumped whenever an environment's config is replaced, so a late write response cannot
    /// roll back a newer snapshot.
    generations: HashMap<String, u64>,
    chips: Chips,
    discovery: Option<Discovery>,
    scan_error: Option<String>,
    scan_token: Option<u64>,
    discovery_environment: Option<String>,
    host_error: Option<String>,
    requested: bool,
    /// Settings writes in flight, with the config to fall back to.
    pending: HashMap<u64, PendingWrite>,
    next_token: u64,
    menu: Option<(Pick, usize)>,
    triggers: [FocusHandle; 2],
    advanced_open: bool,
    /// Providers whose account name is showing.
    revealed: HashSet<usize>,
    custom: Entity<TextareaState>,
    review: Entity<TextareaState>,
    review_mixed: Entity<TextareaState>,
    all_instructions: Entity<TextareaState>,
    editing_all: bool,
    instruction_drafts: [Option<(ScopeSearch, String)>; 2],
    all_instructions_edited: bool,
    /// The trigger label and visibility the source control model rows ask the shared chips for.
    chip_label: Option<SharedString>,
    chip_preserves_current: bool,
    chip_shows_traits: bool,
    /// Providers whose details are open.
    expanded: HashSet<String>,
    hosts: hosts::HostForms,
    github_app: github_app::SignIns,
    /// Host writes in flight (also keyed in `pending`).
    host_writes: HashMap<u64, bool>,
    /// Secret checks in flight, with the field that asked.
    checks: HashMap<u64, Entity<super::secret_field::SecretField>>,
    /// Providers whose login names show in the details.
    reveal_accounts: HashSet<String>,
    /// The open account select: host and highlighted row.
    account_menu: Option<(String, usize)>,
    /// Standalone issue tracker accounts and project bindings, keyed by environment.
    trackers: trackers::TrackerPanel,
    _subscriptions: Vec<Subscription>,
}

/// What the scope bar says about the environment the tab inspects.
struct Ctx {
    environment_id: Option<String>,
    in_project: bool,
    members: Vec<String>,
    /// The environment the representative row reads its settings from.
    environment: Option<String>,
    /// Every connected environment the scope writes, with its own project ids.
    targets: Vec<ScopeTarget>,
    label: String,
    machine: crate::projects::MachineKind,
    connected: bool,
    /// `scope.environmentIds.length !== 1 && connectedEnvironments.length > 1`.
    aggregate: bool,
}

impl SourceControlPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let custom = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(
                    tr("Keep commit subjects under 60 characters. Keep pull request descriptions short and plain."),
                )
                .auto_grow(4, 4)
        });
        let review = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(
                    tr("Show service interfaces before implementations. Skip test files unless they change behavior. Keep summaries to two sentences."),
                )
                .auto_grow(4, 4)
        });
        let review_mixed = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(
                    "Mixed. Enter instructions to apply to all selected targets.",
                ))
                .auto_grow(4, 4)
        });
        let all_instructions = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(
                    "Write the instructions each selected environment should use.",
                ))
                .auto_grow(4, 4)
        });
        let (chips, _) = Chips::new(window, cx);
        let hosts = hosts::HostForms::new(window, cx);
        let mut subscriptions = vec![
            cx.observe(&scope, |this, _, cx| {
                this.sync_scope(cx);
                if this.requested {
                    this.ensure_scan(cx);
                }
                this.ensure_issue_trackers(cx);
                cx.notify();
            }),
            cx.subscribe_in(
                &custom,
                window,
                |this, input, event: &InputEvent, window, cx| {
                    this.instruction_event(Field::StyleInstructions, input, event, window, cx);
                },
            ),
            cx.subscribe_in(
                &review,
                window,
                |this, input, event: &InputEvent, window, cx| {
                    this.instruction_event(Field::ReviewInstructions, input, event, window, cx);
                },
            ),
            cx.subscribe_in(
                &review_mixed,
                window,
                |this, input, event: &InputEvent, window, cx| {
                    this.instruction_event(Field::ReviewInstructions, input, event, window, cx);
                },
            ),
            cx.subscribe_in(
                &all_instructions,
                window,
                |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.all_instructions_edited = true;
                        cx.notify();
                    }
                },
            ),
        ];
        subscriptions.extend(hosts.subscribe(window, cx));
        Self {
            actions,
            scope,
            wide: true,
            time_format: TimeFormat::Locale,
            config: SourceControlConfig::default(),
            projects: crate::settings_devices::ProjectIds::new(),
            configs: HashMap::new(),
            environment_projects: Default::default(),
            catalogs: HashMap::new(),
            text_targets: Vec::new(),
            text_models: HashMap::new(),
            text_model_requests: HashMap::new(),
            config_requests: HashMap::new(),
            config_attempted: HashSet::new(),
            generations: HashMap::new(),
            chips,
            discovery: None,
            scan_error: None,
            scan_token: None,
            discovery_environment: None,
            host_error: None,
            requested: false,
            pending: HashMap::new(),
            next_token: sc::TOKEN_BASE,
            menu: None,
            triggers: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            advanced_open: false,
            revealed: HashSet::new(),
            custom,
            review,
            review_mixed,
            all_instructions,
            editing_all: false,
            instruction_drafts: [None, None],
            all_instructions_edited: false,
            chip_label: None,
            chip_preserves_current: true,
            chip_shows_traits: true,
            expanded: HashSet::new(),
            hosts,
            github_app: github_app::SignIns::default(),
            host_writes: HashMap::new(),
            checks: HashMap::new(),
            reveal_accounts: HashSet::new(),
            account_menu: None,
            trackers: trackers::TrackerPanel::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub fn set_time_format(&mut self, format: TimeFormat, cx: &mut Context<Self>) {
        if self.time_format != format {
            self.time_format = format;
            cx.notify();
        }
    }

    /// The attached environment's settings and the projects that hold the overrides.
    pub fn set_data(
        &mut self,
        config: SourceControlConfig,
        projects: crate::settings_devices::ProjectIds,
        cx: &mut Context<Self>,
    ) {
        let mut changed = self.projects != projects;
        self.projects = projects;
        changed |= self.accept_config("primary", config, cx);
        self.ensure_scan(cx);
        self.ensure_issue_trackers(cx);
        if changed {
            cx.notify();
        }
    }

    /// Every environment's project ids, so a project group writes each checkout in its own
    /// environment with that environment's ids.
    pub fn set_environment_projects(
        &mut self,
        projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        if self.environment_projects != projects {
            self.trackers.projects = projects.clone();
            self.environment_projects = projects;
            cx.notify();
        }
    }

    /// The tracker-account capability and managed-policy state of one environment.
    pub fn set_issue_tracker_facts(
        &mut self,
        environment: String,
        accounts: bool,
        managed: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.trackers.set_facts(environment, accounts, managed);
        cx.notify();
    }

    /// The attached environment's provider catalog, for the model rows.
    pub fn set_catalog(&mut self, catalog: Option<Catalog>, cx: &mut Context<Self>) {
        let mut changed = false;
        match catalog {
            Some(catalog) => {
                let config = catalog.source_control().clone();
                if self.catalogs.get("primary") != Some(&catalog) {
                    self.catalogs.insert("primary".to_owned(), catalog);
                    changed = true;
                }
                changed |= self.accept_config("primary", config, cx);
            }
            None => changed |= self.catalogs.remove("primary").is_some(),
        }
        if changed {
            cx.notify();
        }
    }

    pub fn set_text_targets(&mut self, targets: Vec<PickerInstance>, cx: &mut Context<Self>) {
        if self.text_targets != targets {
            self.text_targets = targets;
            cx.notify();
        }
    }

    /// A linked environment's catalog and settings, delivered through its own connection.
    pub fn set_environment_catalog(
        &mut self,
        environment: String,
        catalog: Catalog,
        cx: &mut Context<Self>,
    ) {
        if !self.can_read_config(&environment, cx) {
            return;
        }
        let config = catalog.source_control().clone();
        let mut changed = self.catalogs.get(&environment) != Some(&catalog);
        self.catalogs.insert(environment.clone(), catalog);
        changed |= self.accept_config(&environment, config, cx);
        if changed {
            cx.notify();
        }
        self.ensure_text_models(&environment, cx);
    }

    pub fn set_linked_config(
        &mut self,
        environment: String,
        config: SourceControlConfig,
        cx: &mut Context<Self>,
    ) {
        if self.accept_config(&environment, config, cx) {
            cx.notify();
        }
        self.ensure_text_models(&environment, cx);
    }

    fn config_for(&self, environment: &str) -> Option<&SourceControlConfig> {
        if environment == "primary" {
            Some(&self.config)
        } else {
            self.configs.get(environment)
        }
    }

    fn config_for_mut(&mut self, environment: &str) -> Option<&mut SourceControlConfig> {
        if environment == "primary" {
            Some(&mut self.config)
        } else {
            self.configs.get_mut(environment)
        }
    }

    fn can_read_config(&self, environment: &str, cx: &App) -> bool {
        environment == "primary"
            || self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .any(|candidate| {
                    candidate.id == environment
                        && candidate.connected
                        && candidate
                            .permission
                            .grants(ScopeRequirement::OrchestrationRead)
                })
    }

    /// Takes a settings snapshot for one environment. A snapshot that arrives while a write is
    /// in flight is kept for when that write settles; a stale read cannot replace a newer one.
    fn accept_config(&mut self, environment: &str, config: SourceControlConfig, cx: &App) -> bool {
        if !self.can_read_config(environment, cx) {
            return false;
        }
        self.config_requests
            .retain(|_, pending| pending != environment);
        if let Some(pending) = self
            .pending
            .values_mut()
            .find(|pending| pending.environment == environment)
        {
            if pending.confirmed.as_ref() != Some(&config) {
                pending.confirmed = Some(config);
            }
            return false;
        }
        let current = if environment == "primary" {
            Some(&mut self.config)
        } else {
            Some(self.configs.entry(environment.to_owned()).or_default())
        };
        let Some(current) = current else {
            return false;
        };
        if *current == config {
            return false;
        }
        *current = config;
        *self.generations.entry(environment.to_owned()).or_default() += 1;
        true
    }

    fn bump_generation(&mut self, environment: &str) {
        *self.generations.entry(environment.to_owned()).or_default() += 1;
    }

    fn generation(&self, environment: &str) -> u64 {
        self.generations
            .get(environment)
            .copied()
            .unwrap_or_default()
    }

    /// Reads a linked environment's settings through its own connection when it enters scope.
    fn sync_scope(&mut self, cx: &mut Context<Self>) {
        let data = self.scope.read(cx).data().clone();
        let can_read = |id: &str| {
            data.environments.iter().any(|environment| {
                environment.id == id
                    && environment.connected
                    && environment
                        .permission
                        .grants(ScopeRequirement::OrchestrationRead)
            })
        };
        self.github_app.retain(|id| {
            can_read(id)
                && data.environments.iter().any(|entry| {
                    entry.id == id && entry.permission.grants(ScopeRequirement::SettingsWrite)
                })
        });
        self.configs.retain(|id, _| can_read(id));
        self.catalogs
            .retain(|id, _| id == "primary" || can_read(id));
        self.text_models
            .retain(|(id, _), _| id == "primary" || can_read(id));
        self.text_model_requests
            .retain(|_, (id, _, _)| id == "primary" || can_read(id));
        self.config_attempted.retain(|id| can_read(id));
        self.config_requests.retain(|_, id| can_read(id));
        self.pending.retain(|_, pending| {
            pending.environment == "primary" || can_read(&pending.environment)
        });
        self.host_writes
            .retain(|token, _| self.pending.contains_key(token));
        for environment in self.selected_environment_ids(cx) {
            if environment == "primary"
                || self.configs.contains_key(&environment)
                || self.config_attempted.contains(&environment)
                || self.config_requests.values().any(|id| id == &environment)
                || !can_read(&environment)
            {
                continue;
            }
            let Some(sender) = self.sender_for(&environment) else {
                continue;
            };
            let token = self.next_token;
            self.next_token += 1;
            let action = Action::Call {
                token,
                call: Call::GetConfig,
                payload: json!({}),
            };
            if sender.try_send(action).is_ok() {
                self.config_attempted.insert(environment.clone());
                self.config_requests.insert(token, environment);
            }
        }
        for environment in self.selected_environment_ids(cx) {
            self.ensure_text_models(&environment, cx);
        }
    }

    fn selected_environment_ids(&self, cx: &App) -> Vec<String> {
        let scope = self.scope.read(cx);
        match resolve(scope.search(), scope.data()) {
            Scope::All => scope
                .data()
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
            Scope::Environment(id) => vec![id],
            Scope::Project(ids) => ids,
            Scope::Unavailable(_) => Vec::new(),
        }
    }

    fn sender_for(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn member_ids_for(&self, environment: &str, project: &str) -> Vec<String> {
        if environment == "primary" {
            self.projects.get(project).cloned().unwrap_or_default()
        } else {
            self.environment_projects
                .get(environment)
                .and_then(|projects| projects.get(project))
                .cloned()
                .unwrap_or_default()
        }
    }

    /// Every connected environment the scope writes, with that environment's own project ids.
    fn scope_targets(&self, cx: &App) -> Vec<ScopeTarget> {
        let scope = self.scope.read(cx);
        let (search, data) = (scope.search(), scope.data());
        let resolved = resolve(search, data);
        let ids = match &resolved {
            Scope::All => data
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
            Scope::Environment(id) => vec![id.clone()],
            Scope::Project(ids) => ids.clone(),
            Scope::Unavailable(_) => Vec::new(),
        };
        let mut targets = Vec::new();
        for environment in ids {
            let Some(entry) = data
                .environments
                .iter()
                .find(|entry| entry.id == environment)
            else {
                continue;
            };
            if !entry.connected || self.config_for(&environment).is_none() {
                continue;
            }
            let members = match &resolved {
                Scope::Project(_) => {
                    self.member_ids_for(&environment, search.project.as_deref().unwrap_or_default())
                }
                _ => Vec::new(),
            };
            if matches!(resolved, Scope::Project(_)) && members.is_empty() {
                continue;
            }
            targets.push(ScopeTarget {
                environment,
                members,
            });
        }
        targets
    }

    fn representative_target_from<'a>(
        &self,
        targets: &'a [ScopeTarget],
    ) -> Option<&'a ScopeTarget> {
        targets
            .iter()
            .find(|target| target.environment == "primary")
            .or_else(|| targets.first())
    }

    fn representative_target<'a>(&self, ctx: &'a Ctx) -> Option<&'a ScopeTarget> {
        self.representative_target_from(&ctx.targets)
    }

    fn target_value(&self, field: Field, target: &ScopeTarget, in_project: bool) -> Value {
        self.config_for(&target.environment)
            .map(|config| config.effective(field, &target.members, in_project))
            .unwrap_or_else(|| field.default_value())
    }

    fn value(&self, field: Field, ctx: &Ctx) -> Value {
        self.representative_target(ctx).map_or_else(
            || field.default_value(),
            |target| self.target_value(field, target, ctx.in_project),
        )
    }

    fn text(&self, field: Field, ctx: &Ctx) -> String {
        self.value(field, ctx)
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    fn mixed_fields(&self, fields: &[Field], ctx: &Ctx) -> bool {
        let mut values = ctx.targets.iter().map(|target| {
            fields
                .iter()
                .map(|field| self.target_value(*field, target, ctx.in_project))
                .collect::<Vec<_>>()
        });
        let Some(first) = values.next() else {
            return false;
        };
        values.any(|value| value != first)
    }

    fn mixed(&self, field: Field, ctx: &Ctx) -> bool {
        self.mixed_fields(std::slice::from_ref(&field), ctx)
    }

    fn write_targets(
        &self,
        fields: &[Field],
        ctx: &Ctx,
        cx: &App,
    ) -> Result<Vec<ScopeTarget>, String> {
        let scope = self.scope.read(cx);
        let resolved = resolve(scope.search(), scope.data());
        if let Scope::Unavailable(message) = &resolved {
            return Err((*message).to_owned());
        }
        if ctx.in_project && fields.iter().any(|field| !field.project_scoped()) {
            return Err(crate::localization::settings_text(
                "Environment-wide setting. Select an environment to change it.",
            ));
        }
        if matches!(resolved, Scope::Environment(_))
            && !scope
                .data()
                .environments
                .iter()
                .find(|environment| Some(&environment.id) == ctx.environment.as_ref())
                .is_some_and(|environment| environment.connected)
        {
            return Err(crate::localization::settings_text(
                "Reconnect the selected environment to change this setting.",
            ));
        }
        if ctx.targets.is_empty() {
            return Err(if ctx.in_project {
                crate::localization::settings_text(
                    "Connect the selected checkouts, or update their environments, to save a project override.",
                )
            } else {
                crate::localization::settings_text(
                    "Reconnect the selected environment to change this setting.",
                )
            });
        }
        let mut data = scope.data().clone();
        for environment in &mut data.environments {
            environment.writable = environment.connected
                && (environment.id == "primary"
                    || crate::environments::sender(&environment.id).is_some());
        }
        let ids: Vec<String> = ctx
            .targets
            .iter()
            .map(|target| target.environment.clone())
            .collect();
        let selected = self.selected_environment_ids(cx);
        if let Some(environment) = data.environments.iter().find(|entry| {
            entry.connected && selected.contains(&entry.id) && !ids.contains(&entry.id)
        }) {
            return Err(format!(
                "Waiting for source control settings from {}.",
                environment.label
            ));
        }
        for id in &ids {
            let environment = data
                .environments
                .iter()
                .find(|environment| &environment.id == id);
            if let Some(environment) = environment
                && !environment.writable
            {
                return Err(format!(
                    "Settings of {} cannot be changed from this app yet.",
                    environment.label
                ));
            }
        }
        if let Some(message) = crate::settings_maintenance::permission_block(&data, &ids) {
            return Err(message);
        }
        if self
            .pending
            .values()
            .any(|pending| ids.contains(&pending.environment))
        {
            return Err("Saving source control settings…".to_owned());
        }
        Ok(ctx.targets.clone())
    }

    fn host_config(&self, cx: &App) -> Option<&SourceControlConfig> {
        let environment = self.ctx(cx).environment?;
        (self.discovery_environment.as_ref() == Some(&environment))
            .then(|| self.config_for(&environment))
            .flatten()
    }

    fn host_write_block(&self, cx: &App) -> Option<String> {
        let Some(environment) = self.ctx(cx).environment else {
            return Some("Connect an environment to edit source control settings.".into());
        };
        let data = self.scope.read(cx).data();
        let Some(entry) = data
            .environments
            .iter()
            .find(|entry| entry.id == environment)
        else {
            return Some("Connect an environment to edit source control settings.".into());
        };
        if !entry.connected || !entry.writable || self.host_config(cx).is_none() {
            return Some(format!(
                "Source control settings for {} are unavailable.",
                entry.label
            ));
        }
        if let Some(message) =
            crate::settings_maintenance::permission_block(data, &[environment.clone()])
        {
            return Some(message);
        }
        if self
            .pending
            .values()
            .any(|pending| pending.environment == environment)
        {
            return Some("Saving source control settings…".into());
        }
        None
    }

    fn write_host_setting(
        &mut self,
        patch: Value,
        apply: impl FnOnce(&mut SourceControlConfig),
        rescan: bool,
        cx: &mut Context<Self>,
    ) {
        if self.host_write_block(cx).is_some() {
            return;
        }
        let Some(environment) = self.discovery_environment.clone() else {
            return;
        };
        let Some(sender) = self.sender_for(&environment) else {
            return;
        };
        let Some(previous) = self.config_for(&environment).cloned() else {
            return;
        };
        let token = self.next_token;
        self.next_token += 1;
        self.host_error = None;
        if sender
            .try_send(Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: patch,
            })
            .is_ok()
        {
            if let Some(config) = self.config_for_mut(&environment) {
                apply(config);
            }
            self.pending.insert(
                token,
                PendingWrite {
                    generation: self.generation(&environment),
                    environment,
                    previous,
                    confirmed: None,
                },
            );
            self.host_writes.insert(token, rescan);
        } else {
            self.host_error =
                Some(crate::localization::settings_text("Could not reach the server.").into());
        }
        cx.notify();
    }

    /// The selected scope's write targets, or `None` when the control should be inert.
    fn gate(&self, field: Field, cx: &App) -> Option<String> {
        let ctx = self.ctx(cx);
        self.write_targets(std::slice::from_ref(&field), &ctx, cx)
            .err()
    }

    /// An optimistic settings write to every environment the scope selects, each from its own
    /// settings so a patch never carries another environment's values.
    fn write(&mut self, changes: Vec<(Field, Option<Value>)>, cx: &mut Context<Self>) {
        let ctx = self.ctx(cx);
        let Ok(targets) = self.write_targets(
            &changes.iter().map(|(field, _)| *field).collect::<Vec<_>>(),
            &ctx,
            cx,
        ) else {
            return;
        };
        for (field, value) in &changes {
            if matches!(field, Field::WriterModel | Field::ReviewModel)
                && let Some(choice) = value.as_ref().and_then(Self::selection_choice)
            {
                let instances = self.scoped_model_instances(*field, &ctx);
                if !instances.iter().any(|instance| {
                    instance.instance_id == choice.instance_id
                        && instance.unavailable.is_none()
                        && instance
                            .models
                            .iter()
                            .any(|model| model.slug == choice.model)
                }) {
                    return;
                }
            }
        }
        for target in targets {
            let Some(previous) = self.config_for(&target.environment).cloned() else {
                continue;
            };
            let Some(sender) = self.sender_for(&target.environment) else {
                continue;
            };
            let members = ctx.in_project.then_some(target.members.as_slice());
            let patch = previous.patch(&changes, members);
            let token = self.next_token;
            self.next_token += 1;
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: patch,
            };
            if let Some(config) = self.config_for_mut(&target.environment) {
                config.apply(&changes, members);
            }
            if sender.try_send(action).is_ok() {
                self.pending.insert(
                    token,
                    PendingWrite {
                        environment: target.environment.clone(),
                        previous,
                        generation: self.generation(&target.environment),
                        confirmed: None,
                    },
                );
            } else if let Some(config) = self.config_for_mut(&target.environment) {
                *config = previous;
            }
        }
        cx.notify();
    }

    fn reset_fields(&mut self, fields: Vec<Field>, cx: &mut Context<Self>) {
        let ctx = self.ctx(cx);
        if ctx.in_project {
            let mut changes = Vec::new();
            for field in fields {
                if field.sub().is_some() {
                    for style in [
                        Field::StyleMode,
                        Field::StyleInstructions,
                        Field::FollowTemplates,
                    ] {
                        if !changes.contains(&style) {
                            changes.push(style);
                        }
                    }
                } else if !changes.contains(&field) {
                    changes.push(field);
                }
            }
            self.write(changes.into_iter().map(|field| (field, None)).collect(), cx);
        } else {
            self.write(fields.into_iter().map(|field| (field, None)).collect(), cx);
        }
    }

    fn instruction_event(
        &mut self,
        field: Field,
        input: &Entity<TextareaState>,
        event: &InputEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let index = usize::from(field == Field::ReviewInstructions);
        match event {
            InputEvent::Change if input.read(cx).focus_handle(cx).is_focused(window) => {
                let scope = self.scope.read(cx).search().clone();
                let text = input.read(cx).value().trim().to_owned();
                self.instruction_drafts[index] = Some((scope, text));
            }
            InputEvent::Blur => {
                let Some((scope, value)) = self.instruction_drafts[index].take() else {
                    return;
                };
                if &scope != self.scope.read(cx).search() {
                    return;
                }
                let ctx = self.ctx(cx);
                if self.mixed(field, &ctx) || value != self.text(field, &ctx) {
                    self.write(vec![(field, Some(json!(value)))], cx);
                }
            }
            _ => {}
        }
    }

    /// Puts the setting's text into an unfocused text area, as the web's `key` remount does.
    fn sync_inputs(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) {
        let review_mixed = self.mixed(Field::ReviewInstructions, ctx);
        let review_input = if review_mixed {
            &self.review_mixed
        } else {
            &self.review
        };
        for (index, (input, field)) in [
            (&self.custom, Field::StyleInstructions),
            (review_input, Field::ReviewInstructions),
        ]
        .into_iter()
        .enumerate()
        {
            if self.instruction_drafts[index]
                .as_ref()
                .is_some_and(|(scope, _)| scope == self.scope.read(cx).search())
            {
                continue;
            }
            let want = if field == Field::ReviewInstructions && review_mixed {
                String::new()
            } else {
                self.text(field, ctx)
            };
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            if !focused && input.read(cx).value().as_ref() != want.as_str() {
                input.update(cx, |state, cx| state.set_value(want, window, cx));
            }
        }
    }

    fn open_menu(&mut self, pick: Pick, selected: usize, cx: &mut Context<Self>) {
        self.menu = Some((pick, selected));
        cx.notify();
    }

    fn pick(&mut self, pick: Pick, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Merge => self.write(vec![(Field::MergeMethod, Some(sc::merge_value(index)))], cx),
            Pick::Style => {
                let ctx = self.ctx(cx);
                let mut changes = vec![(Field::StyleMode, Some(json!(STYLE_MODES[index].0)))];
                if !self.mixed_fields(&[Field::StyleMode, Field::StyleInstructions], &ctx)
                    && self.text(Field::StyleMode, &ctx) == "custom"
                {
                    let text = self.custom.read(cx).value().trim().to_owned();
                    changes.push((Field::StyleInstructions, Some(json!(text))));
                }
                self.write(changes, cx);
            }
        }
        self.close_menu(window, cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pick, highlighted)) = self.menu else {
            return;
        };
        let count = pick.count();
        let next = match event.keystroke.key.as_str() {
            "down" => (highlighted + 1) % count,
            "up" => (highlighted + count - 1) % count,
            "home" => 0,
            "end" => count - 1,
            "enter" | "space" => {
                self.pick(pick, highlighted, window, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.menu = Some((pick, next));
        cx.stop_propagation();
        cx.notify();
    }

    /// A control that ignores the pointer, half transparent under the reason as its tooltip.
    fn inert(id: &'static str, why: Option<String>, control: AnyElement) -> AnyElement {
        match why {
            None => control,
            Some(why) => div()
                .id((id, 1usize))
                .opacity(0.5)
                .tooltip(tooltip(why))
                .child(control)
                .into_any_element(),
        }
    }

    fn marker(&self, id: &'static str, field: Field, ctx: &Ctx) -> Marker {
        let project = self.representative_target(ctx).and_then(|target| {
            self.config_for(&target.environment)
                .and_then(|config| config.project_override(field, &target.members))
        });
        let environment_set = self
            .representative_target(ctx)
            .and_then(|target| self.config_for(&target.environment))
            .is_some_and(|config| config.environment_set(field));
        let (state, summary) = sc::inheritance(
            field,
            ctx.in_project,
            project.is_some(),
            environment_set,
            &ctx.label,
        );
        Marker {
            id,
            state,
            summary,
            layers: sc::layers(
                field,
                &ctx.label,
                ctx.in_project,
                project.as_ref(),
                self.config_for(ctx.environment.as_deref().unwrap_or("primary"))
                    .unwrap_or(&self.config),
            ),
            machine: ctx.machine,
            environment: ctx.label.clone(),
            groups: Vec::new(),
        }
    }
    /// Closes menus and scans again, as the settings page opens.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        let _ = self.chips.close();
        self.advanced_open = false;
        self.editing_all = false;
        self.instruction_drafts = [None, None];
        self.all_instructions_edited = false;
        self.revealed.clear();
        self.expanded.clear();
        self.reveal_accounts.clear();
        self.account_menu = None;
        self.trackers.close_menu();
        self.requested = false;
        self.config_attempted.clear();
        self.text_models.clear();
        self.text_model_requests.clear();
        self.sync_scope(cx);
        self.ensure_scan(cx);
        self.ensure_issue_trackers(cx);
        cx.notify();
    }

    /// Closes an open menu; returns whether there was one, so Escape stops there.
    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.account_menu.take().is_some() {
            cx.notify();
            return true;
        }
        if self.trackers.close_menu() || self.chips.close() {
            cx.notify();
            return true;
        }
        let mut closed = false;
        for (_, _, field) in self.hosts.secrets() {
            closed |= field.update(cx, |field, cx| field.close_menu(cx));
        }
        if closed {
            return true;
        }
        let Some((pick, _)) = self.menu.take() else {
            return false;
        };
        window.focus(&self.triggers[pick.index()], cx);
        cx.notify();
        true
    }

    /// The first scan of an open page, once an environment is connected.
    fn ensure_scan(&mut self, cx: &mut Context<Self>) {
        let ctx = self.ctx(cx);
        let target = ctx.environment.filter(|id| {
            ctx.connected
                && self.scope.read(cx).data().environments.iter().any(|entry| {
                    &entry.id == id && entry.permission.grants(ScopeRequirement::OrchestrationRead)
                })
        });
        if self.discovery_environment != target {
            self.discovery_environment = target;
            self.requested = false;
            self.scan_token = None;
            self.scan_error = None;
            self.host_error = None;
            self.discovery = None;
            self.expanded.clear();
            self.account_menu = None;
            self.revealed.clear();
            self.reveal_accounts.clear();
        }
        if !self.requested {
            self.scan(cx);
        }
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        let Some(sender) = self
            .discovery_environment
            .as_deref()
            .and_then(|id| self.sender_for(id))
        else {
            return;
        };
        if self.scan_token.is_some() {
            return;
        }
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call: Call::DiscoverSourceControl,
            payload: json!({}),
        };
        self.requested = true;
        if sender.try_send(action).is_ok() {
            self.scan_token = Some(token);
            self.scan_error = None;
        } else {
            self.scan_error = Some("Could not reach the selected environment.".into());
        }
        cx.notify();
    }

    /// The outcome of a scan or of a write.
    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if self.on_tracker_call(token, event.clone(), cx) {
            return;
        }
        if self.checks.contains_key(&token) {
            self.checked(token, event, cx);
            return;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if self.on_github_sign_in_call(token, &event, cx) {
            return;
        }
        if let Some((environment, id, config)) = self.text_model_requests.remove(&token) {
            let models = match event {
                CallEvent::Done(value) => ModelList::Loaded(ext::parse_models(&value)),
                CallEvent::Failed(message) => ModelList::Failed(message),
                CallEvent::Progress(_) => return,
            };
            if let Some(cached) = self.text_models.get_mut(&(environment, id))
                && cached.config == config
            {
                cached.models = models;
            }
            cx.notify();
            return;
        }
        if self
            .chips
            .settled(token, matches!(event, CallEvent::Failed(_)))
        {
            cx.notify();
            return;
        }
        if self.scan_token == Some(token) {
            self.scan_token = None;
            match event {
                CallEvent::Done(value) => {
                    self.discovery = Some(Discovery::parse(&value));
                    self.scan_error = None;
                }
                CallEvent::Failed(message) => self.scan_error = Some(message),
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if let Some(environment) = self.config_requests.remove(&token) {
            if let CallEvent::Done(value) = event {
                match Catalog::decode(value.clone()) {
                    Ok(catalog) => self.set_environment_catalog(environment, catalog, cx),
                    Err(_) => {
                        let config = SourceControlConfig::from_settings(&value["settings"]);
                        self.accept_config(&environment, config, cx);
                    }
                }
            }
            cx.notify();
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        let failed = match event {
            CallEvent::Failed(message) => Some(message),
            _ => None,
        };
        let host_write = self.host_writes.remove(&token);
        if let Some(confirmed) = pending.confirmed {
            if let Some(config) = self.config_for_mut(&pending.environment) {
                *config = confirmed;
            }
            self.bump_generation(&pending.environment);
        } else if failed.is_some() && self.generation(&pending.environment) == pending.generation {
            if let Some(config) = self.config_for_mut(&pending.environment) {
                *config = pending.previous;
            }
            self.bump_generation(&pending.environment);
        }
        if let Some(rescan) = host_write
            && self.discovery_environment.as_deref() == Some(pending.environment.as_str())
        {
            self.host_error = failed;
            if self.host_error.is_none() && rescan {
                self.scan_token = None;
                self.scan(cx);
            }
        }
        cx.notify();
    }

    fn ctx(&self, cx: &App) -> Ctx {
        let scope = self.scope.read(cx);
        let (search, data) = (scope.search(), scope.data());
        let resolved = resolve(search, data);
        let targets = self.scope_targets(cx);
        let representative = self.representative_target_from(&targets);
        let selected = match &resolved {
            Scope::Environment(id) => data.environments.iter().find(|e| &e.id == id),
            _ => None,
        };
        let environment = representative
            .and_then(|target| {
                data.environments
                    .iter()
                    .find(|entry| entry.id == target.environment)
            })
            .or(selected)
            .or_else(|| data.environments.iter().find(|e| e.connected && e.writable))
            .or_else(|| data.environments.iter().find(|e| e.connected))
            .or(data.environments.first());
        let connected = data.environments.iter().filter(|e| e.connected).count();
        Ctx {
            environment_id: environment.map(|environment| environment.id.clone()),
            in_project: matches!(resolved, Scope::Project(_)),
            members: representative
                .map(|target| target.members.clone())
                .or_else(|| {
                    search
                        .project
                        .as_ref()
                        .and_then(|key| self.projects.get(key))
                        .cloned()
                })
                .unwrap_or_default(),
            environment: representative
                .map(|target| target.environment.clone())
                .or_else(|| environment.map(|entry| entry.id.clone())),
            targets,
            label: environment.map_or_else(|| "Environment".to_owned(), |e| e.label.clone()),
            machine: environment.map_or(crate::projects::MachineKind::Desktop, |e| e.machine),
            connected: environment.is_some_and(|e| e.connected),
            aggregate: !matches!(resolved, Scope::Environment(_)) && connected > 1,
        }
    }

    /// `SettingResetButton`: shown while any of the fields holds a value of its own.
    fn reset(
        &self,
        id: &'static str,
        tooltip: &'static str,
        fields: &[Field],
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let style = fields.iter().any(|field| field.sub().is_some());
        let dirty = if ctx.in_project {
            ctx.targets.iter().any(|target| {
                let Some(config) = self.config_for(&target.environment) else {
                    return false;
                };
                if style {
                    config
                        .project_override(Field::StyleMode, &target.members)
                        .is_some()
                        || config
                            .project_override(Field::StyleInstructions, &target.members)
                            .is_some()
                        || config
                            .project_override(Field::FollowTemplates, &target.members)
                            .is_some()
                } else {
                    fields.iter().any(|field| {
                        field.project_scoped()
                            && config.project_override(*field, &target.members).is_some()
                    })
                }
            })
        } else if style {
            ctx.targets.iter().any(|target| {
                fields
                    .iter()
                    .any(|field| self.target_value(*field, target, false) != field.default_value())
            })
        } else {
            let target = self.representative_target(ctx);
            fields.iter().any(|field| {
                target
                    .and_then(|target| self.config_for(&target.environment))
                    .is_some_and(|config| config.environment_set(*field))
            })
        };
        if !dirty || self.gate(fields[0], cx).is_some() {
            return None;
        }
        let view = cx.entity();
        let fields = fields.to_vec();
        Some(reset_button_labeled(
            id,
            tooltip,
            move |_, _, cx| {
                let fields = fields.clone();
                view.update(cx, |this, cx| this.reset_fields(fields, cx))
            },
            window,
            cx,
        ))
    }

    fn flag(
        &self,
        id: &'static str,
        field: Field,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let checked = self.value(field, ctx).as_bool().unwrap_or(false);
        let why = self.gate(field, cx);
        let view = cx.entity();
        let toggle: Toggle = if why.is_some() {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.write(vec![(field, Some(json!(!checked)))], cx)
                })
            })
        };
        let control = Self::inert(id, why, switch(id, checked, toggle, window, cx));
        div()
            .debug_selector(|| id.to_owned())
            .child(control)
            .into_any_element()
    }

    /// A switch whose thumb centers when the selected targets disagree, like the web's `mixed`.
    fn flag_mixed(
        &self,
        id: &'static str,
        field: Field,
        mixed: bool,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let checked = !mixed && self.value(field, ctx).as_bool().unwrap_or(false);
        let state = if mixed { None } else { Some(checked) };
        let why = self.gate(field, cx);
        let view = cx.entity();
        let toggle: Toggle = if why.is_some() {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.write(vec![(field, Some(json!(!checked)))], cx)
                })
            })
        };
        let control = Self::inert(id, why, scoped_switch(id, state, toggle, window, cx));
        div()
            .debug_selector(|| id.to_owned())
            .child(control)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn setting(
        &self,
        id: &'static str,
        title: &'static str,
        description: impl IntoElement,
        field: Field,
        reset: Option<AnyElement>,
        control: AnyElement,
        preview: Option<AnyElement>,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        marker_row_with(
            id,
            tr(title),
            description,
            Some(self.marker(marker_id(id), field, ctx)),
            reset,
            control,
            preview,
            self.wide,
            window,
            cx,
        )
        .into_any_element()
    }

    /// `Select` (select.tsx) over a `Popover`, as the Labs tab builds it.
    fn select(
        &self,
        pick: Pick,
        selected: usize,
        width: f32,
        why: Option<String>,
        mixed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, popover, labels): (&'static str, &'static str, Vec<String>) = match pick {
            Pick::Merge => (
                "settings-merge-method",
                "settings-merge-method-select",
                MERGE_METHODS.iter().map(|(_, label)| tr(label)).collect(),
            ),
            Pick::Style => (
                "settings-source-control-writing-style",
                "settings-source-control-writing-style-select",
                STYLE_MODES.iter().map(|(_, label)| tr(label)).collect(),
            ),
        };
        let view = cx.entity();
        let on_key: KeyHandler = {
            let view = view.clone();
            Rc::new(move |event, _, cx| {
                if matches!(
                    event.keystroke.key.as_str(),
                    "enter" | "space" | "down" | "up"
                ) {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| this.open_menu(pick, selected, cx));
                }
            })
        };
        let label: SharedString = if mixed {
            tr("Mixed").into()
        } else {
            labels[selected].clone().into()
        };
        let trigger = SelectTrigger::new(
            id,
            label,
            width,
            self.triggers[pick.index()].clone(),
            on_key,
        )
        .debug_id(id);
        if why.is_some() {
            return Self::inert(id, why, trigger.into_any_element());
        }
        let open = self.menu.is_some_and(|(current, _)| current == pick);
        let highlighted = self
            .menu
            .filter(|(current, _)| *current == pick)
            .map_or(usize::MAX, |(_, index)| index);
        let on_pick: PickHandler = {
            let view = view.clone();
            Rc::new(move |index, window, cx| {
                view.update(cx, |this, cx| this.pick(pick, index, window, cx))
            })
        };
        let on_hover: HoverHandler = {
            let view = view.clone();
            Rc::new(move |index, cx| {
                view.update(cx, |this, cx| {
                    if this
                        .menu
                        .is_some_and(|(p, current)| p == pick && current != index)
                    {
                        this.menu = Some((pick, index));
                        cx.notify();
                    }
                })
            })
        };
        Popover::new(popover)
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |opened, window, cx| {
                view.update(cx, |this, cx| {
                    if *opened {
                        this.open_menu(pick, selected, cx);
                    } else if this.menu.is_some() {
                        this.close_menu(window, cx);
                    }
                })
            })
            .trigger(trigger)
            .content(move |_, _, cx| {
                select_menu(
                    &Menu {
                        icons: Vec::new(),
                        headings: Vec::new(),
                        descriptions: Vec::new(),
                        id,
                        labels: labels.iter().map(|l| l.to_string().into()).collect(),
                        selected: if mixed { usize::MAX } else { selected },
                        highlighted,
                        width,
                        on_pick: on_pick.clone(),
                        on_hover: on_hover.clone(),
                    },
                    cx,
                )
            })
            .into_any_element()
    }

    /// `Textarea` (textarea.tsx) under a setting: `mt-3 max-w-2xl pb-3.5`.
    fn text_area(
        &self,
        input: &Entity<TextareaState>,
        label: &'static str,
        disabled: bool,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        div()
            .mt_3()
            .pb(px(14.))
            .max_w(px(TEXT_AREA_MAX))
            .child(
                div()
                    .w_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if focused { theme.ring } else { theme.input })
                    .bg(background)
                    .text_size(px(14.))
                    .when(disabled, |frame| frame.opacity(0.64))
                    .child(
                        Textarea::new(input)
                            .appearance(false)
                            .bordered(false)
                            .disabled(disabled)
                            .aria_label(tr(label)),
                    ),
            )
            .into_any_element()
    }

    fn repositories(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let project = ctx.in_project;
        let merge_why = self.gate(Field::MergeMethod, cx);
        let merge = sc::merge_index(&self.value(Field::MergeMethod, ctx));
        let rows = vec![
            self.setting(
                "automatic-pull",
                "Automatically pull",
                if project {
                    tr("Keeps this project's default branch current when the checkout has no local changes or commits.")
                } else {
                    tr("Keeps the default branch current when the checkout has no local changes or commits. Projects can override it.")
                },
                Field::AutoPull,
                self.reset(
                    "settings-automatic-pull-reset",
                    "Reset automatic pull to off",
                    &[Field::AutoPull],
                    ctx,
                    window,
                    cx,
                ),
                self.flag("settings-automatic-pull-switch", Field::AutoPull, ctx, window, cx),
                None,
                ctx,
                window,
                cx,
            ),
            self.setting(
                "remove-agent-credits-on-merge",
                "Remove agent credits when merging",
                tr("Remove recognized agent credit lines from merge and squash messages on hosts that support it, keeping human co-authors. Includes auto-merge. Excludes merge queues, stack merges, and existing commits."),
                Field::AgentCredits,
                self.reset(
                    "settings-agent-credits-reset",
                    "Keep agent credits",
                    &[Field::AgentCredits],
                    ctx,
                    window,
                    cx,
                ),
                self.flag("settings-agent-credits-switch", Field::AgentCredits, ctx, window, cx),
                None,
                ctx,
                window,
                cx,
            ),
            self.setting(
                "pull-request-merge-method",
                "Default merge method",
                if project {
                    tr("Pull requests in this project start with this method.")
                } else {
                    tr("Pull requests start with this method. Last selected reuses whatever you chose most recently on this device.")
                },
                Field::MergeMethod,
                self.reset(
                    "settings-merge-method-reset",
                    "Reset to last selected",
                    &[Field::MergeMethod],
                    ctx,
                    window,
                    cx,
                ),
                self.select(Pick::Merge, merge, 176., merge_why, false, cx),
                None,
                ctx,
                window,
                cx,
            ),
        ];
        section(tr("Repositories"), group(rows, cx))
    }

    fn scan_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let idle = self.scan_token.is_none();
        let view = cx.entity();
        let glyph = if idle {
            Icon::new(Icons::RefreshCw).size(px(14.)).into_any_element()
        } else {
            spinner(14., theme.muted_foreground)
        };
        icon_button(
            "settings-source-control-rescan",
            Variant::GhostMuted,
            idle,
            cx,
        )
        .size(px(24.))
        .tooltip(tooltip(tr("Rescan Git and hosting integrations")))
        .when(idle, |button| {
            button.on_click(move |_, _, cx| view.update(cx, |this, cx| this.scan(cx)))
        })
        .child(glyph)
        .into_any_element()
    }

    /// `SourceControlItemMark`: the icon with its status dot at its top left corner.
    fn mark(&self, item: &Item, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let color = match item.dot() {
            Dot::Success => gpui::rgb(SUCCESS).into(),
            Dot::Warning => gpui::rgb(WARNING).into(),
            Dot::Muted => theme.muted_foreground.opacity(0.35),
        };
        let dot = div().size(px(8.)).rounded_full().bg(color);
        let Some(path) = crate::assets::source_control_icon(&item.kind, theme.dark) else {
            return dot.flex_shrink_0().into_any_element();
        };
        div()
            .relative()
            .size(px(20.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(18.))
                    .opacity(0.8)
                    .child(img(path).size_full()),
            )
            .child(
                div()
                    .absolute()
                    .left(px(-4.))
                    .top(px(-4.))
                    .size(px(12.))
                    .rounded_full()
                    .bg(theme.background)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(dot),
            )
            .into_any_element()
    }

    /// `Badge size="sm"` (badge.tsx:21): `h-4 rounded-[.25rem] px-[3px] text-[.625rem]`.
    fn badge(item: Badge, cx: &App) -> gpui::Div {
        let theme = Tokens::of(cx);
        let (background, color) = match item {
            Badge::ComingSoon => (
                gpui::Hsla::from(gpui::rgb(WARNING)).opacity(if theme.dark { 0.16 } else { 0.08 }),
                warning(&theme),
            ),
            Badge::NotAuthenticated if theme.dark => (
                gpui::white().opacity(0.03),
                gpui::Hsla::from(gpui::rgb(0xf5f5f5)),
            ),
            Badge::NotAuthenticated => (
                gpui::Hsla::from(gpui::rgb(0xfafafa)),
                gpui::Hsla::from(gpui::rgb(0x27272a)),
            ),
        };
        div()
            .h(px(16.))
            .min_w(px(16.))
            .px(px(3.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .bg(background)
            .text_color(color)
            .text_size(px(10.))
            .line_height(px(10.))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .child(item.label())
    }

    /// One flex child of an item's summary line.
    fn span(&self, index: usize, span: &Span, cx: &mut Context<Self>) -> AnyElement {
        match span {
            Span::Text(text) => div()
                .min_w_0()
                .max_w_full()
                .child(text.clone())
                .into_any_element(),
            Span::Code(text) => div()
                .min_w_0()
                .max_w_full()
                .px_1()
                .py(px(1.))
                .rounded(px(4.))
                .bg(Tokens::of(cx).muted)
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(11.))
                .child(text.clone())
                .into_any_element(),
            Span::Account(account) => {
                let shown = self.revealed.contains(&index);
                let view = cx.entity();
                div()
                    .id(("settings-source-control-account", index))
                    .cursor_pointer()
                    .tooltip(tooltip(if shown {
                        "Click to hide account"
                    } else {
                        "Click to reveal account"
                    }))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            if !this.revealed.remove(&index) {
                                this.revealed.insert(index);
                            }
                            cx.notify();
                        })
                    })
                    .child(hosts::redacted_login(account, shown, cx))
                    .into_any_element()
            }
        }
    }

    fn offer_switch(&self, item: &Item, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let checked = self
            .host_config(cx)
            .map_or(item.kind == "github", |config| {
                config.offers().includes(&item.kind)
            });
        let why = self.host_write_block(cx);
        let view = cx.entity();
        let kind = item.kind.clone();
        let id = SharedString::from(format!("settings-source-control-offer-{kind}"));
        let selector = id.to_string();
        let target = self.discovery_environment.clone();
        let toggle: Toggle = if why.is_some() {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    if this.discovery_environment == target
                        && let Some(config) = this.host_config(cx)
                    {
                        let offered = !config.offers().includes(&kind);
                        this.write_host_setting(
                            SourceControlConfig::offer_patch(&kind, offered),
                            |config| config.apply_offer(&kind, offered),
                            false,
                            cx,
                        );
                    }
                });
            })
        };
        div()
            .id(SharedString::from(format!("{id}-tooltip")))
            .debug_selector(move || selector.clone())
            .when(why.is_some(), |row| row.opacity(0.5))
            .tooltip(tooltip(why.unwrap_or_else(|| {
                crate::localization::settings_text("Offer when adding or publishing a project")
                    .into()
            })))
            .child(switch(id, checked, toggle, window, cx))
            .into_any_element()
    }

    /// `DiscoveryItemRow` (SourceControlSettings.tsx:208-299).
    fn item_row(
        &self,
        index: usize,
        position: (usize, usize),
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let hover = theme.muted.opacity(0.2);
        let mono = cx.theme().mono_font_family.clone();
        let title = h_flex()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(self.mark(item, cx))
            .child(
                div()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(item.label.clone()),
            )
            .children(item.version.clone().map(|version| {
                div()
                    .font_family(mono)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(version)
            }))
            .children(item.badge().map(|badge| Self::badge(badge, cx)));
        let summary = h_flex()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap_x(px(4.))
            .text_xs()
            .line_height(px(18.))
            .text_color(theme.muted_foreground.opacity(0.8))
            .children(item.summary().iter().map(|span| self.span(index, span, cx)));
        let control = if item.auth.is_some() {
            Some(self.offer_switch(item, window, cx))
        } else if !item.not_ready() {
            let enabled = switch(
                ELEMENT_SWITCH[index.min(ELEMENT_SWITCH.len() - 1)],
                item.enabled(),
                Rc::new(|_, _| {}),
                window,
                cx,
            );
            Some(div().opacity(0.64).child(enabled).into_any_element())
        } else {
            None
        };
        div()
            .id(("settings-source-control-item", index))
            .when(position.0 == 0, |row| row.rounded_t(px(12.)))
            .when(position.0 + 1 == position.1, |row| row.rounded_b(px(12.)))
            .when(item.not_ready(), |row| row.opacity(0.8))
            .hover(move |style| style.bg(hover))
            .px_4()
            .py_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .gap_1()
                            .child(title)
                            .child(summary),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .children(self.details_toggle(index, item, cx))
                            .children(control),
                    ),
            )
            .children(self.host_details(item, window, cx))
            .into_any_element()
    }

    fn skeleton(&self, title: String, action: Option<AnyElement>, cx: &App) -> gpui::Div {
        let theme = Tokens::of(cx);
        let bar = |width: f32, height: f32| {
            div()
                .w(px(width))
                .h(px(height))
                .rounded_full()
                .bg(theme.foreground.opacity(0.06))
        };
        let rows = ["primary", "secondary"]
            .iter()
            .map(|_| {
                h_flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .py_3()
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .size(px(18.))
                                            .rounded(px(4.))
                                            .bg(theme.foreground.opacity(0.06)),
                                    )
                                    .child(bar(112., 16.))
                                    .child(bar(56., 20.)),
                            )
                            .child(bar(240., 12.)),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(28.))
                                    .rounded(px(4.))
                                    .bg(theme.foreground.opacity(0.06)),
                            )
                            .child(bar(36., 20.)),
                    )
                    .into_any_element()
            })
            .collect();
        section_with_action(title, action, group(rows, cx))
    }

    /// The empty card of a server with nothing detected, or whose scan failed.
    fn empty(&self, cx: &mut Context<Self>) -> gpui::Div {
        let theme = Tokens::of(cx);
        let failed = self.scan_error.is_some();
        let view = cx.entity();
        let idle = self.scan_token.is_none();
        let scan = button("settings-source-control-scan", Variant::Outline, idle, cx)
            .when(idle, |scan| {
                scan.on_click(move |_, _, cx| view.update(cx, |this, cx| this.scan(cx)))
            })
            .child(if idle {
                Icon::new(Icons::RefreshCw).size(px(14.)).into_any_element()
            } else {
                spinner(14., theme.foreground)
            })
            .child(tr("Scan"));
        let card = v_flex()
            .items_center()
            .gap_4()
            .px_6()
            .py_8()
            .text_center()
            .child(
                div()
                    .size(px(40.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.card)
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(Icons::GitBranch).size(px(20.))),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .child(if failed {
                                tr("Could not scan the server environment")
                            } else {
                                tr("Nothing detected yet")
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(384.))
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(self.scan_error.clone().unwrap_or_else(|| {
                                tr("Install Git on the server, add optional hosting integrations or credentials your workspace needs, then rescan.")
                                    .to_owned()
                            })),
                    ),
            )
            .child(scan);
        section(
            tr("Server environment"),
            group(vec![card.into_any_element()], cx),
        )
    }

    /// The Version Control and Source control providers sections, or what stands in for them.
    fn discovery(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = Tokens::of(cx);
        if !ctx.connected {
            let message = note(
                tr(
                    "Connect an environment to inspect its version control tools and hosting integrations.",
                ),
                cx,
            );
            let message = div()
                .px_4()
                .py_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(message.text_sm());
            return vec![
                section(
                    tr("Server environment"),
                    group(vec![message.into_any_element()], cx),
                )
                .into_any_element(),
            ];
        }
        let suffix = if ctx.aggregate {
            format!(" \u{b7} {}", ctx.label)
        } else {
            String::new()
        };
        let Some(discovery) = self.discovery.as_ref() else {
            if self.scan_error.is_some() {
                return vec![self.empty(cx).into_any_element()];
            }
            let action = self.scan_button(cx);
            return vec![
                self.skeleton(format!("Version Control{suffix}"), Some(action), cx)
                    .into_any_element(),
                self.skeleton(tr("Source control providers"), None, cx)
                    .into_any_element(),
            ];
        };
        if discovery.is_empty() {
            return vec![self.empty(cx).into_any_element()];
        }
        let has_vcs = !discovery.version_control.is_empty();
        let mut sections = Vec::new();
        let mut next = 0;
        let mut rows =
            |items: &[Item], this: &Self, window: &mut Window, cx: &mut Context<Self>| {
                let rows: Vec<AnyElement> = items
                    .iter()
                    .enumerate()
                    .map(|(position, item)| {
                        this.item_row(next + position, (position, items.len()), item, window, cx)
                    })
                    .collect();
                next += items.len();
                group(rows, cx)
            };
        if has_vcs {
            let body = rows(&discovery.version_control, self, window, cx);
            let action = self.scan_button(cx);
            sections.push(
                section_with_action(format!("Version Control{suffix}"), Some(action), body)
                    .into_any_element(),
            );
        }
        if !discovery.providers.is_empty() {
            let body = rows(&discovery.providers, self, window, cx);
            let (title, action) = if has_vcs {
                (tr("Source control providers"), None)
            } else {
                (
                    format!("Source control providers{suffix}"),
                    Some(self.scan_button(cx)),
                )
            };
            sections.push(section_with_action(title, action, body).into_any_element());
        }
        sections
    }

    fn catalog_for(&self, environment: &str) -> Option<&Catalog> {
        self.catalogs.get(environment)
    }

    /// Fetches a linked environment's text generator models through its own connection. The RPC
    /// needs settings write, so read-only scopes keep only the models saved in their selections.
    fn ensure_text_models(&mut self, environment: &str, cx: &mut Context<Self>) {
        if environment == "primary" || !self.can_read_config(environment, cx) {
            return;
        }
        let can_list = self.scope.read(cx).data().environments.iter().any(|entry| {
            entry.id == environment
                && entry.connected
                && entry.permission.grants(ScopeRequirement::SettingsWrite)
        });
        if !can_list {
            return;
        }
        let Some(catalog) = self.catalog_for(environment) else {
            return;
        };
        if !catalog.allows_text_generators() {
            return;
        }
        let generators: Vec<_> = catalog
            .text_generators()
            .iter()
            .filter(|generator| generator.enabled())
            .cloned()
            .collect();
        for generator in generators {
            let key = (environment.to_owned(), generator.id.clone());
            let config = serde_json::to_string(&generator.config).unwrap_or_default();
            if self
                .text_models
                .get(&key)
                .is_some_and(|cached| cached.config == config)
            {
                continue;
            }
            let Some(sender) = self.sender_for(environment) else {
                continue;
            };
            let token = self.next_token;
            self.next_token += 1;
            let action = Action::Call {
                token,
                call: Call::ListTextGeneratorModels,
                payload: ext::list_models_input(&generator.id, Some(&generator.config)),
            };
            let models = if sender.try_send(action).is_ok() {
                self.text_model_requests.insert(
                    token,
                    (environment.to_owned(), generator.id.clone(), config.clone()),
                );
                ModelList::Loading
            } else {
                ModelList::Failed("The request could not be sent.".to_owned())
            };
            self.text_models
                .insert(key, CachedModelList { config, models });
        }
    }

    fn writer_instances_for(
        &self,
        environment: &str,
        in_project: bool,
        members: &[String],
    ) -> Vec<PickerInstance> {
        let project = in_project
            .then(|| members.first().map(String::as_str))
            .flatten();
        if environment == "primary" && !self.text_targets.is_empty() {
            let mut targets = self.text_targets.clone();
            if in_project {
                if let Some(catalog) = self.catalog_for(environment) {
                    let enabled = catalog.text_picker_for(project);
                    targets.retain(|instance| {
                        !catalog.has_provider(&instance.instance_id)
                            || enabled
                                .iter()
                                .any(|candidate| candidate.instance_id == instance.instance_id)
                    });
                }
            }
            return targets;
        }
        let Some(catalog) = self.catalog_for(environment) else {
            return Vec::new();
        };
        let agents = catalog.text_picker_for(project);
        if environment == "primary" {
            return agents;
        }
        let generators = if catalog.allows_text_generators() {
            catalog.text_generators()
        } else {
            &[]
        };
        let selections = self
            .config_for(environment)
            .map(|config| config.text_task_selections(members, in_project))
            .unwrap_or_default();
        ext::picker_instances(
            generators,
            &agents,
            |id| {
                self.text_models
                    .get(&(environment.to_owned(), id.to_owned()))
                    .map(|cached| &cached.models)
            },
            &selections,
            &[],
        )
    }

    fn agent_instances_for(
        &self,
        environment: &str,
        in_project: bool,
        members: &[String],
    ) -> Vec<PickerInstance> {
        let project = in_project
            .then(|| members.first().map(String::as_str))
            .flatten();
        self.catalog_for(environment)
            .map(|catalog| catalog.agent_picker(project))
            .unwrap_or_default()
    }

    fn keep_common_models(&self, field: Field, ctx: &Ctx, instances: &mut Vec<PickerInstance>) {
        for target in &ctx.targets {
            if ctx.environment.as_deref() == Some(target.environment.as_str()) {
                continue;
            }
            let other = if field == Field::WriterModel {
                self.writer_instances_for(&target.environment, ctx.in_project, &target.members)
            } else {
                self.agent_instances_for(&target.environment, ctx.in_project, &target.members)
            };
            instances.retain_mut(|instance| {
                let Some(matching) = other.iter().find(|other| {
                    other.instance_id == instance.instance_id
                        && other.driver == instance.driver
                        && other.unavailable.is_none()
                }) else {
                    return false;
                };
                instance
                    .models
                    .retain(|model| matching.models.iter().any(|other| other.slug == model.slug));
                !instance.models.is_empty()
            });
        }
    }

    fn scoped_model_instances(&self, field: Field, ctx: &Ctx) -> Vec<PickerInstance> {
        let Some(environment) = &ctx.environment else {
            return Vec::new();
        };
        let mut instances = if field == Field::WriterModel {
            self.writer_instances_for(environment, ctx.in_project, &ctx.members)
        } else {
            self.agent_instances_for(environment, ctx.in_project, &ctx.members)
        };
        self.keep_common_models(field, ctx, &mut instances);
        instances
    }

    fn selection_choice(value: &Value) -> Option<ModelChoice> {
        let instance = value
            .get("instanceId")
            .or_else(|| value.get("provider"))?
            .as_str()?;
        let model = value.get("model")?.as_str()?;
        Some(ModelChoice {
            instance_id: instance.to_owned(),
            model: model.to_owned(),
            options: value
                .get("options")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        })
    }

    fn choice_in(instances: &[PickerInstance], saved: Option<ModelChoice>) -> Option<ModelChoice> {
        let saved = saved?;
        let instance = instances.iter().find(|instance| {
            instance.instance_id == saved.instance_id && instance.unavailable.is_none()
        })?;
        let model = instance
            .models
            .iter()
            .find(|model| model.slug == saved.model)
            .or_else(|| instance.models.first())?;
        Some(ModelChoice {
            instance_id: saved.instance_id,
            model: model.slug.clone(),
            options: if model.slug == saved.model {
                saved.options
            } else {
                Vec::new()
            },
        })
    }

    fn first_available_choice(instances: &[PickerInstance]) -> Option<ModelChoice> {
        let instance = instances
            .iter()
            .find(|instance| instance.unavailable.is_none())?;
        let model = instance.models.first()?;
        Some(ModelChoice {
            instance_id: instance.instance_id.clone(),
            model: model.slug.clone(),
            options: Vec::new(),
        })
    }

    /// `resolveAppModelSelectionState` over the text-generation targets.
    fn default_text_choice_for(
        &self,
        environment: &str,
        in_project: bool,
        members: &[String],
    ) -> Option<ModelChoice> {
        let instances = self.writer_instances_for(environment, in_project, members);
        let saved = self
            .config_for(environment)
            .and_then(|config| config.text_generation(members, in_project))
            .and_then(|value| Self::selection_choice(&value));
        Self::choice_in(&instances, saved).or_else(|| Self::first_available_choice(&instances))
    }

    fn writer_choice_for(
        &self,
        environment: &str,
        in_project: bool,
        members: &[String],
    ) -> Option<ModelChoice> {
        let instances = self.writer_instances_for(environment, in_project, members);
        let saved = self
            .config_for(environment)
            .map(|config| config.effective(Field::WriterModel, members, in_project))
            .and_then(|value| Self::selection_choice(&value));
        Self::choice_in(&instances, saved)
            .or_else(|| self.default_text_choice_for(environment, in_project, members))
    }

    fn review_choice_for(
        &self,
        environment: &str,
        in_project: bool,
        members: &[String],
    ) -> Option<ModelChoice> {
        let agents = self.agent_instances_for(environment, in_project, members);
        let saved = self
            .config_for(environment)
            .map(|config| config.effective(Field::ReviewModel, members, in_project))
            .and_then(|value| Self::selection_choice(&value));
        if let Some(choice) = Self::choice_in(&agents, saved) {
            return Some(choice);
        }
        let writer = self.writer_choice_for(environment, in_project, members)?;
        if agents
            .iter()
            .any(|instance| instance.instance_id == writer.instance_id)
        {
            return Some(writer);
        }
        Self::first_available_choice(&agents)
    }

    fn scoped_model_seed(&self, field: Field, ctx: &Ctx) -> Option<ModelChoice> {
        let environment = ctx.environment.as_deref()?;
        let instances = self.scoped_model_instances(field, ctx);
        let preferred = if field == Field::WriterModel {
            self.default_text_choice_for(environment, ctx.in_project, &ctx.members)
        } else {
            self.writer_choice_for(environment, ctx.in_project, &ctx.members)
        };
        Self::choice_in(&instances, preferred).or_else(|| Self::first_available_choice(&instances))
    }

    fn selection_value(choice: &ModelChoice) -> Value {
        let mut value = json!({"instanceId": choice.instance_id, "model": choice.model});
        if !choice.options.is_empty() {
            value["options"] = json!(choice.options);
        }
        value
    }

    fn writer_control(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        if !ctx.connected {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(tr(
                    "Connect an environment to choose its source control writer model.",
                ))
                .into_any_element();
        }
        let uses = self.value(Field::WriterModel, ctx).is_object();
        let mixed = self.mixed(Field::WriterModel, ctx);
        let can = self.scoped_model_seed(Field::WriterModel, ctx).is_some();
        let mut row = h_flex().flex_wrap().items_center().justify_end().gap_2();
        if uses && !can {
            row = row.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr("No text generation providers available.")),
            );
        }
        if uses && can {
            self.chip_label = mixed.then(|| SharedString::from(tr("Mixed")));
            self.chip_preserves_current = !mixed;
            self.chip_shows_traits = !mixed;
            row = row.child(self.model_chips(Slot::Writer, cx));
        }
        let why = self.gate(Field::WriterModel, cx);
        let enabled = uses || can;
        let view = cx.entity();
        let toggle: Toggle = if why.is_some() || !enabled {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    let ctx = this.ctx(cx);
                    if uses {
                        this.write(vec![(Field::WriterModel, Some(Value::Null))], cx);
                    } else if let Some(seed) = this.scoped_model_seed(Field::WriterModel, &ctx) {
                        this.write(
                            vec![(Field::WriterModel, Some(Self::selection_value(&seed)))],
                            cx,
                        );
                    }
                })
            })
        };
        let control = switch("settings-writer-model", uses, toggle, window, cx);
        let control = if enabled {
            control
        } else {
            div().opacity(0.64).child(control).into_any_element()
        };
        let control = Self::inert("settings-writer-model", why, control);
        row.child(
            div()
                .debug_selector(|| "settings-writer-model".to_owned())
                .child(control),
        )
        .into_any_element()
    }

    fn review_model_control(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        if !ctx.connected {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(tr(
                    "Connect an environment to choose its review guide model.",
                ))
                .into_any_element();
        }
        let uses = self.value(Field::ReviewModel, ctx).is_object();
        let mixed = self.mixed(Field::ReviewModel, ctx);
        let can = self.scoped_model_seed(Field::ReviewModel, ctx).is_some();
        let mut row = h_flex().flex_wrap().items_center().justify_end().gap_2();
        if (uses || mixed) && can {
            self.chip_label = mixed.then(|| SharedString::from(tr("Mixed")));
            self.chip_preserves_current = !mixed;
            self.chip_shows_traits = uses && !mixed;
            row = row.child(self.model_chips(Slot::ReviewGuide, cx));
        }
        let why = self.gate(Field::ReviewModel, cx);
        let enabled = uses || can;
        let checked = !mixed && uses;
        let state = if mixed { None } else { Some(uses) };
        let view = cx.entity();
        let toggle: Toggle = if why.is_some() || !enabled {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    let ctx = this.ctx(cx);
                    if checked {
                        this.write(vec![(Field::ReviewModel, Some(Value::Null))], cx);
                        return;
                    }
                    if let Some(seed) = this.scoped_model_seed(Field::ReviewModel, &ctx) {
                        this.write(
                            vec![(Field::ReviewModel, Some(Self::selection_value(&seed)))],
                            cx,
                        );
                    }
                })
            })
        };
        let control = scoped_switch("settings-review-guide-model", state, toggle, window, cx);
        let control = if enabled {
            control
        } else {
            div().opacity(0.64).child(control).into_any_element()
        };
        let control = Self::inert("settings-review-guide-model", why, control);
        row.child(
            div()
                .debug_selector(|| "settings-review-guide-model".to_owned())
                .child(control),
        )
        .into_any_element()
    }

    fn writing(&mut self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let mode = self.text(Field::StyleMode, ctx);
        let writing_mixed = self.mixed_fields(&[Field::StyleMode, Field::StyleInstructions], ctx);
        let custom_why = self.gate(Field::StyleInstructions, cx);
        let style_select = self.select(
            Pick::Style,
            sc::style_index(&json!(mode)),
            224.,
            self.gate(Field::StyleMode, cx),
            writing_mixed,
            cx,
        );
        let custom = if writing_mixed {
            let mut body = v_flex().mt_3().pb(px(14.)).max_w(px(TEXT_AREA_MAX)).gap_2();
            if self.editing_all {
                body = body.child(self.text_area(
                    &self.all_instructions,
                    "Custom commit and pull request instructions for all selected environments",
                    custom_why.is_some(),
                    window,
                    cx,
                ));
                let view = cx.entity();
                let enabled = self.all_instructions_edited && custom_why.is_none();
                let apply = button(
                    "settings-writing-style-apply-all",
                    Variant::Outline,
                    enabled,
                    cx,
                )
                .child(tr("Apply instructions to all"))
                .on_click(move |_, _, cx| {
                    if !enabled {
                        return;
                    }
                    view.update(cx, |this, cx| {
                        let text = this.all_instructions.read(cx).value().trim().to_owned();
                        this.write(
                            vec![
                                (Field::StyleMode, Some(json!("custom"))),
                                (Field::StyleInstructions, Some(json!(text))),
                            ],
                            cx,
                        );
                        this.editing_all = false;
                        cx.notify();
                    })
                });
                body = body.child(
                    div()
                        .debug_selector(|| "settings-writing-style-apply-all".to_owned())
                        .child(apply),
                );
            } else {
                let view = cx.entity();
                let enabled = custom_why.is_none();
                let write_all = button(
                    "settings-writing-style-write-all",
                    Variant::Outline,
                    enabled,
                    cx,
                )
                .child(tr("Write custom instructions for all"))
                .on_click(move |_, window, cx| {
                    if !enabled {
                        return;
                    }
                    view.update(cx, |this, cx| {
                        this.editing_all = true;
                        this.all_instructions_edited = false;
                        this.all_instructions
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        cx.notify();
                    })
                });
                body = body.child(
                    div()
                        .debug_selector(|| "settings-writing-style-write-all".to_owned())
                        .child(write_all),
                );
            }
            Some(body.into_any_element())
        } else if mode == "custom" {
            Some(self.text_area(
                &self.custom,
                "Custom commit and pull request instructions",
                custom_why.is_some(),
                window,
                cx,
            ))
        } else {
            None
        };
        let mut rows = vec![
            self.setting(
                "source-control-writing-style",
                "Commit and pull request writing",
                tr(sc::style_description(&mode)),
                Field::StyleMode,
                self.reset(
                    "settings-writing-style-reset",
                    "Reset to default",
                    &[Field::StyleMode, Field::StyleInstructions],
                    ctx,
                    window,
                    cx,
                ),
                style_select,
                custom,
                ctx,
                window,
                cx,
            ),
            self.setting(
                "review-guides",
                "Review guides (beta)",
                tr("Add a Guide tab to pull requests. An agent explains the changes and points out decisions that need review."),
                Field::ReviewGuides,
                None,
                self.flag_mixed(
                    "settings-review-guides",
                    Field::ReviewGuides,
                    self.mixed(Field::ReviewGuides, ctx),
                    ctx,
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ),
        ];
        let review_guides_mixed = self.mixed(Field::ReviewGuides, ctx);
        if self.value(Field::ReviewGuides, ctx).as_bool() == Some(true) || review_guides_mixed {
            let model = self.review_model_control(ctx, window, cx);
            rows.push(self.setting(
                "review-guide-model",
                "Review guide model",
                tr("Must be a coding agent: it reads the pull request over many steps. Off uses the writer model, or Codex or Claude if that model is a text generator."),
                Field::ReviewModel,
                None,
                model,
                None,
                ctx,
                window,
                cx,
            ));
            let review_mixed = self.mixed(Field::ReviewInstructions, ctx);
            let review_input = if review_mixed {
                &self.review_mixed
            } else {
                &self.review
            };
            let area = self.text_area(
                review_input,
                "Review guide instructions",
                self.gate(Field::ReviewInstructions, cx).is_some(),
                window,
                cx,
            );
            rows.push(self.setting(
                "review-guide-instructions",
                "Review guide instructions",
                tr("Your preferences for review guides: what to show first, dwell on, or skip. The guide's format and coverage stay the same."),
                Field::ReviewInstructions,
                self.reset(
                    "settings-review-instructions-reset",
                    "Reset to default",
                    &[Field::ReviewInstructions],
                    ctx,
                    window,
                    cx,
                ),
                div().into_any_element(),
                Some(area),
                ctx,
                window,
                cx,
            ));
        }
        let templates_mixed = self.mixed(Field::FollowTemplates, ctx);
        let advanced = vec![
            self.setting(
                "follow-change-request-templates",
                "Follow pull request templates",
                tr("Use the repository's pull request template when it has one."),
                Field::FollowTemplates,
                self.reset(
                    "settings-follow-templates-reset",
                    "Reset to default",
                    &[Field::FollowTemplates],
                    ctx,
                    window,
                    cx,
                ),
                self.flag_mixed(
                    "settings-follow-templates",
                    Field::FollowTemplates,
                    templates_mixed,
                    ctx,
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ),
            {
                let model = self.writer_control(ctx, window, cx);
                self.setting(
                    "source-control-writer-model",
                    "Source control writer model",
                    tr("Model for commit messages, pull request text, and branch or bookmark names. When disabled, use the text generation model configured for this environment."),
                    Field::WriterModel,
                    None,
                    model,
                    None,
                    ctx,
                    window,
                    cx,
                )
            },
        ];
        let view = cx.entity();
        rows.push(disclosure(
            "settings-source-control-advanced",
            self.advanced_open,
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.advanced_open = !this.advanced_open;
                    cx.notify();
                })
            }),
            advanced,
            window,
            cx,
        ));
        section(tr("Commits & pull requests"), group(rows, cx))
            .debug_selector(|| "source-control-text-generation".to_owned())
    }
}

impl ChipHost for SourceControlPanel {
    fn chips(&self) -> &Chips {
        &self.chips
    }

    fn chips_mut(&mut self) -> &mut Chips {
        &mut self.chips
    }

    fn chip_ctx(&self, cx: &App) -> ChipCtx {
        let ctx = self.ctx(cx);
        ChipCtx {
            in_project: ctx.in_project,
            members: ctx.members,
            connected: ctx.connected,
            environment: ctx.environment,
        }
    }

    fn chip_config(&self) -> &SourceControlConfig {
        &self.config
    }

    fn chip_write(&mut self, changes: Vec<(Field, Option<Value>)>, cx: &mut Context<Self>) {
        self.write(changes, cx);
    }

    fn chip_call(&mut self, payload: Value, cx: &App) -> Option<u64> {
        let environment = self.ctx(cx).environment?;
        let scope = self.scope.read(cx);
        let writable = scope.data().environments.iter().any(|entry| {
            entry.id == environment
                && entry.connected
                && entry.permission.grants(ScopeRequirement::SettingsWrite)
        });
        if !writable {
            return None;
        }
        let sender = self.sender_for(&environment)?;
        let token = self.next_token;
        self.next_token += 1;
        sender
            .try_send(Action::Call {
                token,
                call: Call::UpdateSettings,
                payload,
            })
            .ok()
            .map(|()| token)
    }

    fn chip_opened(&mut self) {
        self.menu = None;
    }

    fn chip_catalog(&self, ctx: &ChipCtx) -> Option<&Catalog> {
        ctx.environment
            .as_deref()
            .and_then(|environment| self.catalogs.get(environment))
    }

    fn chip_text_targets(&self, ctx: &ChipCtx) -> Vec<PickerInstance> {
        let environment = ctx.environment.as_deref().unwrap_or("primary");
        self.writer_instances_for(environment, ctx.in_project, &ctx.members)
    }

    fn chip_prepare(&mut self, slot: Slot, ctx: &ChipCtx, cx: &mut Context<Self>) {
        if slot == Slot::Writer
            && let Some(environment) = ctx.environment.as_deref()
        {
            self.ensure_text_models(environment, cx);
        }
    }

    fn filter_chip_instances(&self, slot: Slot, instances: &mut Vec<PickerInstance>, cx: &App) {
        let field = match slot {
            Slot::Writer => Field::WriterModel,
            Slot::ReviewGuide => Field::ReviewModel,
            _ => return,
        };
        self.keep_common_models(field, &self.ctx(cx), instances);
    }

    fn chip_choice(&self, slot: Slot, ctx: &ChipCtx) -> Option<ModelChoice> {
        let environment = ctx.environment.as_deref().unwrap_or("primary");
        match slot {
            Slot::Writer => self.writer_choice_for(environment, ctx.in_project, &ctx.members),
            Slot::ReviewGuide => self.review_choice_for(environment, ctx.in_project, &ctx.members),
            _ => None,
        }
    }

    fn chip_label(&self, _slot: Slot, _ctx: &ChipCtx, _cx: &App) -> Option<SharedString> {
        self.chip_label.clone()
    }

    fn chip_shows_traits(&self, _slot: Slot, _ctx: &ChipCtx, _cx: &App) -> bool {
        self.chip_shows_traits
    }

    fn chip_preserves_current(&self, _slot: Slot, _ctx: &ChipCtx) -> bool {
        self.chip_preserves_current
    }
}

/// The marker id of a row id (a `'static` string per row).
fn marker_id(row: &'static str) -> &'static str {
    match row {
        "automatic-pull" => "settings-automatic-pull-marker",
        "remove-agent-credits-on-merge" => "settings-agent-credits-marker",
        "pull-request-merge-method" => "settings-merge-method-marker",
        "source-control-writing-style" => "settings-writing-style-marker",
        "review-guides" => "settings-review-guides-marker",
        "review-guide-model" => "settings-review-guide-model-marker",
        "review-guide-instructions" => "settings-review-instructions-marker",
        "follow-change-request-templates" => "settings-follow-templates-marker",
        _ => "settings-writer-model-marker",
    }
}

/// `"{label} availability"` switches need distinct ids; the server sends at most a handful.
const ELEMENT_SWITCH: [&str; 10] = [
    "settings-source-control-availability-0",
    "settings-source-control-availability-1",
    "settings-source-control-availability-2",
    "settings-source-control-availability-3",
    "settings-source-control-availability-4",
    "settings-source-control-availability-5",
    "settings-source-control-availability-6",
    "settings-source-control-availability-7",
    "settings-source-control-availability-8",
    "settings-source-control-availability-9",
];

impl Render for SourceControlPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ctx = self.ctx(cx);
        self.sync_inputs(&ctx, window, cx);
        self.ensure_scan(cx);
        self.sync_hosts(window, cx);
        let mut page = v_flex()
            .w_full()
            .gap_8()
            .on_key_down(cx.listener(|this, event, window, cx| this.key_down(event, window, cx)))
            .child(self.repositories(&ctx, window, cx));
        if let Some(error) = &self.host_error {
            page = page.child(note(error.clone(), cx));
        }
        for part in self.discovery(&ctx, window, cx) {
            page = page.child(part);
        }
        if let Some(trackers) = self.issue_tracker_section(&ctx, window, cx) {
            page = page.child(trackers);
        }
        page.child(self.writing(&ctx, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{self, environment, expect_call};
    use super::*;
    use crate::permissions::{PermissionState, SessionGrants};
    use crate::projects::ProjectIcon;
    use crate::settings_labs::{Environment, Project, ScopeData, ScopeSearch};
    use gpui::{Entity, EntityInputHandler};
    use serde_json::json;
    use std::collections::HashMap;

    const PRIMARY: &str = "primary";
    struct Host(Entity<SourceControlPanel>);

    impl gpui::Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            div().relative().size_full().child(self.0.clone())
        }
    }

    fn grants(permissions: &[&str]) -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            permissions
                .iter()
                .map(|permission| (*permission).to_owned())
                .collect(),
        ))
    }

    fn read_write() -> PermissionState {
        grants(&["orchestration:read", "settings:write"])
    }

    fn project(key: &str, environments: &[&str]) -> Project {
        Project {
            key: key.to_owned(),
            name: "Repo".to_owned(),
            root: "/work/repo".to_owned(),
            icon: ProjectIcon::for_title("Repo"),
            archived: false,
            environments: environments
                .iter()
                .map(|environment| (*environment).to_owned())
                .collect(),
        }
    }

    fn scope(environments: Vec<Environment>, projects: Vec<Project>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects,
        }
    }

    fn catalog(settings: Value) -> Catalog {
        Catalog::decode(json!({
            "providers": [
                {
                    "instanceId": "codex",
                    "driver": "codex",
                    "status": "ready",
                    "enabled": true,
                    "installed": true,
                    "models": [
                        {"slug": "a", "name": "A", "isCustom": false},
                        {"slug": "b", "name": "B", "isCustom": false}
                    ]
                },
                {
                    "instanceId": "claudeAgent",
                    "driver": "claudeAgent",
                    "status": "ready",
                    "enabled": true,
                    "installed": true,
                    "models": [
                        {"slug": "claude-a", "name": "Claude A", "isCustom": false}
                    ]
                }
            ],
            "settings": settings,
        }))
        .unwrap()
    }

    fn config(settings: Value) -> SourceControlConfig {
        SourceControlConfig::from_settings(&settings)
    }

    fn open(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
        config: SourceControlConfig,
        projects: crate::settings_devices::ProjectIds,
    ) -> (
        Entity<SourceControlPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| ScopeBar::new(window, cx));
            scope.update(cx, |scope, cx| scope.set_data(data, cx));
            Host(cx.new(|cx| SourceControlPanel::new(actions.clone(), scope, window, cx)))
        });
        let panel = cx.update(|_, cx| host.read(cx).0.clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.set_data(config, projects, cx));
        });
        cx.update(|window, _| {
            window.resize(gpui::size(gpui::px(1200.), gpui::px(2400.)));
        });
        (panel, calls, cx)
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        test_support::draw(cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked_with_frame();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        draw(cx);
        test_support::click_target(cx, selector);
        draw(cx);
    }

    fn set_scope(
        panel: &Entity<SourceControlPanel>,
        cx: &mut gpui::VisualTestContext,
        project: Option<&str>,
        machine: Option<&str>,
    ) {
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_search_for_test(
                    ScopeSearch {
                        project: project.map(str::to_owned),
                        machine: machine.map(str::to_owned),
                    },
                    cx,
                );
            });
        });
        draw(cx);
    }

    fn set_text(cx: &mut gpui::VisualTestContext, input: &Entity<TextareaState>, text: &str) {
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, text, window, cx);
            });
        });
        cx.run_until_parked();
    }

    fn update_settings_payloads(calls: &async_channel::Receiver<Action>) -> Vec<Value> {
        let mut payloads = Vec::new();
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                call: Call::UpdateSettings,
                payload,
                ..
            } = action
            {
                payloads.push(payload);
            }
        }
        payloads
    }

    fn answer(
        panel: &Entity<SourceControlPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        event: CallEvent,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.on_call(token, event, cx));
        });
        draw(cx);
    }

    fn style() -> Value {
        json!({
            "mode": "repo_conventions",
            "customInstructions": "Keep this.",
            "followChangeRequestTemplates": false
        })
    }

    mod github_app_tests {
        include!("source_control_panel/github_app_tests.rs");
    }

    #[gpui::test]
    fn source_control_parity_offer_and_remove_are_scoped_and_reverse(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-source-hosts";
        let (sender, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(sender));
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope(
                vec![
                    environment(PRIMARY, "Primary", read_write()),
                    environment(linked, "Linked", grants(&["orchestration:read"])),
                ],
                Vec::new(),
            ),
            config(json!({})),
            HashMap::new(),
        );
        let (primary_scan, _) =
            test_support::expect_call(&primary_calls, Call::DiscoverSourceControl);
        set_scope(&panel, cx, None, Some(linked));
        let (config_token, _) = test_support::expect_call(&linked_calls, Call::GetConfig);
        let (scan, _) = test_support::expect_call(&linked_calls, Call::DiscoverSourceControl);
        answer(
            &panel,
            cx,
            config_token,
            CallEvent::Done(json!({"providers": [], "settings": {
                "sourceControlHosts": {"bitbucket": {"email": "old@example.invalid", "accessToken": crate::secret_source::stored_literal()}, "gitcafe": {"token": crate::secret_source::stored_literal()}},
                "offeredSourceControlProviders": {"github": false, "gitcafe": true}
            }})),
        );
        answer(
            &panel,
            cx,
            primary_scan,
            CallEvent::Done(json!({"sourceControlProviders": [
                {"kind":"github", "label":"GitHub", "status":"available", "auth":{"status":"authenticated"}}
            ]})),
        );
        assert!(
            cx.debug_bounds("settings-source-control-offer-github")
                .is_none()
        );
        let host_discovery = json!({"sourceControlProviders": [
            {"kind":"bitbucket", "label":"Bitbucket", "status":"available", "auth":{"status":"authenticated"}},
            {"kind":"gitcafe", "label":"GitCafe", "status":"available", "auth":{"status":"authenticated"}},
            {"kind":"gitlab", "label":"GitLab", "status":"available", "auth":{"status":"authenticated"}}
        ]});
        answer(&panel, cx, scan, CallEvent::Done(host_discovery.clone()));
        click(cx, "settings-source-control-offer-gitcafe");
        assert!(update_settings_payloads(&linked_calls).is_empty());
        let scope_bar = cx.update(|_, cx| panel.read(cx).scope.clone());
        let mut data = cx.update(|_, cx| scope_bar.read(cx).data().clone());
        data.environments
            .iter_mut()
            .find(|entry| entry.id == linked)
            .unwrap()
            .permission = read_write();
        cx.update(|_, cx| scope_bar.update(cx, |scope, cx| scope.set_data(data, cx)));
        click(cx, "settings-source-control-offer-gitcafe");
        let (disable, payload) = test_support::expect_call(&linked_calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"offeredSourceControlProviders": {"gitcafe": false}}})
        );
        answer(
            &panel,
            cx,
            disable,
            CallEvent::Failed("Synthetic refusal".into()),
        );
        click(cx, "settings-source-control-offer-gitcafe");
        let (disable, payload) = test_support::expect_call(&linked_calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["offeredSourceControlProviders"]["gitcafe"],
            false
        );
        answer(&panel, cx, disable, CallEvent::Done(json!({})));
        click(cx, "settings-source-control-offer-gitcafe");
        let (enable, payload) = test_support::expect_call(&linked_calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"offeredSourceControlProviders": {"gitcafe": true}}})
        );
        answer(&panel, cx, enable, CallEvent::Done(json!({})));

        assert!(
            cx.debug_bounds("settings-source-control-details-gitlab")
                .is_none()
        );
        click(cx, "settings-source-control-details-bitbucket");
        click(cx, "settings-source-control-details-gitcafe");
        click(cx, "settings-source-control-bitbucket-remove");
        let (remove, patch) = test_support::expect_call(&linked_calls, Call::UpdateSettings);
        assert_eq!(
            patch,
            json!({"patch": {"sourceControlHosts": {"bitbucket": {"email": "", "accessToken": ""}}}})
        );
        answer(&panel, cx, remove, CallEvent::Done(json!({})));
        let (rescan, _) = test_support::expect_call(&linked_calls, Call::DiscoverSourceControl);
        answer(&panel, cx, rescan, CallEvent::Done(host_discovery));
        assert!(
            cx.debug_bounds("settings-source-control-bitbucket-remove")
                .is_none()
        );
        assert!(
            cx.debug_bounds("settings-source-control-gitcafe-remove")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-source-control-gitlab-remove")
                .is_none()
        );
        click(cx, "settings-source-control-gitcafe-remove");
        let (remove, patch) = test_support::expect_call(&linked_calls, Call::UpdateSettings);
        assert_eq!(
            patch,
            json!({"patch": {"sourceControlHosts": {"gitcafe": {"token": ""}}}})
        );
        answer(
            &panel,
            cx,
            remove,
            CallEvent::Failed("Synthetic refusal".into()),
        );
        assert!(
            cx.debug_bounds("settings-source-control-gitcafe-remove")
                .is_some()
        );
        assert!(update_settings_payloads(&primary_calls).is_empty());
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn commits_section_renders_the_web_rows(cx: &mut gpui::TestAppContext) {
        let settings = json!({
            "sourceControlWritingStyle": style(),
            "reviewGuidesEnabled": true,
            "reviewGuideInstructions": "Prefer short summaries.",
            "reviewGuideModelSelection": {"instanceId": "codex", "model": "a"},
            "sourceControlWriterModelSelection": {"instanceId": "codex", "model": "a"},
            "textGenerationModelSelection": {"instanceId": "codex", "model": "a"}
        });
        let (panel, _calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                Vec::new(),
            ),
            config(settings.clone()),
            HashMap::new(),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(Some(catalog(settings)), cx)
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("source-control-text-generation").is_some());
        assert!(
            cx.debug_bounds("settings-source-control-writing-style")
                .is_some()
        );
        assert!(cx.debug_bounds("settings-review-guide-model").is_some());
        assert!(cx.debug_bounds("settings-model-pill-3").is_some());
        assert!(
            cx.debug_bounds("settings-review-instructions-reset")
                .is_some()
        );

        click(cx, "settings-source-control-advanced");
        assert!(cx.debug_bounds("follow-change-request-templates").is_some());
        assert!(cx.debug_bounds("settings-follow-templates").is_some());
        assert!(cx.debug_bounds("source-control-writer-model").is_some());
        assert!(cx.debug_bounds("settings-writer-model").is_some());
        assert!(cx.debug_bounds("settings-model-pill-4").is_some());
    }

    #[gpui::test]
    fn writing_style_select_preserves_style_siblings(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                Vec::new(),
            ),
            config(json!({"sourceControlWritingStyle": style()})),
            HashMap::new(),
        );
        draw(cx);
        while calls.try_recv().is_ok() {}
        click(cx, "settings-source-control-writing-style");
        click(cx, "settings-source-control-writing-style-1");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"sourceControlWritingStyle": {"mode": "conventional_commits"}}})
        );
        let (mode, instructions, templates) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.config.environment_value(Field::StyleMode),
                panel.config.environment_value(Field::StyleInstructions),
                panel.config.environment_value(Field::FollowTemplates),
            )
        });
        assert_eq!(mode, json!("conventional_commits"));
        assert_eq!(instructions, json!("Keep this."));
        assert_eq!(templates, json!(false));
        answer(&panel, cx, token, CallEvent::Done(json!({})));
    }

    #[gpui::test]
    fn custom_instructions_commit_the_draft_on_blur(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                Vec::new(),
            ),
            config(json!({
                "sourceControlWritingStyle": {
                    "mode": "custom",
                    "customInstructions": "Old instructions",
                    "followChangeRequestTemplates": false,
                },
                "reviewGuidesEnabled": true,
            })),
            HashMap::new(),
        );
        draw(cx);
        while calls.try_recv().is_ok() {}
        let (custom, review) = cx.update(|window, cx| {
            let panel = panel.read(cx);
            let custom = panel.custom.clone();
            let review = panel.review.clone();
            window.focus(&custom.focus_handle(cx), cx);
            (custom, review)
        });
        set_text(cx, &custom, "New instructions");
        cx.run_until_parked_with_frame();
        cx.update(|window, cx| window.focus(&review.focus_handle(cx), cx));
        draw(cx);
        let (_, update) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            update,
            json!({"patch": {"sourceControlWritingStyle": {"customInstructions": "New instructions"}}})
        );
    }

    #[gpui::test]
    fn project_style_write_sends_the_whole_style_object(cx: &mut gpui::TestAppContext) {
        let project_id = "p-primary";
        let projects = HashMap::from([("repo".to_owned(), vec![project_id.to_owned()])]);
        let settings = json!({
            "sourceControlWritingStyle": {
                "mode": "repo_conventions",
                "customInstructions": "",
                "followChangeRequestTemplates": true
            },
            "projectSettingsOverrides": {
                project_id: {"sourceControlWritingStyle": style()}
            }
        });
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                vec![project("repo", &[PRIMARY])],
            ),
            config(settings),
            projects,
        );
        set_scope(&panel, cx, Some("repo"), Some(PRIMARY));
        while calls.try_recv().is_ok() {}
        click(cx, "settings-source-control-writing-style");
        click(cx, "settings-source-control-writing-style-1");
        let (_, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["projectSettingsOverrides"][project_id]["sourceControlWritingStyle"],
            json!({
                "mode": "conventional_commits",
                "customInstructions": "Keep this.",
                "followChangeRequestTemplates": false
            })
        );
    }

    #[gpui::test]
    fn mixed_style_applies_instructions_to_every_target(cx: &mut gpui::TestAppContext) {
        let linked = "linked-mixed";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope(
                vec![
                    environment(PRIMARY, "Primary", read_write()),
                    environment(linked, "Linked", read_write()),
                ],
                Vec::new(),
            ),
            config(json!({"sourceControlWritingStyle": style()})),
            HashMap::new(),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_linked_config(
                    linked.to_owned(),
                    config(json!({"sourceControlWritingStyle": {
                        "mode": "conventional_commits",
                        "customInstructions": "",
                        "followChangeRequestTemplates": true
                    }})),
                    cx,
                );
            });
        });
        draw(cx);
        while primary_calls.try_recv().is_ok() {}
        while linked_calls.try_recv().is_ok() {}
        assert!(
            cx.debug_bounds("settings-writing-style-write-all")
                .is_some()
        );
        click(cx, "settings-writing-style-write-all");
        let input = cx.update(|_, cx| panel.read(cx).all_instructions.clone());
        set_text(cx, &input, "Be terse.");
        draw(cx);
        assert!(
            cx.debug_bounds("settings-writing-style-apply-all")
                .is_some()
        );
        click(cx, "settings-writing-style-apply-all");
        let primary = expect_call(&primary_calls, Call::UpdateSettings).1;
        let linked_payload = expect_call(&linked_calls, Call::UpdateSettings).1;
        let expected = json!({"patch": {"sourceControlWritingStyle": {
            "mode": "custom",
            "customInstructions": "Be terse."
        }}});
        assert_eq!(primary, expected);
        assert_eq!(linked_payload, expected);
        let (primary_templates, linked_templates) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.config.environment_value(Field::FollowTemplates),
                panel.configs[linked].environment_value(Field::FollowTemplates),
            )
        });
        assert_eq!(primary_templates, json!(false));
        assert_eq!(linked_templates, json!(true));
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn aggregate_review_guide_uses_a_model_both_machines_support(cx: &mut gpui::TestAppContext) {
        let linked = "linked-compatible-review";
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![
                    environment(PRIMARY, "Primary", read_write()),
                    environment(linked, "Linked", read_write()),
                ],
                Vec::new(),
            ),
            SourceControlConfig::default(),
            HashMap::new(),
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let linked_catalog = Catalog::decode(json!({
            "providers": [{
                "instanceId": "claudeAgent",
                "driver": "claudeAgent",
                "status": "ready",
                "enabled": true,
                "installed": true,
                "models": [{"slug": "claude-a", "name": "Claude A", "isCustom": false}]
            }],
            "settings": {"reviewGuidesEnabled": true}
        }))
        .unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(
                    Some(catalog(json!({
                        "reviewGuidesEnabled": true,
                        "textGenerationModelSelection": {"instanceId": "codex", "model": "a"}
                    }))),
                    cx,
                );
                panel.set_environment_catalog(linked.to_owned(), linked_catalog, cx);
            })
        });
        click(cx, "settings-review-guide-model");
        let expected = json!({"patch": {"reviewGuideModelSelection": {
            "instanceId": "claudeAgent",
            "model": "claude-a"
        }}});
        assert_eq!(update_settings_payloads(&calls), [expected.clone()]);
        assert_eq!(update_settings_payloads(&linked_calls), [expected]);
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn review_guide_model_switch_and_picker_write_a_dedicated_model(cx: &mut gpui::TestAppContext) {
        let settings = json!({
            "reviewGuidesEnabled": true,
            "textGenerationModelSelection": {"instanceId": "codex", "model": "a"}
        });
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                Vec::new(),
            ),
            config(settings.clone()),
            HashMap::new(),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(Some(catalog(settings)), cx)
            })
        });
        draw(cx);
        while calls.try_recv().is_ok() {}
        click(cx, "settings-review-guide-model");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"reviewGuideModelSelection": {"instanceId": "codex", "model": "a"}}})
        );
        answer(&panel, cx, token, CallEvent::Done(json!({})));
        let settings = json!({
            "reviewGuidesEnabled": true,
            "textGenerationModelSelection": {"instanceId": "codex", "model": "a"},
            "reviewGuideModelSelection": {"instanceId": "codex", "model": "a"}
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(config(settings), HashMap::new(), cx)
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-model-pill-3").is_some());
        click(cx, "settings-model-pill-3");
        assert!(cx.debug_bounds("model-row-0").is_some());
        click(cx, "model-row-1");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"reviewGuideModelSelection": {"instanceId": "codex", "model": "b"}}})
        );
        answer(&panel, cx, token, CallEvent::Done(json!({})));
        let settings = json!({
            "reviewGuidesEnabled": true,
            "textGenerationModelSelection": {"instanceId": "codex", "model": "a"},
            "reviewGuideModelSelection": {"instanceId": "codex", "model": "b"}
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(config(settings), HashMap::new(), cx)
            })
        });
        draw(cx);
        click(cx, "settings-review-guide-model");
        let (_, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"reviewGuideModelSelection": null}})
        );
    }

    #[gpui::test]
    fn writer_model_switch_and_picker_write_a_dedicated_model(cx: &mut gpui::TestAppContext) {
        let settings = json!({
            "textGenerationModelSelection": {"instanceId": "codex", "model": "a"}
        });
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                Vec::new(),
            ),
            config(settings.clone()),
            HashMap::new(),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(Some(catalog(settings)), cx)
            })
        });
        draw(cx);
        while calls.try_recv().is_ok() {}
        click(cx, "settings-source-control-advanced");
        click(cx, "settings-writer-model");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"sourceControlWriterModelSelection": {"instanceId": "codex", "model": "a"}}})
        );
        answer(&panel, cx, token, CallEvent::Done(json!({})));
        let settings = json!({
            "textGenerationModelSelection": {"instanceId": "codex", "model": "a"},
            "sourceControlWriterModelSelection": {"instanceId": "codex", "model": "a"}
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(config(settings), HashMap::new(), cx)
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-model-pill-4").is_some());
        click(cx, "settings-model-pill-4");
        click(cx, "model-row-1");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"sourceControlWriterModelSelection": {"instanceId": "codex", "model": "b"}}})
        );
        answer(&panel, cx, token, CallEvent::Done(json!({})));
        let settings = json!({
            "textGenerationModelSelection": {"instanceId": "codex", "model": "a"},
            "sourceControlWriterModelSelection": {"instanceId": "codex", "model": "b"}
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(config(settings), HashMap::new(), cx)
            })
        });
        draw(cx);
        click(cx, "settings-writer-model");
        let (_, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"sourceControlWriterModelSelection": null}})
        );
    }

    #[gpui::test]
    fn linked_writer_picker_discovers_and_writes_a_text_only_generator(
        cx: &mut gpui::TestAppContext,
    ) {
        let linked = "linked-text-discovery";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope(
                vec![
                    environment(PRIMARY, "Primary", read_write()),
                    environment(linked, "Linked", read_write()),
                ],
                Vec::new(),
            ),
            config(json!({})),
            HashMap::new(),
        );
        let primary_settings = json!({
            "textGenerators": {
                "primary-gen": {
                    "kind": "openaiCompatible",
                    "baseUrl": "https://api.openai.com/v1",
                    "apiKey": "x",
                    "enabled": true
                }
            },
            "textGenerationModelSelection": {"instanceId": "primary-gen", "model": "primary-a"}
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(Some(catalog(primary_settings)), cx);
                panel.set_text_targets(
                    vec![PickerInstance {
                        instance_id: "primary-gen".to_owned(),
                        mark: crate::providers::Mark {
                            driver: "openai".to_owned(),
                            display_name: "Primary Gen".to_owned(),
                            badge: None,
                        },
                        name: "Primary Gen".to_owned(),
                        unavailable: None,
                        models: Vec::new(),
                        driver: "openai".to_owned(),
                        text_only: true,
                    }],
                    cx,
                );
            })
        });
        let linked_catalog = Catalog::decode(json!({
            "providers": [{
                "instanceId": "codex",
                "driver": "codex",
                "status": "ready",
                "enabled": true,
                "installed": true,
                "models": [{"slug": "agent-a", "name": "Agent A", "isCustom": false}]
            }],
            "settings": {
                "textGenerators": {
                    "linked-gen": {
                        "kind": "openaiCompatible",
                        "baseUrl": "https://api.openai.com/v1",
                        "apiKey": "x",
                        "enabled": true
                    }
                },
                "textGenerationModelSelection": {"instanceId": "linked-gen", "model": "gen-a"},
                "sourceControlWriterModelSelection": {"instanceId": "linked-gen", "model": "gen-a"}
            }
        }))
        .unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(linked.to_owned(), linked_catalog, cx)
            })
        });
        let (model_token, payload) = expect_call(&linked_calls, Call::ListTextGeneratorModels);
        assert_eq!(payload["id"], "linked-gen");
        assert_eq!(payload["config"]["baseUrl"], "https://api.openai.com/v1");
        answer(
            &panel,
            cx,
            model_token,
            CallEvent::Done(json!({"models": [
                {"id": "gen-a", "name": "Gen A"},
                {"id": "gen-b", "name": "Gen B"}
            ]})),
        );
        set_scope(&panel, cx, None, Some(linked));
        let instances = cx.update(|_, cx| panel.read(cx).writer_instances_for(linked, false, &[]));
        assert_eq!(
            instances
                .iter()
                .map(|instance| instance.instance_id.as_str())
                .collect::<Vec<_>>(),
            ["codex", "linked-gen"]
        );
        draw(cx);
        while primary_calls.try_recv().is_ok() {}
        while linked_calls.try_recv().is_ok() {}
        click(cx, "settings-source-control-advanced");
        click(cx, "settings-model-pill-4");
        assert!(cx.debug_bounds("model-row-1").is_some());
        click(cx, "model-row-1");
        let (_, payload) = expect_call(&linked_calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"sourceControlWriterModelSelection": {
                "instanceId": "linked-gen",
                "model": "gen-b"
            }}})
        );
        assert!(primary_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn writer_picker_keeps_a_primary_text_generator_selection(cx: &mut gpui::TestAppContext) {
        let settings = json!({
            "textGenerators": {
                "primary-gen": {
                    "kind": "openaiCompatible",
                    "baseUrl": "https://api.openai.com/v1",
                    "apiKey": "x",
                    "enabled": true
                }
            },
            "textGenerationModelSelection": {"instanceId": "primary-gen", "model": "gen-a"},
            "sourceControlWriterModelSelection": {"instanceId": "primary-gen", "model": "gen-a"}
        });
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                Vec::new(),
            ),
            config(settings.clone()),
            HashMap::new(),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(Some(catalog(settings)), cx);
                panel.set_text_targets(
                    vec![PickerInstance {
                        instance_id: "primary-gen".to_owned(),
                        mark: crate::providers::Mark {
                            driver: "openai".to_owned(),
                            display_name: "Primary Gen".to_owned(),
                            badge: None,
                        },
                        name: "Primary Gen".to_owned(),
                        unavailable: None,
                        models: vec![
                            ext::generator_model("gen-a", "Gen A"),
                            ext::generator_model("gen-b", "Gen B"),
                        ],
                        driver: "openai".to_owned(),
                        text_only: true,
                    }],
                    cx,
                );
            })
        });
        draw(cx);
        while calls.try_recv().is_ok() {}
        click(cx, "settings-source-control-advanced");
        click(cx, "settings-model-pill-4");
        click(cx, "model-row-1");
        let (_, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"sourceControlWriterModelSelection": {
                "instanceId": "primary-gen",
                "model": "gen-b"
            }}})
        );
    }

    #[gpui::test]
    fn linked_writer_generators_follow_managed_policy_and_read_only_scope(
        cx: &mut gpui::TestAppContext,
    ) {
        let managed = "linked-managed-generators";
        let (managed_actions, managed_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(managed, Some(managed_actions));
        let (panel, _calls, ref mut cx) = open(
            cx,
            scope(
                vec![
                    environment(PRIMARY, "Primary", read_write()),
                    environment(managed, "Managed", read_write()),
                ],
                Vec::new(),
            ),
            config(json!({})),
            HashMap::new(),
        );
        let managed_catalog = Catalog::decode(json!({
            "providers": [{
                "instanceId": "codex",
                "driver": "codex",
                "status": "ready",
                "enabled": true,
                "installed": true,
                "models": [{"slug": "agent-a", "name": "Agent A", "isCustom": false}]
            }],
            "managedPolicy": {"limits": {"providers": {"allowedDrivers": ["codex"]}}},
            "settings": {
                "textGenerators": {
                    "managed-gen": {
                        "kind": "openaiCompatible",
                        "baseUrl": "https://api.openai.com/v1",
                        "apiKey": "x",
                        "enabled": true
                    }
                },
                "textGenerationModelSelection": {"instanceId": "managed-gen", "model": "gen-a"}
            }
        }))
        .unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(managed.to_owned(), managed_catalog, cx)
            })
        });
        assert!(managed_calls.try_recv().is_err());
        let instances = cx.update(|_, cx| panel.read(cx).writer_instances_for(managed, false, &[]));
        assert_eq!(
            instances
                .iter()
                .map(|instance| instance.instance_id.as_str())
                .collect::<Vec<_>>(),
            ["codex"]
        );
        crate::environments::set_sender_for_test(managed, None);

        let read_only = "linked-read-only-generators";
        let (read_actions, read_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(read_only, Some(read_actions));
        let (panel, _calls, ref mut cx) = open(
            cx,
            scope(
                vec![
                    environment(PRIMARY, "Primary", read_write()),
                    environment(read_only, "Read only", grants(&["orchestration:read"])),
                ],
                Vec::new(),
            ),
            config(json!({})),
            HashMap::new(),
        );
        let read_catalog = Catalog::decode(json!({
            "providers": [],
            "settings": {
                "textGenerators": {
                    "linked-gen": {
                        "kind": "openaiCompatible",
                        "baseUrl": "https://api.openai.com/v1",
                        "apiKey": "x",
                        "enabled": true
                    }
                },
                "sourceControlWriterModelSelection": {"instanceId": "linked-gen", "model": "gen-a"}
            }
        }))
        .unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(read_only.to_owned(), read_catalog, cx)
            })
        });
        assert!(read_calls.try_recv().is_err());
        let instances =
            cx.update(|_, cx| panel.read(cx).writer_instances_for(read_only, false, &[]));
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].instance_id, "linked-gen");
        assert_eq!(
            instances[0]
                .models
                .iter()
                .map(|model| model.slug.as_str())
                .collect::<Vec<_>>(),
            ["gen-a"]
        );
        crate::environments::set_sender_for_test(read_only, None);
    }

    #[gpui::test]
    fn project_model_switches_store_null_and_keep_other_overrides(cx: &mut gpui::TestAppContext) {
        let project_id = "p-primary";
        let projects = HashMap::from([("repo".to_owned(), vec![project_id.to_owned()])]);
        let settings = json!({
            "reviewGuidesEnabled": true,
            "textGenerationModelSelection": {"instanceId": "codex", "model": "a"},
            "sourceControlWritingStyle": style(),
            "projectSettingsOverrides": {
                project_id: {
                    "sourceControlWritingStyle": style(),
                    "reviewGuideModelSelection": {"instanceId": "codex", "model": "a"},
                    "sourceControlWriterModelSelection": {"instanceId": "codex", "model": "a"}
                }
            }
        });
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                vec![project("repo", &[PRIMARY])],
            ),
            config(settings.clone()),
            projects,
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(Some(catalog(settings)), cx)
            })
        });
        set_scope(&panel, cx, Some("repo"), Some(PRIMARY));
        draw(cx);
        while calls.try_recv().is_ok() {}
        click(cx, "settings-review-guide-model");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        let entry = &payload["patch"]["projectSettingsOverrides"][project_id];
        assert_eq!(entry["reviewGuideModelSelection"], Value::Null);
        assert_eq!(
            entry["sourceControlWritingStyle"],
            json!({
                "mode": "repo_conventions",
                "customInstructions": "Keep this.",
                "followChangeRequestTemplates": false
            })
        );
        answer(&panel, cx, token, CallEvent::Done(json!({})));
        click(cx, "settings-source-control-advanced");
        click(cx, "settings-writer-model");
        let (_, payload) = expect_call(&calls, Call::UpdateSettings);
        let entry = &payload["patch"]["projectSettingsOverrides"][project_id];
        assert_eq!(entry["sourceControlWriterModelSelection"], Value::Null);
        assert_eq!(
            entry["sourceControlWritingStyle"]["customInstructions"],
            json!("Keep this.")
        );
    }

    #[gpui::test]
    fn read_only_scope_blocks_writes_and_stale_config_is_ignored(cx: &mut gpui::TestAppContext) {
        let linked = "linked-read-only";
        let read_only = Environment {
            writable: true,
            ..environment(linked, "Linked", grants(&["orchestration:read"]))
        };
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write()), read_only],
                Vec::new(),
            ),
            config(json!({"reviewGuidesEnabled": false})),
            HashMap::new(),
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_linked_config(
                    linked.to_owned(),
                    config(json!({"reviewGuidesEnabled": true})),
                    cx,
                );
            });
        });
        draw(cx);
        while primary_calls.try_recv().is_ok() {}
        while linked_calls.try_recv().is_ok() {}
        click(cx, "settings-review-guides");
        assert!(update_settings_payloads(&primary_calls).is_empty());
        assert!(update_settings_payloads(&linked_calls).is_empty());
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn stale_write_response_does_not_roll_back_a_newer_config(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                Vec::new(),
            ),
            config(json!({"reviewGuidesEnabled": false})),
            HashMap::new(),
        );
        draw(cx);
        while calls.try_recv().is_ok() {}
        click(cx, "settings-review-guides");
        let (token, _) = expect_call(&calls, Call::UpdateSettings);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(
                    config(json!({"reviewGuidesEnabled": false, "defaultAutoPull": true})),
                    HashMap::new(),
                    cx,
                );
            });
        });
        answer(&panel, cx, token, CallEvent::Failed("no".to_owned()));
        let (review_guides, auto_pull) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.config.environment_value(Field::ReviewGuides),
                panel.config.environment_value(Field::AutoPull),
            )
        });
        assert_eq!(review_guides, json!(false));
        assert_eq!(auto_pull, json!(true));
    }

    #[gpui::test]
    fn follow_templates_switch_and_reset_preserve_style_siblings(cx: &mut gpui::TestAppContext) {
        let settings = json!({"sourceControlWritingStyle": style()});
        let (panel, calls, ref mut cx) = open(
            cx,
            scope(
                vec![environment(PRIMARY, "Primary", read_write())],
                Vec::new(),
            ),
            config(settings),
            HashMap::new(),
        );
        draw(cx);
        while calls.try_recv().is_ok() {}
        click(cx, "settings-source-control-advanced");
        assert!(cx.debug_bounds("settings-follow-templates-reset").is_some());
        click(cx, "settings-follow-templates-reset");
        let (token, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"sourceControlWritingStyle": {
                "followChangeRequestTemplates": true
            }}})
        );
        let (mode, instructions) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.config.environment_value(Field::StyleMode),
                panel.config.environment_value(Field::StyleInstructions),
            )
        });
        assert_eq!(mode, json!("repo_conventions"));
        assert_eq!(instructions, json!("Keep this."));
        answer(&panel, cx, token, CallEvent::Done(json!({})));

        let settings = json!({"sourceControlWritingStyle": style()});
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(config(settings), HashMap::new(), cx)
            })
        });
        draw(cx);
        click(cx, "settings-follow-templates");
        let (_, payload) = expect_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"sourceControlWritingStyle": {
                "followChangeRequestTemplates": true
            }}})
        );
    }

    #[gpui::test]
    fn stale_linked_config_responses_are_ignored(cx: &mut gpui::TestAppContext) {
        let linked = "linked-stale-config";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _calls, ref mut cx) = open(
            cx,
            scope(
                vec![
                    environment(PRIMARY, "Primary", read_write()),
                    environment(linked, "Linked", read_write()),
                ],
                Vec::new(),
            ),
            config(json!({})),
            HashMap::new(),
        );
        set_scope(&panel, cx, None, None);
        let (token, _) = expect_call(&linked_calls, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_linked_config(
                    linked.to_owned(),
                    config(json!({"reviewGuidesEnabled": true})),
                    cx,
                );
            });
        });
        answer(
            &panel,
            cx,
            token,
            CallEvent::Done(json!({"settings": {"reviewGuidesEnabled": false}})),
        );
        let review_guides = cx
            .update(|_, cx| panel.read(cx).configs[linked].environment_value(Field::ReviewGuides));
        assert_eq!(review_guides, json!(true));

        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(linked, PermissionState::denied(), cx)
            });
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_linked_config(
                    linked.to_owned(),
                    config(json!({"reviewGuidesEnabled": false})),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| !panel.read(cx).configs.contains_key(linked)));
        crate::environments::set_sender_for_test(linked, None);
    }
}
