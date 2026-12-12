//! `WorktreesSettingsPanel` (WorktreesSettings.tsx), with `WorktreesDirectoryRow` and
//! `WorktreeCleanupSection` (StorageSettings.tsx), `BranchNamingSettings.tsx` and
//! `WorktreeSubmodulesRow` (ProjectDefaultsSettings.tsx).

use super::super::components::disclosure;
use super::*;
use crate::settings_labs::Environment;
use crate::settings_worktrees as worktrees;
use gpui::ElementId;

const RESET: &str = "Reset to default";

fn scope_has_primary_catalog(scope: &Scope, environments: &[Environment]) -> bool {
    let mut connected = environments.iter().filter(|environment| {
        environment.connected
            && match scope {
                Scope::All => true,
                Scope::Environment(id) => &environment.id == id,
                Scope::Project(ids) => ids.contains(&environment.id),
                Scope::Unavailable(_) => false,
            }
    });
    connected
        .next()
        .is_some_and(|environment| environment.id == "primary")
        && connected.next().is_none()
}

impl ScopedPanel {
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
        if !ctx.in_project && self.chips.worktrees_directory() && self.has_worktree_catalog(cx) {
            let field = Field::WorktreesDir;
            rows.push(self.setting(
                ids!("storage-worktrees-location"),
                "Worktree location",
                "Folder where new worktrees are created, on any drive, such as D:\\worktrees or ~/worktrees. Existing worktrees stay where they are. Leave empty to use the T3 home folder.",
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
        section("Creation", group(rows, cx)).into_any_element()
    }

    fn has_worktree_catalog(&self, cx: &App) -> bool {
        let scope = self.scope.read(cx);
        let data = scope.data();
        scope_has_primary_catalog(&resolve(scope.search(), data), &data.environments)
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
            .child("Choose how new worktree branches are named from your first message.")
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
                    "For example, t3 or t3/ produces t3/add-search. Leave empty for no prefix.",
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
                    "Appended to the naming prompt. The model returns the complete branch name; no prefix or suffix is added.",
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
        section("Branches", group(rows, cx)).into_any_element()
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
                        .child("days"),
                )
                .child(self.retention_step(rule, 1, disabled, cx))
                .into_any_element()
        } else {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Off")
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

    fn cleanup(&mut self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = Self::rules_field(ctx);
        let policy = self.value(Field::WorktreeCleanup, ctx);
        let mode = worktrees::cleanup_mode(&policy);
        let mut rows = Vec::new();
        if ctx.in_project {
            rows.push(self.setting(
                ids!("worktree-cleanup-mode"),
                "Automatic worktree cleanup",
                worktrees::cleanup_mode_description(mode),
                Field::WorktreeCleanup,
                None,
                self.select(
                    Pick::CleanupMode,
                    Pick::CleanupMode.selected(&policy),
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
        if !ctx.in_project || mode == "custom" {
            let rules = self.rules(ctx);
            rows.push(self.setting(
                ids!("worktree-cleanup-on-delete"),
                "Delete worktrees with deleted threads",
                "Remove unused worktrees when active or archived threads are deleted. Worktrees with local changes are kept.",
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
            rows.push(self.setting(
                ids!("worktree-cleanup-on-merge"),
                "Delete merged worktrees",
                "Remove worktrees whose pull request is merged and whose commits are included in the default branch.",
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
            rows.push(self.setting(
                ids!("worktree-cleanup-after-days"),
                "Delete inactive worktrees",
                "Remove worktrees after their threads have been inactive for this many days. Branches and thread history are kept.",
                field,
                None,
                after_days,
                None,
                ctx,
                window,
                cx,
            ));
            let catalog_in_scope = self.has_worktree_catalog(cx);
            let mut advanced = Vec::new();
            if catalog_in_scope && self.chips.settled_worktree_cleanup() {
                let settled_days = self.retention(Rule::SettledDays, ctx, window, cx);
                advanced.push(self.setting(
                    ids!("worktree-cleanup-settled-days"),
                    "Delete settled worktrees",
                    "Remove worktrees this many days after their thread settles. Set 0 days to remove them at the next cleanup. Branches and thread history are kept.",
                    field,
                    None,
                    settled_days,
                    None,
                    ctx,
                    window,
                    cx,
                ));
            }
            advanced.push(self.setting(
                ids!("worktree-cleanup-unchanged"),
                "Delete unchanged worktrees",
                "Remove worktrees with no commits beyond the default branch.",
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
            if catalog_in_scope && self.chips.storage_cleanup_run() {
                let keep_when = &rules["worktreeKeepWhen"];
                advanced.push(self.setting(
                    ids!("storage-worktree-keep-when"),
                    "Keep worktrees with local changes",
                    worktrees::keep_when_description(keep_when.as_str().unwrap_or_default()),
                    field,
                    None,
                    self.select(
                        Pick::KeepWhen,
                        Pick::KeepWhen.selected(keep_when),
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
        section("Cleanup", group(rows, cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::MachineKind;
    use crate::providers::Catalog;
    use crate::settings_labs::ScopeData;
    use gpui::{Entity, EntityInputHandler};
    use serde_json::json;

    fn open_panel(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<ScopedPanel>,
        &mut gpui::VisualTestContext,
        async_channel::Receiver<Action>,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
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
                            permission: Default::default(),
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
                                    "storageCleanupRun": true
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
    fn the_primary_catalog_only_applies_to_its_connected_scope() {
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
        let environments = [environment("primary", true), environment("linked", true)];
        assert!(!scope_has_primary_catalog(&Scope::All, &environments));
        assert!(!scope_has_primary_catalog(
            &Scope::Environment("linked".into()),
            &environments,
        ));
        assert!(scope_has_primary_catalog(
            &Scope::Project(vec!["primary".into()]),
            &environments,
        ));
        assert!(scope_has_primary_catalog(
            &Scope::All,
            &[environment("primary", true), environment("linked", false)],
        ));
        assert!(!scope_has_primary_catalog(
            &Scope::All,
            &[environment("primary", false)],
        ));
    }

    /// GPUI moves focus before it renders and dispatches the blur, so the render between the
    /// two used to put the setting back before the blur could save the edited draft.
    #[gpui::test]
    fn worktree_location_draft_survives_blur_after_render_sync(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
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
                            permission: Default::default(),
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
        let (panel, cx, calls) = open_panel(cx);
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
        let (panel, cx, calls) = open_panel(cx);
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
        let (panel, cx, calls) = open_panel(cx);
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
        let (panel, cx, calls) = open_panel(cx);
        show_advanced(&panel, cx);
        let input = rule_input(&panel, cx, Rule::SettledDays);
        click(cx, "settings-worktree-cleanup-settled-days-switch");
        set_text(cx, &input, "0");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![settled_payload(json!(0))]);
    }

    #[gpui::test]
    fn turning_the_switch_off_never_saves_the_edited_age(cx: &mut gpui::TestAppContext) {
        let (panel, cx, calls) = open_panel(cx);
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
        let (panel, cx, calls) = open_panel(cx);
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
        let (panel, cx, calls) = open_panel(cx);
        let input = rule_input(&panel, cx, Rule::AfterDays);
        click(cx, "settings-worktree-cleanup-after-days-switch");
        set_text(cx, &input, "30");
        keys(cx, "enter");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(30))]);

        set_text(cx, &input, "20");
        click(cx, "settings-branch-prefix-input");
        assert_eq!(saved_payloads(&calls), vec![storage_payload(json!(20))]);
    }
}
