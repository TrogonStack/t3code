//! `WorktreesSettingsPanel` (WorktreesSettings.tsx), with `WorktreesDirectoryRow` and
//! `WorktreeCleanupSection` (StorageSettings.tsx), `BranchNamingSettings.tsx` and
//! `WorktreeSubmodulesRow` (ProjectDefaultsSettings.tsx).

use super::super::components::{disclosure, note_row};
use super::*;
use crate::localization::settings_text as tr;
use crate::settings_labs::ScopeData;
use crate::settings_worktrees as worktrees;
use gpui::{ElementId, SharedString};

const RESET: &str = "Reset to default";

fn capabilities_of(catalog: &crate::providers::Catalog) -> worktrees::Capabilities {
    worktrees::Capabilities {
        storage_cleanup: catalog.storage_cleanup(),
        storage_cleanup_run: catalog.storage_cleanup_run(),
        project_worktree_cleanup: catalog.project_worktree_cleanup(),
        settled_worktree_cleanup: catalog.settled_worktree_cleanup(),
        worktrees_directory: catalog.worktrees_directory(),
    }
}

impl WorktreeEnvironmentSettings {
    pub(super) fn from_catalog(catalog: &crate::providers::Catalog) -> Self {
        Self {
            config: catalog.source_control().clone(),
            capabilities: capabilities_of(catalog),
            config_loaded: true,
            capabilities_known: true,
            thread_auto_settlement_scope: catalog.thread_auto_settlement_scope(),
            managed_policy: catalog.managed_policy.clone(),
        }
    }
}

impl ScopedPanel {
    /// Loads the selected environments' settings through their own connections, so capability
    /// gating and mixed values follow every machine rather than only the attached one. Threads
    /// reuses the same lane for its environment-wide rows and policy state.
    pub(super) fn sync_worktree_environments(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.page, Page::Worktrees | Page::Threads) {
            return;
        }
        let catalog = self.chips.catalog();
        let primary = self
            .worktree_environments
            .entry("primary".to_owned())
            .or_default();
        primary.config = self.config.clone();
        primary.config_loaded = true;
        match catalog {
            Some(catalog) => {
                let decoded = WorktreeEnvironmentSettings::from_catalog(catalog);
                primary.capabilities = decoded.capabilities;
                primary.capabilities_known = true;
                primary.thread_auto_settlement_scope = decoded.thread_auto_settlement_scope;
                primary.managed_policy = decoded.managed_policy;
            }
            None => {
                primary.capabilities = worktrees::Capabilities::default();
                primary.capabilities_known = false;
                primary.thread_auto_settlement_scope = false;
                primary.managed_policy = None;
            }
        }
        let data = self.scope.read(cx).data().clone();
        let readable: HashSet<&str> = data
            .environments
            .iter()
            .filter(|environment| {
                environment.connected
                    && (environment.id == "primary"
                        || environment
                            .permission
                            .grants(ScopeRequirement::OrchestrationRead))
            })
            .map(|environment| environment.id.as_str())
            .collect();
        let connected: HashSet<&str> = data
            .environments
            .iter()
            .filter(|environment| environment.connected)
            .map(|environment| environment.id.as_str())
            .collect();
        // Threads can receive a full catalog from its environment follower even when this
        // session cannot issue the Worktrees tab's own orchestration read.
        let retain = |id: &str| {
            readable.contains(id) || (self.page == Page::Threads && connected.contains(id))
        };
        self.worktree_environments.retain(|id, _| retain(id));
        self.worktree_config_requests.retain(|_, id| retain(id));
        self.worktree_config_failed.retain(|id, _| retain(id));
        self.worktree_pending
            .retain(|_, pending| retain(&pending.environment));
        for environment in &data.environments {
            if environment.id == "primary" || !readable.contains(environment.id.as_str()) {
                continue;
            }
            if self
                .worktree_environments
                .get(&environment.id)
                .is_some_and(|settings| settings.capabilities_known)
            {
                continue;
            }
            if self
                .worktree_config_requests
                .values()
                .any(|id| id == &environment.id)
            {
                continue;
            }
            if self.worktree_config_failed.get(&environment.id) == Some(&environment.permission) {
                continue;
            }
            let Some(sender) = crate::environments::sender(&environment.id) else {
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
                self.worktree_config_requests
                    .insert(token, environment.id.clone());
            }
        }
    }

    /// Scope data with `writable` meaning this app can send to the environment.
    pub(super) fn writable_scope_data(&self, cx: &App) -> ScopeData {
        let mut data = self.scope.read(cx).data().clone();
        for environment in &mut data.environments {
            environment.writable = environment.connected
                && (environment.id == "primary"
                    || crate::environments::sender(&environment.id).is_some());
        }
        data
    }

    pub(super) fn worktree_selected_ids(&self, cx: &App) -> Vec<String> {
        let scope = self.scope.read(cx);
        let selected: HashSet<String> =
            worktrees::scope_environment_ids(scope.search(), scope.data())
                .into_iter()
                .collect();
        scope
            .data()
            .environments
            .iter()
            .filter(|environment| selected.contains(&environment.id))
            .map(|environment| environment.id.clone())
            .collect()
    }

    /// Selected environments whose capabilities are known: the web's `connectedEnvironments`.
    pub(super) fn worktree_connected_ids(&self, cx: &App) -> Vec<String> {
        let data = self.scope.read(cx).data();
        self.worktree_selected_ids(cx)
            .into_iter()
            .filter(|id| {
                data.environments
                    .iter()
                    .find(|environment| &environment.id == id)
                    .is_some_and(|environment| environment.connected)
                    && self
                        .worktree_environments
                        .get(id)
                        .is_some_and(|settings| settings.capabilities_known)
            })
            .collect()
    }

    pub(super) fn worktree_representative(&self, cx: &App) -> Option<String> {
        let connected = self.worktree_connected_ids(cx);
        connected
            .iter()
            .find(|id| id.as_str() == "primary")
            .cloned()
            .or_else(|| connected.first().cloned())
    }

    pub(super) fn worktree_directory_mixed(&self, cx: &App) -> bool {
        let connected = self.worktree_connected_ids(cx);
        let Some(first) = connected.first() else {
            return false;
        };
        let value = self
            .worktree_environments
            .get(first)
            .map(|settings| settings.config.environment_value(Field::WorktreesDir))
            .unwrap_or_default();
        connected.iter().skip(1).any(|id| {
            self.worktree_environments
                .get(id)
                .map(|settings| settings.config.environment_value(Field::WorktreesDir))
                != Some(value.clone())
        })
    }

    /// The environments a scoped write reaches: connected, writable, with settings loaded.
    pub(super) fn worktree_write_targets(&self, cx: &App) -> Result<Vec<String>, String> {
        let data = self.writable_scope_data(cx);
        let scope = self.scope.read(cx);
        let resolved = resolve(scope.search(), &data);
        if let Scope::Unavailable(message) = &resolved {
            return Err((*message).to_owned());
        }
        if let Scope::Environment(id) = &resolved
            && let Some(environment) = data.environments.iter().find(|e| &e.id == id)
        {
            if !environment.connected {
                return Err(tr(
                    "Reconnect the selected environment to change this setting.",
                ));
            }
            if !environment.writable {
                return Err(format!(
                    "Settings of {} cannot be changed from this app yet.",
                    environment.label
                ));
            }
        }
        let selected: HashSet<String> = worktrees::scope_environment_ids(scope.search(), &data)
            .into_iter()
            .collect();
        let targets: Vec<String> = data
            .environments
            .iter()
            .filter(|environment| {
                selected.contains(&environment.id) && environment.connected && environment.writable
            })
            .filter(|environment| {
                !matches!(resolved, Scope::Project(_))
                    || !self
                        .checkout_ids(&environment.id, scope.search().project.as_deref())
                        .is_empty()
            })
            .map(|environment| environment.id.clone())
            .collect();
        if let Some(message) = crate::settings_maintenance::permission_block(&data, &targets) {
            return Err(message);
        }
        if self.page == Page::Threads {
            if targets.iter().any(|id| {
                !self
                    .worktree_environments
                    .get(id)
                    .is_some_and(|settings| settings.config_loaded && settings.capabilities_known)
            }) {
                return Err("Waiting for settings from the selected environments.".into());
            }
            if self
                .worktree_pending
                .values()
                .any(|pending| targets.contains(&pending.environment))
            {
                return Err("Saving settings on the selected environments.".into());
            }
        }
        let targets: Vec<_> = targets
            .into_iter()
            .filter(|id| {
                self.worktree_environments
                    .get(id)
                    .is_some_and(|settings| settings.config_loaded)
            })
            .collect();
        if targets.is_empty() {
            return Err(if matches!(resolved, Scope::Project(_)) {
                tr(
                    "Connect the selected checkouts, or update their environments, to save a project override.",
                )
            } else {
                tr("Reconnect the selected environment to change this setting.")
            });
        }
        Ok(targets)
    }

    fn sender_for(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn merged_storage(config: &SourceControlConfig) -> serde_json::Map<String, Value> {
        let storage = config.environment_value(Field::StorageCleanup);
        let mut merged = worktrees::default_storage_cleanup()
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (name, value) in storage.as_object().into_iter().flatten() {
            merged[name.as_str()] = value.clone();
        }
        merged
    }

    fn rules_for(&self, environment: &str, ctx: &Ctx) -> serde_json::Map<String, Value> {
        let settings = self.worktree_environments.get(environment);
        let storage = settings
            .map(|settings| settings.config.environment_value(Field::StorageCleanup))
            .unwrap_or_else(|| self.config.environment_value(Field::StorageCleanup));
        let policy = if ctx.in_project {
            settings
                .map(|settings| {
                    settings.config.effective(
                        Field::WorktreeCleanup,
                        self.checkout_ids(environment, ctx.project.as_deref()),
                        true,
                    )
                })
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        worktrees::resolve_rules(&storage, &policy)
    }

    fn worktree_capability_all(
        &self,
        cx: &App,
        capability: impl Fn(worktrees::Capabilities) -> bool,
    ) -> bool {
        let connected = self.worktree_connected_ids(cx);
        !connected.is_empty()
            && connected.iter().all(|id| {
                self.worktree_environments
                    .get(id)
                    .is_some_and(|settings| capability(settings.capabilities))
            })
    }

    /// `ruleStatus` of StorageSettings.tsx: the selected machines disagree on this rule.
    fn rule_status(&self, key: &str, ctx: &Ctx, cx: &App) -> Option<SharedString> {
        let connected = self.worktree_connected_ids(cx);
        let representative = self.worktree_representative(cx)?;
        let expected = self
            .rules_for(&representative, ctx)
            .get(key)
            .cloned()
            .unwrap_or(Value::Null);
        let mixed = connected
            .iter()
            .any(|id| self.rules_for(id, ctx).get(key) != Some(&expected));
        mixed.then(|| SharedString::new_static("Mixed across selected machines"))
    }

    /// Writes Worktrees settings to every writable selected environment, each from its own
    /// settings so a storage cleanup patch never carries another machine's values.
    pub(super) fn write_worktree(
        &mut self,
        changes: Vec<(Field, Option<Value>)>,
        rule: Option<(&'static str, Value)>,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.ctx(cx);
        if changes
            .iter()
            .any(|(field, _)| self.gate(*field, cx).is_some())
        {
            return;
        }
        let Ok(targets) = self.worktree_write_targets(cx) else {
            return;
        };
        for (field, _) in &changes {
            if let Some(line) = self
                .lines
                .iter_mut()
                .find(|line| line.key == Key::Field(*field))
            {
                line.draft = None;
            }
        }
        for environment in targets {
            let Some(sender) = self.sender_for(&environment) else {
                continue;
            };
            let Some(settings) = self.worktree_environments.get(&environment).cloned() else {
                continue;
            };
            let members = ctx
                .in_project
                .then(|| self.checkout_ids(&environment, ctx.project.as_deref()));
            let environment_changes = match &rule {
                Some((key, value)) if ctx.in_project => {
                    let mut rules = self.rules_for(&environment, &ctx);
                    rules.insert((*key).to_owned(), value.clone());
                    vec![(
                        Field::WorktreeCleanup,
                        Some(json!({"mode": "custom", "rules": rules})),
                    )]
                }
                Some((key, value)) => {
                    let mut storage = Self::merged_storage(&settings.config);
                    storage.insert((*key).to_owned(), value.clone());
                    vec![(Field::StorageCleanup, Some(Value::Object(storage)))]
                }
                None => changes
                    .iter()
                    .map(|(field, value)| {
                        let custom = *field == Field::WorktreeCleanup
                            && value.as_ref().is_some_and(|value| {
                                value.get("mode").and_then(Value::as_str) == Some("custom")
                                    && value
                                        .get("rules")
                                        .and_then(Value::as_object)
                                        .is_some_and(|rules| rules.is_empty())
                            });
                        if custom {
                            let rules = self.rules_for(&environment, &ctx);
                            (*field, Some(json!({"mode": "custom", "rules": rules})))
                        } else {
                            (*field, value.clone())
                        }
                    })
                    .collect(),
            };
            let patch = settings.config.patch(&environment_changes, members);
            let mut next = settings.clone();
            next.config.apply(&environment_changes, members);
            let previous = self
                .worktree_environments
                .insert(environment.clone(), next)
                .unwrap_or_default();
            if environment == "primary" {
                self.config = self.worktree_environments[&environment].config.clone();
            }
            let token = self.next_token;
            self.next_token += 1;
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: patch,
            };
            if sender.try_send(action).is_ok() {
                self.worktree_pending.insert(
                    token,
                    PendingWorktreeWrite {
                        environment,
                        previous: previous.config,
                    },
                );
            } else {
                if environment == "primary" {
                    self.config = previous.config.clone();
                }
                self.worktree_environments.insert(environment, previous);
            }
        }
        cx.notify();
    }

    pub(super) fn worktrees(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            self.creation(ctx, window, cx),
            self.branches(ctx, window, cx),
            self.cleanup(ctx, window, cx),
        ]
    }

    fn creation(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        if !ctx.in_project
            && self.worktree_capability_all(cx, |capabilities| capabilities.worktrees_directory)
        {
            let field = Field::WorktreesDir;
            rows.push(self.setting(
                ids!("storage-worktrees-location"),
                "Worktree location",
                tr("Folder where new worktrees are created, on any drive, such as D:\\worktrees or ~/worktrees. Existing worktrees stay where they are. Leave empty to use the T3 home folder."),
                field,
                self.reset("settings-worktrees-location-reset", RESET, &[field], ctx, window, cx),
                self.line(field, 288., self.gate(field, cx).is_some(), window, cx),
                None,
                ctx,
                window,
                cx,
            ));
        }
        rows.push(self.setting(
            ids!("start-from-origin"),
            "Start from remote",
            "Uses the latest commit of the base branch’s tracked remote branch, even if its name differs. Otherwise uses the same-named branch on origin. Uses your local branch if that remote branch is missing.",
            Field::StartFromOrigin,
            self.reset(
                "settings-start-from-origin-reset",
                RESET,
                &[Field::StartFromOrigin],
                ctx,
                window,
                cx,
            ),
            self.flag(
                "settings-start-from-origin",
                Field::StartFromOrigin,
                ctx,
                window,
                cx,
            ),
            None,
            ctx,
            window,
            cx,
        ));
        let submodules = self.submodules(ctx, window, cx);
        let view = cx.entity();
        rows.push(disclosure(
            "settings-worktree-creation-advanced",
            self.advanced_open,
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.advanced_open = !this.advanced_open;
                    cx.notify();
                })
            }),
            vec![submodules],
            window,
            cx,
        ));
        section(tr("Creation"), group(rows, cx)).into_any_element()
    }

    fn submodules(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = Field::Submodules;
        let value = self.value(field, ctx);
        let reset = if ctx.in_project {
            None
        } else {
            self.reset(
                "settings-worktree-submodules-reset",
                RESET,
                &[field],
                ctx,
                window,
                cx,
            )
        };
        self.setting(
            ids!("worktree-submodules"),
            "Submodules",
            worktrees::submodules_description(ctx.in_project),
            field,
            reset,
            self.select(
                Pick::Submodules,
                Pick::Submodules.selected(&value),
                160.,
                self.gate(field, cx),
                cx,
            ),
            None,
            ctx,
            window,
            cx,
        )
    }

    fn branches(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.value(Field::BranchMode, ctx);
        let semantic = mode.as_str() == Some("semantic");
        let description = v_flex()
            .gap_1()
            .child(tr(
                "Choose how new worktree branches are named from your first message.",
            ))
            .when(semantic, |column| column.child(worktrees::SEMANTIC_STATUS));
        let mut rows = vec![self.setting(
            ids!("worktree-branch-naming"),
            "Worktree branch naming",
            description,
            Field::BranchMode,
            self.reset(
                "settings-worktree-branch-naming-reset",
                RESET,
                &[Field::BranchMode],
                ctx,
                window,
                cx,
            ),
            self.select(
                Pick::BranchMode,
                Pick::BranchMode.selected(&mode),
                192.,
                self.gate(Field::BranchMode, cx),
                cx,
            ),
            None,
            ctx,
            window,
            cx,
        )];
        match worktrees::BRANCH_MODES[Pick::BranchMode.selected(&mode)].0 {
            "static" => {
                let field = Field::BranchPrefix;
                rows.push(self.setting(
                    ids!("worktree-branch-prefix"),
                    "Branch prefix",
                    tr("For example, t3 or t3/ produces t3/add-search. Leave empty for no prefix."),
                    field,
                    self.reset(
                        "settings-worktree-branch-prefix-reset",
                        RESET,
                        &[field],
                        ctx,
                        window,
                        cx,
                    ),
                    self.line(field, 224., self.gate(field, cx).is_some(), window, cx),
                    None,
                    ctx,
                    window,
                    cx,
                ));
            }
            "custom" => {
                let field = Field::BranchInstructions;
                let instructions = self.text_area(
                    field,
                    "Branch naming instructions",
                    self.gate(field, cx).is_some(),
                    window,
                    cx,
                );
                rows.push(self.setting(
                    ids!("worktree-branch-instructions"),
                    "Branch naming instructions",
                    tr("Appended to the naming prompt. The model returns the complete branch name; no prefix or suffix is added."),
                    field,
                    self.reset(
                        "settings-worktree-branch-instructions-reset",
                        RESET,
                        &[field],
                        ctx,
                        window,
                        cx,
                    ),
                    div().into_any_element(),
                    Some(instructions),
                    ctx,
                    window,
                    cx,
                ));
            }
            _ => {}
        }
        section(tr("Branches"), group(rows, cx)).into_any_element()
    }

    /// The field the cleanup rows' markers and inert state follow.
    fn rules_field(ctx: &Ctx) -> Field {
        if ctx.in_project {
            Field::WorktreeCleanup
        } else {
            Field::StorageCleanup
        }
    }

    /// A rule's switch, `aria-label` as its title.
    fn rule_flag(
        &self,
        id: &'static str,
        key: &'static str,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let checked = self.rules(ctx)[key].as_bool().unwrap_or(false);
        self.rule_switch(id, key, checked, json!(!checked), ctx, window, cx)
    }

    /// A switch that writes `next` to the rule.
    #[allow(clippy::too_many_arguments)]
    fn rule_switch(
        &self,
        id: &'static str,
        key: &'static str,
        checked: bool,
        next: Value,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let why = self.gate(Self::rules_field(ctx), cx);
        let view = cx.entity();
        let toggle: Toggle = if why.is_some() {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| {
                let next = next.clone();
                view.update(cx, |this, cx| {
                    let ctx = this.ctx(cx);
                    this.write_rules(key, next, &ctx, cx)
                })
            })
        };
        Self::inert(id, why, switch(id, checked, toggle, window, cx))
    }

    fn retention_step(
        &self,
        rule: Rule,
        delta: i32,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let id = format!(
            "{}-{}",
            rule.switch_id(),
            if delta > 0 { "increment" } else { "decrement" }
        );
        let icon = if delta > 0 { Icons::Plus } else { Icons::Minus };
        let mut button = div()
            .id(ElementId::from(id.clone()))
            .size(px(24.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .text_color(theme.muted_foreground)
            .child(Icon::new(icon).size(px(14.)));
        if disabled {
            button = button.opacity(0.5);
        } else {
            button = button
                .cursor_pointer()
                .hover(move |style| style.bg(theme.accent))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.step_retention(rule, delta, window, cx)
                }));
        }
        #[cfg(test)]
        let button = button.debug_selector(|| id.clone());
        button.into_any_element()
    }

    /// `RetentionControl`: the days field while on, "Off" otherwise, and the switch.
    fn retention(
        &mut self,
        rule: Rule,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let value = self.rules(ctx)[rule.wire()].clone();
        let saved = value.as_u64();
        let (enabling, switch_focus) = self
            .line_state(Key::Rule(rule))
            .map(|line| (line.retention.enabling, line.switch_focus.clone()))
            .unwrap_or((None, None));
        let on = saved.is_some() || enabling.is_some();
        let disabled = self.gate(Self::rules_field(ctx), cx).is_some();
        let body = if on {
            h_flex()
                .gap_1()
                .items_center()
                .child(self.retention_step(rule, -1, disabled, cx))
                .child(self.line(rule, 56., disabled, window, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(crate::localization::key("fa0ad46087381b40")),
                )
                .child(self.retention_step(rule, 1, disabled, cx))
                .into_any_element()
        } else {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr("Off"))
                .into_any_element()
        };
        let why = self.gate(Self::rules_field(ctx), cx);
        let view = cx.entity();
        let toggle: Toggle = if why.is_some() {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |window, cx| {
                view.update(cx, |this, cx| this.toggle_retention(rule, window, cx))
            })
        };
        let control = match switch_focus {
            Some(handle) => switch_with_focus(
                ElementId::from(rule.switch_id()),
                on,
                toggle,
                handle,
                window,
                cx,
            ),
            None => switch(rule.switch_id(), on, toggle, window, cx),
        };
        #[cfg(test)]
        let control = div()
            .debug_selector(|| format!("{}-switch", rule.switch_id()))
            .child(control)
            .into_any_element();
        let keys = cx.entity();
        h_flex()
            .gap_3()
            .items_center()
            .child(body)
            .child(Self::inert(rule.switch_id(), why, control))
            .on_key_down(move |event, window, cx| {
                keys.update(cx, |this, cx| this.retention_key(rule, event, window, cx))
            })
            .into_any_element()
    }

    fn scope_notice(
        &self,
        message: &'static str,
        choices: Vec<(String, String, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let mut rows = vec![note_row(message, false, cx).into_any_element()];
        for (id, label, secondary) in choices {
            let search = if id == "all" {
                crate::settings_labs::ScopeSearch::default()
            } else {
                crate::settings_labs::ScopeSearch {
                    project: None,
                    machine: Some(id.clone()),
                }
            };
            let scope = self.scope.clone();
            let icon = if id == "all" {
                Icons::Layers
            } else {
                Icons::Server
            };
            let row = h_flex()
                .id(ElementId::from(format!("settings-worktree-scope-{id}")))
                .gap_2()
                .items_center()
                .px_4()
                .py_2()
                .cursor_pointer()
                .hover(|style| style.bg(theme.accent))
                .child(Icon::new(icon).size(px(14.)))
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(div().text_sm().text_color(theme.foreground).child(label)),
                )
                .when(!secondary.is_empty(), |row| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(secondary),
                    )
                })
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(Icon::new(Icons::ChevronRight).size(px(14.))),
                )
                .on_click(move |_, _, cx| {
                    scope.update(cx, |bar, cx| bar.set_scope(search.clone(), cx))
                });
            #[cfg(test)]
            let row = row.debug_selector(|| format!("settings-worktree-scope-{id}"));
            rows.push(row.into_any_element());
        }
        let notice = group(rows, cx);
        #[cfg(test)]
        let notice = notice.debug_selector(|| "settings-worktrees-cleanup-notice".to_owned());
        section(tr("Cleanup"), notice).into_any_element()
    }

    fn project_mode_for(&self, environment: &str, ctx: &Ctx) -> &'static str {
        let policy = self
            .worktree_environments
            .get(environment)
            .map(|settings| {
                settings.config.effective(
                    Field::WorktreeCleanup,
                    self.checkout_ids(environment, ctx.project.as_deref()),
                    true,
                )
            })
            .unwrap_or(Value::Null);
        worktrees::cleanup_mode(&policy)
    }

    fn cleanup(&mut self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let connected = self.worktree_connected_ids(cx);
        if ctx.in_project
            && connected.iter().any(|id| {
                self.worktree_environments
                    .get(id)
                    .is_some_and(|settings| !settings.capabilities.project_worktree_cleanup)
            })
        {
            return self.scope_notice(
                "Update the selected machines to configure project worktree cleanup.",
                vec![("all".to_owned(), tr("Open all environments"), String::new())],
                cx,
            );
        }
        if !connected.iter().all(|id| {
            self.worktree_environments
                .get(id)
                .is_some_and(|settings| settings.capabilities.storage_cleanup)
        }) {
            let data = self.scope.read(cx).data().clone();
            let choices = connected
                .iter()
                .filter(|id| {
                    self.worktree_environments
                        .get(*id)
                        .is_some_and(|settings| settings.capabilities.storage_cleanup)
                })
                .filter_map(|id| {
                    data.environments
                        .iter()
                        .find(|environment| &environment.id == id)
                })
                .map(|environment| {
                    (
                        environment.id.clone(),
                        crate::settings_labs::environment_label(environment, &data.environments),
                        environment.address.clone(),
                    )
                })
                .collect();
            return self.scope_notice(
                "Update the selected environments to use storage cleanup, or choose a machine that supports it.",
                choices,
                cx,
            );
        }
        let field = Self::rules_field(ctx);
        let policy = self.value(Field::WorktreeCleanup, ctx);
        let mode = worktrees::cleanup_mode(&policy);
        let mixed_modes = ctx.in_project
            && connected
                .iter()
                .any(|id| self.project_mode_for(id, ctx) != mode);
        let mut rows = Vec::new();
        if ctx.in_project {
            rows.push(self.setting_with_status(
                ids!("worktree-cleanup-mode"),
                "Automatic worktree cleanup",
                worktrees::cleanup_mode_description(mode),
                mixed_modes.then(|| SharedString::new_static("Mixed across selected machines")),
                Field::WorktreeCleanup,
                None,
                self.select(
                    Pick::CleanupMode,
                    if mixed_modes {
                        Pick::UNSET
                    } else {
                        Pick::CleanupMode.selected(&policy)
                    },
                    128.,
                    self.gate(Field::WorktreeCleanup, cx),
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ));
        }
        if !ctx.in_project || (!mixed_modes && mode == "custom") {
            let rules = self.rules(ctx);
            rows.push(self.setting_with_status(
                ids!("worktree-cleanup-on-delete"),
                "Delete worktrees with deleted threads",
                tr("Remove unused worktrees when active or archived threads are deleted. Worktrees with local changes are kept."),
                self.rule_status("worktreeOnDelete", ctx, cx),
                field,
                None,
                self.rule_flag(
                    "settings-worktree-cleanup-on-delete",
                    "worktreeOnDelete",
                    ctx,
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ));
            rows.push(self.setting_with_status(
                ids!("worktree-cleanup-on-merge"),
                "Delete merged worktrees",
                tr("Remove worktrees whose pull request is merged and whose commits are included in the default branch."),
                self.rule_status("worktreeOnMerge", ctx, cx),
                field,
                None,
                self.rule_flag(
                    "settings-worktree-cleanup-on-merge",
                    "worktreeOnMerge",
                    ctx,
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ));
            let after_days = self.retention(Rule::AfterDays, ctx, window, cx);
            rows.push(self.setting_with_status(
                ids!("worktree-cleanup-after-days"),
                "Delete inactive worktrees",
                tr("Remove worktrees after their threads have been inactive for this many days. Branches and thread history are kept."),
                self.rule_status("worktreeAfterDays", ctx, cx),
                field,
                None,
                after_days,
                None,
                ctx,
                window,
                cx,
            ));
            let mut advanced = Vec::new();
            if self
                .worktree_capability_all(cx, |capabilities| capabilities.settled_worktree_cleanup)
            {
                let mut status = Vec::new();
                if let Some(mixed) = self.rule_status("worktreeSettledAfterDays", ctx, cx) {
                    status.push(mixed.to_string());
                }
                if self.worktree_selected_ids(cx).len() > connected.len() {
                    status.push(tr("Offline machines will not get this setting"));
                }
                let status = (!status.is_empty()).then(|| SharedString::from(status.join(". ")));
                let settled_days = self.retention(Rule::SettledDays, ctx, window, cx);
                advanced.push(self.setting_with_status(
                    ids!("worktree-cleanup-settled-days"),
                    "Delete settled worktrees",
                    tr("Remove worktrees this many days after their thread settles. Set 0 days to remove them at the next cleanup. Branches and thread history are kept."),
                    status,
                    field,
                    None,
                    settled_days,
                    None,
                    ctx,
                    window,
                    cx,
                ));
            }
            advanced.push(self.setting_with_status(
                ids!("worktree-cleanup-unchanged"),
                "Delete unchanged worktrees",
                tr("Remove worktrees with no commits beyond the default branch."),
                self.rule_status("worktreeUnchanged", ctx, cx),
                field,
                None,
                self.rule_flag(
                    "settings-worktree-cleanup-unchanged",
                    "worktreeUnchanged",
                    ctx,
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ));
            if self.worktree_capability_all(cx, |capabilities| capabilities.storage_cleanup_run) {
                let keep_when = &rules["worktreeKeepWhen"];
                let keep_when_status = self.rule_status("worktreeKeepWhen", ctx, cx);
                advanced.push(self.setting_with_status(
                    ids!("storage-worktree-keep-when"),
                    "Keep worktrees with local changes",
                    worktrees::keep_when_description(keep_when.as_str().unwrap_or_default()),
                    keep_when_status.clone(),
                    field,
                    None,
                    self.select(
                        Pick::KeepWhen,
                        if keep_when_status.is_some() {
                            Pick::UNSET
                        } else {
                            Pick::KeepWhen.selected(keep_when)
                        },
                        192.,
                        self.gate(field, cx),
                        cx,
                    ),
                    None,
                    ctx,
                    window,
                    cx,
                ));
            }
            let view = cx.entity();
            rows.push(disclosure(
                "settings-worktree-cleanup-advanced",
                self.cleanup_open,
                Rc::new(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.cleanup_open = !this.cleanup_open;
                        cx.notify();
                    })
                }),
                advanced,
                window,
                cx,
            ));
        }
        section(tr("Cleanup"), group(rows, cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::projects::{MachineKind, ProjectIcon};
    use crate::providers::Catalog;
    use crate::settings_labs::{Environment, Project, ScopeData, ScopeSearch};
    use gpui::{Entity, EntityInputHandler};
    use serde_json::json;

    fn environment(id: &str, connected: bool) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: format!("{id}.example:3773"),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: id == "primary",
            permission: PermissionState::Known(
                crate::permissions::SessionGrants::from_permissions(vec![
                    ScopeRequirement::OrchestrationRead.as_str().to_owned(),
                    ScopeRequirement::SettingsWrite.as_str().to_owned(),
                ]),
            ),
        }
    }

    fn catalog(capabilities: Value, settings: Value) -> Catalog {
        Catalog::decode(json!({
            "settings": settings,
            "environment": {"capabilities": capabilities}
        }))
        .expect("catalog decodes")
    }

    fn all_capabilities() -> Value {
        json!({
            "storageCleanup": true,
            "storageCleanupRun": true,
            "projectWorktreeCleanup": true,
            "settledWorktreeCleanup": true,
            "worktreesDirectory": true
        })
    }

    fn open_panel_with(
        cx: &mut gpui::TestAppContext,
        environments: Vec<Environment>,
        catalogs: Vec<(&'static str, Catalog)>,
    ) -> (
        Entity<ScopedPanel>,
        gpui::VisualTestContext,
        async_channel::Receiver<Action>,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments,
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            ScopedPanel::new(Page::Worktrees, 0, actions.clone(), scope, window, cx)
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                for (id, catalog) in catalogs {
                    if id == "primary" {
                        panel.set_data(
                            catalog.source_control().clone(),
                            crate::settings_devices::ProjectIds::new(),
                            cx,
                        );
                        panel.set_catalog(Some(catalog), cx);
                    } else {
                        panel.worktree_environments.insert(
                            id.to_owned(),
                            WorktreeEnvironmentSettings::from_catalog(&catalog),
                        );
                    }
                }
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        (panel, cx, calls)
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

    fn open_panel(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<ScopedPanel>,
        gpui::VisualTestContext,
        async_channel::Receiver<Action>,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![Environment {
                            id: "primary".to_owned(),
                            label: "Primary".to_owned(),
                            address: String::new(),
                            display_url: String::new(),
                            machine: MachineKind::Desktop,
                            connected: true,
                            writable: true,
                            permission: crate::permissions::PermissionState::granted(
                                crate::permissions::ScopeRequirement::SettingsWrite,
                            ),
                        }],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            ScopedPanel::new(Page::Worktrees, 0, actions.clone(), scope, window, cx)
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(
                    Some(
                        Catalog::decode(json!({
                            "settings": {},
                            "environment": {
                                "capabilities": {
                                    "worktreesDirectory": true,
                                    "settledWorktreeCleanup": true,
                                    "storageCleanupRun": true,
                                    "storageCleanup": true,
                                    "projectWorktreeCleanup": true
                                }
                            }
                        }))
                        .expect("catalog decodes"),
                    ),
                    cx,
                );
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        (panel, cx, calls)
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    fn keys(cx: &mut gpui::VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    fn rule_input(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        rule: Rule,
    ) -> Entity<InputState> {
        cx.update(|_, cx| {
            panel
                .read(cx)
                .line_state(Key::Rule(rule))
                .expect("retention line")
                .input
                .clone()
        })
    }

    fn set_text(cx: &mut gpui::VisualTestContext, input: &Entity<InputState>, text: &str) {
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, text, window, cx)
            });
        });
        cx.run_until_parked();
    }

    fn input_text(cx: &mut gpui::VisualTestContext, input: &Entity<InputState>) -> String {
        cx.update(|_, cx| input.read(cx).value().to_string())
    }

    fn input_focused(cx: &mut gpui::VisualTestContext, input: &Entity<InputState>) -> bool {
        cx.update(|window, cx| input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn saved_payloads(calls: &async_channel::Receiver<Action>) -> Vec<Value> {
        let mut saved = Vec::new();
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                call: Call::UpdateSettings,
                payload,
                ..
            } = action
            {
                saved.push(payload);
            }
        }
        saved
    }

    fn show_advanced(panel: &Entity<ScopedPanel>, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.cleanup_open = true));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    fn storage_payload(after_days: Value) -> Value {
        let mut storage = worktrees::default_storage_cleanup();
        storage["worktreeAfterDays"] = after_days;
        json!({"patch": {"storageCleanup": storage}})
    }

    fn settled_payload(settled_days: Value) -> Value {
        let mut storage = worktrees::default_storage_cleanup();
        storage["worktreeSettledAfterDays"] = settled_days;
        json!({"patch": {"storageCleanup": storage}})
    }

    #[test]
    fn scope_environment_ids_follow_the_picker() {
        let environment = |id: &str, connected| Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: id == "primary",
            permission: Default::default(),
        };
        let data = ScopeData {
            ready: true,
            environments: vec![environment("primary", true), environment("linked", true)],
            projects: Vec::new(),
        };
        assert_eq!(
            worktrees::scope_environment_ids(&ScopeSearch::default(), &data),
            vec!["primary".to_owned(), "linked".to_owned()]
        );
        let linked = ScopeSearch {
            project: None,
            machine: Some("linked".to_owned()),
        };
        assert_eq!(
            worktrees::scope_environment_ids(&linked, &data),
            vec!["linked".to_owned()]
        );
    }

    /// GPUI moves focus before it renders and dispatches the blur, so the render between the
    /// two used to put the setting back before the blur could save the edited draft.
    #[gpui::test]
    fn worktree_location_draft_survives_blur_after_render_sync(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![Environment {
                            id: "primary".to_owned(),
                            label: "Primary".to_owned(),
                            address: String::new(),
                            display_url: String::new(),
                            machine: MachineKind::Desktop,
                            connected: true,
                            writable: true,
                            permission: crate::permissions::PermissionState::granted(
                                crate::permissions::ScopeRequirement::SettingsWrite,
                            ),
                        }],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            ScopedPanel::new(Page::Worktrees, 0, actions.clone(), scope, window, cx)
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_catalog(
                    Some(
                        Catalog::decode(json!({
                            "settings": {},
                            "environment": {
                                "capabilities": {"worktreesDirectory": true}
                            }
                        }))
                        .expect("catalog decodes"),
                    ),
                    cx,
                );
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        let location = cx.update(|_, cx| {
            panel
                .read(cx)
                .lines
                .iter()
                .find(|line| line.key == Key::Field(Field::WorktreesDir))
                .expect("worktree location line")
                .input
                .clone()
        });
        let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
            let point = cx
                .debug_bounds(selector)
                .expect("input is painted")
                .center();
            cx.simulate_click(point, gpui::Modifiers::default());
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.run_until_parked();
        };

        click(cx, "settings-worktrees-dir-input");
        cx.update(|window, cx| {
            location.update(cx, |state, cx| {
                state.replace_text_in_range(None, "~/wt", window, cx);
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            location.update(cx, |state, cx| {
                state.replace_text_in_range(None, "\"/tmp/my worktrees\"", window, cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| location.read(cx).value().to_string()),
            "/tmp/my worktrees"
        );

        click(cx, "settings-branch-prefix-input");

        let mut saved = Vec::new();
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                call: Call::UpdateSettings,
                payload,
                ..
            } = action
            {
                saved.push(payload);
            }
        }
        assert_eq!(
            saved,
            vec![json!({"patch": {"worktreesDirectory": "/tmp/my worktrees"}})]
        );
    }

    #[gpui::test]
    fn enabling_retention_focuses_an_unsaved_draft_and_enter_saves_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, ref mut cx, calls) = open_panel(cx);
        let input = rule_input(&panel, cx, Rule::AfterDays);

        click(cx, "settings-worktree-cleanup-after-days-switch");
        assert_eq!(saved_payloads(&calls), Vec::<Value>::new());
        assert_eq!(input_text(cx, &input), "8");
        assert!(input_focused(cx, &input));

        set_text(cx, &input, "30");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(30))]);
        assert!(input_focused(cx, &input));
    }

    #[gpui::test]
    fn escape_reverts_saved_and_unsaved_retention_drafts(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx, calls) = open_panel(cx);
        let input = rule_input(&panel, cx, Rule::AfterDays);
        click(cx, "settings-worktree-cleanup-after-days-switch");
        set_text(cx, &input, "30");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(30))]);

        for edit in ["1", "", "+"] {
            set_text(cx, &input, edit);
            keys(cx, "escape");
            assert_eq!(input_text(cx, &input), "30");
            assert!(input_focused(cx, &input));
            assert_eq!(saved_payloads(&calls), Vec::<Value>::new());
        }

        show_advanced(&panel, cx);
        let settled = rule_input(&panel, cx, Rule::SettledDays);
        click(cx, "settings-worktree-cleanup-settled-days-switch");
        assert_eq!(saved_payloads(&calls), Vec::<Value>::new());
        assert_eq!(input_text(cx, &settled), "8");
        keys(cx, "escape");
        let state = cx.update(|_, cx| {
            let line = panel
                .read(cx)
                .line_state(Key::Rule(Rule::SettledDays))
                .expect("settled retention line");
            (line.retention.enabling, line.draft.clone())
        });
        assert_eq!(state, (None, None));
        assert_eq!(saved_payloads(&calls), Vec::<Value>::new());
    }

    #[gpui::test]
    fn stepped_first_age_waits_for_commit_and_clamps(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx, calls) = open_panel(cx);
        let input = rule_input(&panel, cx, Rule::AfterDays);
        click(cx, "settings-worktree-cleanup-after-days-switch");
        click(cx, "settings-worktree-cleanup-after-days-increment");
        keys(cx, "up");
        assert_eq!(input_text(cx, &input), "10");
        assert_eq!(saved_payloads(&calls), Vec::<Value>::new());
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(10))]);

        set_text(cx, &input, "0");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(1))]);
        set_text(cx, &input, "9999");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(3650))]);
    }

    #[gpui::test]
    fn settled_retention_accepts_zero(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx, calls) = open_panel(cx);
        show_advanced(&panel, cx);
        let input = rule_input(&panel, cx, Rule::SettledDays);
        click(cx, "settings-worktree-cleanup-settled-days-switch");
        set_text(cx, &input, "0");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![settled_payload(json!(0))]);
    }

    #[gpui::test]
    fn turning_the_switch_off_never_saves_the_edited_age(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx, calls) = open_panel(cx);
        let input = rule_input(&panel, cx, Rule::AfterDays);
        click(cx, "settings-worktree-cleanup-after-days-switch");
        set_text(cx, &input, "30");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(30))]);

        set_text(cx, &input, "20");
        click(cx, "settings-worktree-cleanup-after-days-switch");
        let saved = saved_payloads(&calls);
        assert_eq!(saved.len(), 1);
        assert_eq!(
            saved[0]["patch"]["storageCleanup"]["worktreeAfterDays"],
            Value::Null
        );
        let draft = cx.update(|_, cx| {
            panel
                .read(cx)
                .line_state(Key::Rule(Rule::AfterDays))
                .expect("retention line")
                .draft
                .clone()
        });
        assert_eq!(draft, None);

        click(cx, "settings-worktree-cleanup-after-days-switch");
        assert_eq!(saved_payloads(&calls), Vec::<Value>::new());
        assert_eq!(input_text(cx, &input), "8");
        assert!(input_focused(cx, &input));
    }

    #[gpui::test]
    fn leaving_the_row_saves_a_typed_first_age_but_discards_the_untouched_default(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, ref mut cx, calls) = open_panel(cx);
        let input = rule_input(&panel, cx, Rule::AfterDays);
        click(cx, "settings-worktree-cleanup-after-days-switch");
        click(cx, "settings-branch-prefix-input");
        assert!(saved_payloads(&calls).is_empty());

        click(cx, "settings-worktree-cleanup-after-days-switch");
        set_text(cx, &input, "30");
        assert!(saved_payloads(&calls).is_empty());
        click(cx, "settings-branch-prefix-input");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(30))]);
    }

    #[gpui::test]
    fn leaving_the_row_commits_the_edited_age(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx, calls) = open_panel(cx);
        let input = rule_input(&panel, cx, Rule::AfterDays);
        click(cx, "settings-worktree-cleanup-after-days-switch");
        set_text(cx, &input, "30");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(30))]);

        set_text(cx, &input, "20");
        click(cx, "settings-branch-prefix-input");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(20))]);
    }

    #[gpui::test]
    fn worktree_location_is_mixed_and_writes_each_writable_machine(cx: &mut gpui::TestAppContext) {
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-location", Some(linked_actions));
        let (panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![
                environment("primary", true),
                environment("linked-location", true),
                environment("offline", false),
                environment("read-only", true),
            ],
            vec![
                (
                    "primary",
                    catalog(all_capabilities(), json!({"worktreesDirectory": "/a"})),
                ),
                (
                    "linked-location",
                    catalog(all_capabilities(), json!({"worktreesDirectory": "/b"})),
                ),
            ],
        );
        let location = cx.update(|_, cx| {
            panel
                .read(cx)
                .lines
                .iter()
                .find(|line| line.key == Key::Field(Field::WorktreesDir))
                .expect("worktree location line")
                .input
                .clone()
        });
        assert_eq!(input_text(cx, &location), "");

        click(cx, "settings-worktrees-dir-input");
        set_text(cx, &location, "/tmp/worktrees");
        click(cx, "settings-branch-prefix-input");

        let expected = vec![json!({"patch": {"worktreesDirectory": "/tmp/worktrees"}})];
        assert_eq!(update_settings_payloads(&calls), expected);
        assert_eq!(update_settings_payloads(&linked_calls), expected);
        cx.update(|_, cx| {
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |bar, cx| {
                bar.set_environment_permission("linked-location", PermissionState::denied(), cx)
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(!panel.worktree_environments.contains_key("linked-location"));
            assert!(
                !panel
                    .worktree_pending
                    .values()
                    .any(|write| write.environment == "linked-location")
            );
        });
        crate::environments::set_sender_for_test("linked-location", None);
    }

    #[gpui::test]
    fn retention_writes_preserve_each_machines_own_storage_settings(cx: &mut gpui::TestAppContext) {
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-retention", Some(linked_actions));
        let (panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![
                environment("primary", true),
                environment("linked-retention", true),
            ],
            vec![
                (
                    "primary",
                    catalog(
                        all_capabilities(),
                        json!({"storageCleanup": {"browserArtifactsAfterDays": 5}}),
                    ),
                ),
                (
                    "linked-retention",
                    catalog(
                        all_capabilities(),
                        json!({"storageCleanup": {"browserArtifactsAfterDays": 9}}),
                    ),
                ),
            ],
        );
        let input = rule_input(&panel, cx, Rule::AfterDays);
        click(cx, "settings-worktree-cleanup-after-days-switch");
        set_text(cx, &input, "30");
        keys(cx, "enter");

        let primary = update_settings_payloads(&calls);
        let linked = update_settings_payloads(&linked_calls);
        assert_eq!(primary.len(), 1);
        assert_eq!(linked.len(), 1);
        let primary_storage = &primary[0]["patch"]["storageCleanup"];
        let linked_storage = &linked[0]["patch"]["storageCleanup"];
        assert_eq!(primary_storage["worktreeAfterDays"], json!(30));
        assert_eq!(linked_storage["worktreeAfterDays"], json!(30));
        assert_eq!(primary_storage["browserArtifactsAfterDays"], json!(5));
        assert_eq!(linked_storage["browserArtifactsAfterDays"], json!(9));
        crate::environments::set_sender_for_test("linked-retention", None);
    }

    #[gpui::test]
    fn project_cleanup_waits_for_the_owning_checkouts(cx: &mut gpui::TestAppContext) {
        let (linked_actions, linked_calls) = async_channel::unbounded();
        let linked = "linked-cleanup-project";
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![environment("primary", true), environment(linked, true)],
            vec![
                ("primary", catalog(all_capabilities(), json!({}))),
                (linked, catalog(all_capabilities(), json!({}))),
            ],
        );
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        scope.update(cx, |bar, cx| {
            let mut data = bar.data().clone();
            data.projects = vec![Project {
                key: "group".to_owned(),
                name: "Group".to_owned(),
                root: "/project".to_owned(),
                icon: ProjectIcon::for_title("Group"),
                archived: false,
                environments: vec!["primary".to_owned(), linked.to_owned()],
            }];
            bar.set_data(data, cx);
            bar.select_project("group", cx);
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(
                    SourceControlConfig::from_settings(&json!({})),
                    [("group".to_owned(), vec!["local-checkout".to_owned()])].into(),
                    cx,
                );
                panel.pick(Pick::CleanupMode, 1, window, cx);
            });
        });
        assert_eq!(update_settings_payloads(&calls).len(), 1);
        assert!(update_settings_payloads(&linked_calls).is_empty());

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_worktree_projects(
                    [(
                        linked.to_owned(),
                        [("group".to_owned(), vec!["remote-checkout".to_owned()])].into(),
                    )]
                    .into(),
                    cx,
                );
                panel.pick(Pick::CleanupMode, 2, window, cx);
            });
        });
        let primary = update_settings_payloads(&calls);
        let remote = update_settings_payloads(&linked_calls);
        crate::environments::set_sender_for_test(linked, None);
        assert_eq!(primary.len(), 1);
        assert_eq!(remote.len(), 1);
        let primary = &primary[0]["patch"]["projectSettingsOverrides"];
        let remote = &remote[0]["patch"]["projectSettingsOverrides"];
        assert_eq!(
            primary["local-checkout"]["worktreeCleanup"]["mode"],
            "custom"
        );
        assert_eq!(
            remote["remote-checkout"]["worktreeCleanup"]["mode"],
            "custom"
        );
        assert!(primary.get("remote-checkout").is_none());
        assert!(remote.get("local-checkout").is_none());
    }

    #[gpui::test]
    fn worktree_location_hides_when_a_connected_machine_lacks_it(cx: &mut gpui::TestAppContext) {
        let mut capabilities = all_capabilities();
        capabilities["worktreesDirectory"] = json!(false);
        let (panel, ref mut cx, _calls) = open_panel_with(
            cx,
            vec![environment("primary", true), environment("linked", true)],
            vec![
                ("primary", catalog(all_capabilities(), json!({}))),
                ("linked", catalog(capabilities, json!({}))),
            ],
        );
        assert!(cx.debug_bounds("settings-worktrees-dir-input").is_none());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.worktree_environments.insert(
                    "linked".to_owned(),
                    WorktreeEnvironmentSettings::from_catalog(&catalog(
                        all_capabilities(),
                        json!({}),
                    )),
                );
                cx.notify();
            });
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("settings-worktrees-dir-input").is_some());
    }

    #[gpui::test]
    fn mixed_storage_cleanup_support_shows_the_scope_notice(cx: &mut gpui::TestAppContext) {
        let mut capabilities = all_capabilities();
        capabilities["storageCleanup"] = json!(false);
        let (_panel, ref mut cx, _calls) = open_panel_with(
            cx,
            vec![environment("primary", true), environment("linked", true)],
            vec![
                ("primary", catalog(all_capabilities(), json!({}))),
                ("linked", catalog(capabilities, json!({}))),
            ],
        );
        assert!(
            cx.debug_bounds("settings-worktrees-cleanup-notice")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-worktree-cleanup-after-days-switch")
                .is_none()
        );
        assert!(cx.debug_bounds("settings-worktree-scope-primary").is_some());
        assert!(cx.debug_bounds("settings-worktree-scope-linked").is_none());

        click(cx, "settings-worktree-scope-primary");
        assert!(
            cx.debug_bounds("settings-worktrees-cleanup-notice")
                .is_none()
        );
        assert!(
            cx.debug_bounds("settings-worktree-cleanup-after-days-switch")
                .is_some()
        );
    }

    #[gpui::test]
    fn project_cleanup_notice_offers_all_environments(cx: &mut gpui::TestAppContext) {
        let mut capabilities = all_capabilities();
        capabilities["projectWorktreeCleanup"] = json!(false);
        let (panel, ref mut cx, _calls) = open_panel_with(
            cx,
            vec![environment("primary", true), environment("linked", true)],
            vec![
                ("primary", catalog(all_capabilities(), json!({}))),
                ("linked", catalog(capabilities, json!({}))),
            ],
        );
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        scope.update(cx, |bar, cx| {
            let mut data = bar.data().clone();
            data.projects = vec![Project {
                key: "p".to_owned(),
                name: "Project".to_owned(),
                root: "/p".to_owned(),
                icon: ProjectIcon::for_title("Project"),
                archived: false,
                environments: vec!["primary".to_owned(), "linked".to_owned()],
            }];
            bar.set_data(data, cx);
            bar.set_scope(
                ScopeSearch {
                    project: Some("p".to_owned()),
                    machine: None,
                },
                cx,
            );
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds("settings-worktrees-cleanup-notice")
                .is_some()
        );
        assert!(cx.debug_bounds("settings-worktree-scope-all").is_some());

        click(cx, "settings-worktree-scope-all");
        let search = cx.update(|_, cx| scope.read(cx).search().clone());
        assert_eq!(search, ScopeSearch::default());
        assert!(
            cx.debug_bounds("settings-worktrees-cleanup-notice")
                .is_none()
        );
    }

    #[gpui::test]
    fn settled_retention_requires_every_machine_and_reports_mixed_and_offline(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, ref mut cx, _calls) = open_panel_with(
            cx,
            vec![
                environment("primary", true),
                environment("linked", true),
                environment("offline", false),
            ],
            vec![
                (
                    "primary",
                    catalog(
                        all_capabilities(),
                        json!({"storageCleanup": {"worktreeSettledAfterDays": 5}}),
                    ),
                ),
                (
                    "linked",
                    catalog(
                        all_capabilities(),
                        json!({"storageCleanup": {"worktreeSettledAfterDays": 10}}),
                    ),
                ),
            ],
        );
        show_advanced(&panel, cx);
        assert!(
            cx.debug_bounds("settings-worktree-cleanup-settled-days-switch")
                .is_some()
        );
        let (status, selected, connected) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let ctx = panel.ctx(cx);
            (
                panel
                    .rule_status("worktreeSettledAfterDays", &ctx, cx)
                    .map(|status| status.to_string()),
                panel.worktree_selected_ids(cx).len(),
                panel.worktree_connected_ids(cx).len(),
            )
        });
        assert_eq!(status.as_deref(), Some("Mixed across selected machines"));
        assert!(selected > connected);

        let mut capabilities = all_capabilities();
        capabilities["settledWorktreeCleanup"] = json!(false);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.worktree_environments.insert(
                    "linked".to_owned(),
                    WorktreeEnvironmentSettings::from_catalog(&catalog(capabilities, json!({}))),
                );
                cx.notify();
            });
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds("settings-worktree-cleanup-settled-days-switch")
                .is_none()
        );
    }

    #[gpui::test]
    fn keep_when_requires_storage_cleanup_run_on_every_machine(cx: &mut gpui::TestAppContext) {
        let linked = "linked-keep-when";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let mut capabilities = all_capabilities();
        capabilities["storageCleanupRun"] = json!(false);
        let (panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![environment("primary", true), environment(linked, true)],
            vec![
                ("primary", catalog(all_capabilities(), json!({}))),
                (linked, catalog(capabilities, json!({}))),
            ],
        );
        show_advanced(&panel, cx);
        let visible = cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.worktree_capability_all(cx, |capabilities| capabilities.storage_cleanup_run)
        });
        assert!(!visible);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.worktree_environments.insert(
                    linked.to_owned(),
                    WorktreeEnvironmentSettings::from_catalog(&catalog(
                        all_capabilities(),
                        json!({"storageCleanup": {"worktreeKeepWhen": "tracked-changes"}}),
                    )),
                );
                cx.notify();
            });
        });
        let (visible, status) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let ctx = panel.ctx(cx);
            (
                panel.worktree_capability_all(cx, |capabilities| capabilities.storage_cleanup_run),
                panel
                    .rule_status("worktreeKeepWhen", &ctx, cx)
                    .map(|status| status.to_string()),
            )
        });
        assert!(visible);
        assert_eq!(status.as_deref(), Some("Mixed across selected machines"));

        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focus(&panel.read(cx).triggers[Pick::KeepWhen.index()].clone(), cx);
        });
        keys(cx, "enter");
        click(cx, "settings-worktree-keep-when-0");
        let primary = update_settings_payloads(&calls);
        let remote = update_settings_payloads(&linked_calls);
        crate::environments::set_sender_for_test(linked, None);
        for patches in [primary, remote] {
            assert_eq!(patches.len(), 1);
            assert_eq!(
                patches[0]["patch"]["storageCleanup"]["worktreeKeepWhen"],
                "any-local-files"
            );
        }
    }

    #[gpui::test]
    fn writes_wait_for_known_settings_write_on_every_target(cx: &mut gpui::TestAppContext) {
        let mut linked = environment("linked-permission", true);
        linked.permission = PermissionState::Unknown;
        let (linked_actions, _linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-permission", Some(linked_actions));
        let (panel, ref mut cx, _calls) = open_panel_with(
            cx,
            vec![environment("primary", true), linked],
            vec![
                ("primary", catalog(all_capabilities(), json!({}))),
                ("linked-permission", catalog(all_capabilities(), json!({}))),
            ],
        );
        let targets = cx.update(|_, cx| panel.read(cx).worktree_write_targets(cx));
        assert_eq!(targets.err().as_deref(), Some("Checking permissions…"));
        crate::environments::set_sender_for_test("linked-permission", None);
    }
}
