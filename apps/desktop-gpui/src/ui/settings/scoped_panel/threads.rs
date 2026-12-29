//! `ThreadsSettingsPanel` (SettingsPanels.tsx:1496-1900), with the new thread rows of
//! `ProjectDefaultsSettings` and `SnoozePresetsRow`.

use super::super::components::disclosure;
use super::super::model_chips::{ChipHost, Slot};
use super::*;
use crate::localization::settings_text as tr;
use crate::settings_threads as threads;

pub(super) const RESET: &str = "Reset to default";

impl ScopedPanel {
    /// The selected environments, and those currently connected, for the Threads rows. The
    /// scope itself decides what counts, so a project-only environment is not skipped.
    fn thread_scope_ids(&self, cx: &App) -> Vec<String> {
        let scope = self.scope.read(cx);
        crate::settings_worktrees::scope_environment_ids(scope.search(), scope.data())
    }

    fn thread_connected_ids(&self, cx: &App) -> Vec<String> {
        let data = self.scope.read(cx).data();
        self.thread_scope_ids(cx)
            .into_iter()
            .filter(|id| {
                data.environments
                    .iter()
                    .find(|environment| &environment.id == id)
                    .is_some_and(|environment| environment.connected)
            })
            .collect()
    }

    /// The representative environment the web's scoped settings target uses.
    pub(super) fn thread_target(&self, cx: &App) -> Option<String> {
        let connected = self.thread_connected_ids(cx);
        let loaded = |id: &String| {
            self.worktree_environments
                .get(id)
                .is_some_and(|settings| settings.config_loaded)
        };
        connected
            .iter()
            .find(|id| id.as_str() == "primary" && loaded(id))
            .cloned()
            .or_else(|| connected.iter().find(|id| loaded(id)).cloned())
    }

    /// `supportsAutoSettlementScope`: every connected environment must advertise the scope
    /// capability, or the web hides Keep threads with a PR.
    pub(super) fn thread_auto_settlement_scope(&self, cx: &App) -> bool {
        let connected = self.thread_connected_ids(cx);
        !connected.is_empty()
            && connected.iter().all(|id| {
                self.worktree_environments.get(id).is_some_and(|settings| {
                    settings.config_loaded
                        && settings.capabilities_known
                        && settings.thread_auto_settlement_scope
                })
            })
    }

    /// `firstManagedDenial` over the connected environments, in scope order.
    pub(super) fn permission_denials(&self, cx: &App) -> Vec<Option<String>> {
        let mut denials = vec![None; threads::RUNTIME_MODES.len()];
        for environment in self.thread_connected_ids(cx) {
            let policy = self
                .worktree_environments
                .get(&environment)
                .filter(|settings| settings.config_loaded)
                .and_then(|settings| settings.managed_policy.as_ref());
            for (index, mode) in threads::RUNTIME_MODES.iter().enumerate() {
                if denials[index].is_none() {
                    denials[index] = threads::managed_runtime_mode_denial(policy, mode.value);
                }
            }
        }
        denials
    }

    fn permissions_selection(&self, ctx: &Ctx, cx: &App) -> usize {
        let mode = self.value(Field::RuntimeMode, ctx);
        let differs = self.thread_connected_ids(cx).iter().any(|environment| {
            let Some(settings) = self.worktree_environments.get(environment) else {
                return false;
            };
            if ctx.in_project {
                self.checkout_ids(environment, ctx.project.as_deref())
                    .iter()
                    .any(|id| {
                        settings.config.effective(
                            Field::RuntimeMode,
                            std::slice::from_ref(id),
                            true,
                        ) != mode
                    })
            } else {
                settings.config.environment_value(Field::RuntimeMode) != mode
            }
        });
        if differs {
            usize::MAX
        } else {
            Pick::Permissions.selected(&mode)
        }
    }

    pub(super) fn threads(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut sections = vec![
            self.new_projects(ctx, window, cx),
            self.new_threads(ctx, window, cx),
        ];
        if !ctx.in_project {
            sections.push(self.snooze(ctx, window, cx));
        }
        sections.push(self.usage_limits(ctx, window, cx));
        if ctx.connected {
            sections.push(self.auto_settle(ctx, window, cx));
        }
        sections.push(self.text_generation(ctx, window, cx));
        sections
    }

    fn new_projects(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = Field::BaseDirectory;
        let row = self.setting(
            ids!("add-project-starts-in"),
            "Add project starts in",
            tr("Leave empty to use \"~/\" when the Add Project browser opens."),
            field,
            self.reset(
                "settings-base-directory-reset",
                RESET,
                &[field],
                ctx,
                window,
                cx,
            ),
            self.line(field, 288., self.gate(field, cx).is_some(), window, cx),
            None,
            ctx,
            window,
            cx,
        );
        let layout = Field::CloneHostLayout;
        let clone_layout = self.setting(
            ids!("ghq-clone-layout"),
            "Clone into host folders",
            tr("Clones go to github.com/owner/repo under the folder above, like ghq."),
            layout,
            self.reset(
                "settings-ghq-clone-layout-reset",
                RESET,
                &[layout],
                ctx,
                window,
                cx,
            ),
            self.flag("settings-ghq-clone-layout", layout, ctx, window, cx),
            None,
            ctx,
            window,
            cx,
        );
        section(tr("New projects"), group(vec![row, clone_layout], cx)).into_any_element()
    }

    fn new_threads(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = ctx.in_project;
        let default_chips = self.model_chips(Slot::Default, cx);
        let fallback_chips = self.model_chips(Slot::Fallback, cx);
        let model = self.value(Field::DefaultModel, ctx);
        let mut rows = vec![self.setting(
            ids!("default-model"),
            "Model",
            if project {
                "Model for new threads in this project."
            } else if model.is_null() {
                "Default model for new threads, selected automatically. Projects can override it."
            } else {
                "Default model for new threads. Projects can override it."
            },
            Field::DefaultModel,
            self.reset(
                "settings-default-model-reset",
                RESET,
                &[Field::DefaultModel],
                ctx,
                window,
                cx,
            ),
            default_chips,
            None,
            ctx,
            window,
            cx,
        )];
        if !project {
            rows.push(self.setting(
                ids!("fallback-model"),
                "Fallback model",
                tr("Used for new threads when the default model's provider is out of usage."),
                Field::FallbackModel,
                self.reset(
                    "settings-fallback-model-reset",
                    RESET,
                    &[Field::FallbackModel],
                    ctx,
                    window,
                    cx,
                ),
                fallback_chips,
                None,
                ctx,
                window,
                cx,
            ));
        }
        rows.push(self.setting(
            ids!("default-permissions"),
            "Permissions",
            if project {
                "Permissions for new threads in this project."
            } else {
                "Default permissions for new threads. Projects can override them."
            },
            Field::RuntimeMode,
            self.reset(
                "settings-default-permissions-reset",
                RESET,
                &[Field::RuntimeMode],
                ctx,
                window,
                cx,
            ),
            self.select(
                Pick::Permissions,
                self.permissions_selection(ctx, cx),
                192.,
                self.gate(Field::RuntimeMode, cx),
                cx,
            ),
            None,
            ctx,
            window,
            cx,
        ));
        let workspace = self.value(Field::ThreadEnvMode, ctx);
        rows.push(self.setting(
            ids!("new-threads"),
            "Workspace",
            if project {
                "Where new threads in this project start."
            } else {
                "Where new threads start. Projects and their t3.json can override it."
            },
            Field::ThreadEnvMode,
            if project {
                None
            } else {
                self.reset(
                    "settings-default-workspace-reset",
                    RESET,
                    &[Field::ThreadEnvMode],
                    ctx,
                    window,
                    cx,
                )
            },
            self.select(
                Pick::Workspace,
                Pick::Workspace.selected(&workspace),
                192.,
                self.gate(Field::ThreadEnvMode, cx),
                cx,
            ),
            None,
            ctx,
            window,
            cx,
        ));
        section(tr("New threads"), group(rows, cx)).into_any_element()
    }

    fn usage_limits(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = vec![
            self.setting(
                ids!("auto-resume-limited-threads"),
                "Resume after usage limits",
                tr("Automatically resume threads when their usage limits reset. You can cancel auto-resume in each thread."),
                Field::ResumeLimited,
                None,
                self.flag(
                    "settings-auto-resume-limited-threads",
                    Field::ResumeLimited,
                    ctx,
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ),
            self.setting(
                ids!("snooze-limited-threads"),
                "Snooze until limits reset",
                tr("Snooze threads until their usage limits reset. Enable auto-resume to continue the agent after the reset."),
                Field::SnoozeLimited,
                None,
                self.flag(
                    "settings-snooze-limited-threads",
                    Field::SnoozeLimited,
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
        section(tr("Usage limits"), group(rows, cx)).into_any_element()
    }

    fn auto_settle(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let days = self.value(Field::SettleDays, ctx);
        let on = !days.is_null();
        let mut rows = vec![
            self.setting(
                ids!("auto-settle-merged-threads"),
                "Auto-settle merged threads",
                tr("Settle a thread when its pull request merges. Closed pull requests still settle automatically."),
                Field::SettleOnMerge,
                self.reset(
                    "settings-auto-settle-merged-reset",
                    RESET,
                    &[Field::SettleOnMerge],
                    ctx,
                    window,
                    cx,
                ),
                self.flag(
                    "settings-auto-settle-merged-threads",
                    Field::SettleOnMerge,
                    ctx,
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ),
            self.setting(
                ids!("auto-settle-inactive-threads"),
                "Auto-settle inactive threads",
                tr("Sidebar threads with no activity for this long settle automatically."),
                Field::SettleDays,
                self.reset(
                    "settings-auto-settle-inactive-reset",
                    RESET,
                    &[Field::SettleDays],
                    ctx,
                    window,
                    cx,
                ),
                self.toggle(
                    "settings-auto-settle-inactive-threads",
                    Field::SettleDays,
                    on,
                    Field::SettleDays.default_value(),
                    Value::Null,
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ),
        ];
        if on {
            rows.push(self.setting(
                ids!("days-before-auto-settle"),
                "Days of inactivity before auto-settle",
                tr("Any new activity un-settles a thread automatically."),
                Field::SettleDays,
                None,
                self.line(
                    Field::SettleDays,
                    112.,
                    self.gate(Field::SettleDays, cx).is_some(),
                    window,
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ));
            if self.thread_auto_settlement_scope(cx) {
                rows.push(self.setting(
                    ids!("keep-threads-with-pull-requests"),
                    "Keep threads with a PR",
                    tr("Inactivity does not settle threads with a pull request. Merge and close still do."),
                    Field::SettleKeepPr,
                    None,
                    self.flag(
                        "settings-keep-threads-with-pull-requests",
                        Field::SettleKeepPr,
                        ctx,
                        window,
                        cx,
                    ),
                    None,
                    ctx,
                    window,
                    cx,
                ));
            }
        }
        section(tr("Auto-settle"), group(rows, cx)).into_any_element()
    }

    fn text_generation(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chips = self.model_chips(Slot::Text, cx);
        let mut rows = vec![self.setting(
            ids!("text-generation-model"),
            "Text generation model",
            tr("For thread titles and other generated text. Source control has its own setting. Text generators from Providers also appear here."),
            Field::TextModel,
            if ctx.connected {
                self.reset(
                    "settings-text-generation-model-reset",
                    RESET,
                    &[Field::TextModel],
                    ctx,
                    window,
                    cx,
                )
            } else {
                None
            },
            chips,
            None,
            ctx,
            window,
            cx,
        )];
        let instructions = self.text_area(
            Field::TitleInstructions,
            "Thread title instructions",
            self.gate(Field::TitleInstructions, cx).is_some(),
            window,
            cx,
        );
        let mode = self.value(Field::Streaming, ctx);
        let streaming = threads::STREAMING_MODES[Pick::Streaming.selected(&mode)];
        let advanced = vec![
            self.setting(
                ids!("thread-title-instructions"),
                "Thread title instructions",
                tr("Appended to the prompt for new and regenerated thread titles."),
                Field::TitleInstructions,
                self.reset(
                    "settings-thread-title-instructions-reset",
                    RESET,
                    &[Field::TitleInstructions],
                    ctx,
                    window,
                    cx,
                ),
                div().into_any_element(),
                Some(instructions),
                ctx,
                window,
                cx,
            ),
            self.setting(
                ids!("response-streaming"),
                "Response streaming",
                streaming.2,
                Field::Streaming,
                self.reset(
                    "settings-response-streaming-reset",
                    RESET,
                    &[Field::Streaming],
                    ctx,
                    window,
                    cx,
                ),
                self.select(
                    Pick::Streaming,
                    Pick::Streaming.selected(&mode),
                    224.,
                    self.gate(Field::Streaming, cx),
                    cx,
                ),
                None,
                ctx,
                window,
                cx,
            ),
        ];
        let view = cx.entity();
        rows.push(disclosure(
            "settings-threads-advanced",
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
        section(tr("Text generation"), group(rows, cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::projects::{MachineKind, ProjectIcon};
    use crate::providers::Catalog;
    use crate::settings_labs::{Environment, Project, ScopeData, ScopeSearch};
    use gpui::{Entity, Modifiers};
    use serde_json::json;

    fn environment(id: &str, connected: bool) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: format!("{id}.example:3773"),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: false,
            permission: PermissionState::Known(
                crate::permissions::SessionGrants::from_permissions(vec![
                    ScopeRequirement::OrchestrationRead.as_str().to_owned(),
                    ScopeRequirement::SettingsWrite.as_str().to_owned(),
                ]),
            ),
        }
    }

    fn catalog(capabilities: Value, settings: Value, managed_policy: Option<Value>) -> Catalog {
        let mut value = json!({
            "settings": settings,
            "environment": {"capabilities": capabilities},
        });
        if let Some(policy) = managed_policy {
            value["managedPolicy"] = policy;
        }
        Catalog::decode(value).expect("catalog decodes")
    }

    fn thread_capability(enabled: bool) -> Value {
        json!({"threadAutoSettlementScope": enabled})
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
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn keys(cx: &mut gpui::VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        draw(cx);
    }

    fn open_pick(panel: &Entity<ScopedPanel>, pick: Pick, cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.focus(&panel.read(cx).triggers[pick.index()].clone(), cx);
        });
        keys(cx, "enter");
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

    fn open_panel_with(
        cx: &mut gpui::TestAppContext,
        environments: Vec<Environment>,
        projects: Vec<Project>,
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
                        projects,
                    },
                    cx,
                );
                bar
            });
            ScopedPanel::new(Page::Threads, 0, actions.clone(), scope, window, cx)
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
                        panel.set_environment_catalog(id.to_owned(), Some(&catalog), cx);
                    }
                }
            });
        });
        draw(&mut cx);
        (panel, cx, calls)
    }

    fn select_project(panel: &Entity<ScopedPanel>, cx: &mut gpui::VisualTestContext) {
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        scope.update(cx, |bar, cx| bar.select_project("group", cx));
        draw(cx);
    }

    #[gpui::test]
    fn clone_layout_writes_every_writable_environment_in_scope(cx: &mut gpui::TestAppContext) {
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-clone", Some(linked_actions));
        let (_panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![
                environment("primary", true),
                environment("linked-clone", true),
                environment("offline", false),
            ],
            Vec::new(),
            vec![
                (
                    "primary",
                    catalog(json!({}), json!({"ghqCloneLayout": false}), None),
                ),
                (
                    "linked-clone",
                    catalog(json!({}), json!({"ghqCloneLayout": false}), None),
                ),
            ],
        );

        click(cx, "settings-ghq-clone-layout");

        let expected = vec![json!({"patch": {"ghqCloneLayout": true}})];
        assert_eq!(update_settings_payloads(&calls), expected);
        assert_eq!(update_settings_payloads(&linked_calls), expected);
        crate::environments::set_sender_for_test("linked-clone", None);
    }

    #[gpui::test]
    fn clone_layout_environment_scope_writes_only_the_selected_linked_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-only", Some(linked_actions));
        let (panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![
                environment("primary", true),
                environment("linked-only", true),
            ],
            Vec::new(),
            vec![
                (
                    "primary",
                    catalog(json!({}), json!({"ghqCloneLayout": false}), None),
                ),
                (
                    "linked-only",
                    catalog(json!({}), json!({"ghqCloneLayout": false}), None),
                ),
            ],
        );
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        scope.update(cx, |bar, cx| {
            bar.set_scope(
                ScopeSearch {
                    project: None,
                    machine: Some("linked-only".to_owned()),
                },
                cx,
            )
        });
        draw(cx);

        click(cx, "settings-ghq-clone-layout");

        assert!(update_settings_payloads(&calls).is_empty());
        assert_eq!(
            update_settings_payloads(&linked_calls),
            vec![json!({"patch": {"ghqCloneLayout": true}})]
        );
        click(cx, "settings-ghq-clone-layout");
        assert!(update_settings_payloads(&linked_calls).is_empty());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let token = *panel
                    .worktree_pending
                    .keys()
                    .next()
                    .expect("pending clone write");
                let latest = catalog(
                    json!({}),
                    json!({"ghqCloneLayout": false}),
                    Some(json!({
                        "organization": "Linked Corp",
                        "limits": {"maxRuntimeMode": "approval-required"},
                    })),
                );
                panel.set_environment_catalog("linked-only".to_owned(), Some(&latest), cx);
                panel.on_call(token, CallEvent::Failed("Write rejected".to_owned()), cx);
                assert_eq!(
                    panel.value(Field::CloneHostLayout, &panel.ctx(cx)),
                    json!(false)
                );
                assert!(panel.permission_denials(cx)[3].is_some());
            });
        });
        crate::environments::set_sender_for_test("linked-only", None);
    }

    #[gpui::test]
    fn clone_layout_waits_for_known_write_permission_on_every_target(
        cx: &mut gpui::TestAppContext,
    ) {
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-checking", Some(linked_actions));
        let mut linked = environment("linked-checking", true);
        linked.permission = PermissionState::Unknown;
        let (_panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![environment("primary", true), linked],
            Vec::new(),
            vec![
                (
                    "primary",
                    catalog(json!({}), json!({"ghqCloneLayout": false}), None),
                ),
                (
                    "linked-checking",
                    catalog(json!({}), json!({"ghqCloneLayout": false}), None),
                ),
            ],
        );

        click(cx, "settings-ghq-clone-layout");

        assert!(update_settings_payloads(&calls).is_empty());
        assert!(update_settings_payloads(&linked_calls).is_empty());
        crate::environments::set_sender_for_test("linked-checking", None);
    }

    #[gpui::test]
    fn permission_modes_above_the_managed_ceiling_are_disabled(cx: &mut gpui::TestAppContext) {
        let policy = json!({
            "organization": "Example Corp",
            "lockedSettings": [],
            "limits": {"maxRuntimeMode": "auto-accept-edits"},
        });
        let (_panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![environment("primary", true)],
            Vec::new(),
            vec![(
                "primary",
                catalog(
                    json!({}),
                    json!({"defaultRuntimeMode": "auto"}),
                    Some(policy),
                ),
            )],
        );

        open_pick(&_panel, Pick::Permissions, cx);
        click(cx, "settings-default-permissions-3");

        assert!(update_settings_payloads(&calls).is_empty());
    }

    #[gpui::test]
    fn permission_menu_keeps_web_icons_descriptions_and_denials_from_every_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let (linked_actions, _linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-policy", Some(linked_actions));
        let (panel, ref mut cx, _calls) = open_panel_with(
            cx,
            vec![
                environment("primary", true),
                environment("linked-policy", true),
            ],
            Vec::new(),
            vec![
                (
                    "primary",
                    catalog(
                        json!({}),
                        json!({"defaultRuntimeMode": "full-access"}),
                        Some(json!({
                            "organization": "Primary Corp",
                            "lockedSettings": [],
                            "limits": {"maxRuntimeMode": "full-access"},
                        })),
                    ),
                ),
                (
                    "linked-policy",
                    catalog(
                        json!({}),
                        json!({"defaultRuntimeMode": "full-access"}),
                        Some(json!({
                            "organization": "Linked Corp",
                            "lockedSettings": [],
                            "limits": {"maxRuntimeMode": "auto-accept-edits"},
                        })),
                    ),
                ),
            ],
        );

        let (icons, descriptions, denials) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.menu_icons(Pick::Permissions, cx),
                panel.menu_descriptions(Pick::Permissions, cx),
                panel.permission_denials(cx),
            )
        });
        assert_eq!(
            icons,
            vec![
                Some(Icons::Lock),
                Some(Icons::PenLine),
                Some(Icons::ShieldCheck),
                Some(Icons::ShieldOff),
            ]
        );
        assert_eq!(
            descriptions[0].as_ref().map(ToString::to_string).as_deref(),
            Some("Ask before commands and file changes.")
        );
        assert_eq!(
            descriptions[2].as_ref().map(ToString::to_string).as_deref(),
            Some("Linked Corp limits threads to Auto-accept edits.")
        );
        assert_eq!(denials[0], None);
        assert_eq!(
            denials[2].as_deref(),
            Some("Linked Corp limits threads to Auto-accept edits.")
        );
        assert_eq!(
            denials[3].as_deref(),
            Some("Linked Corp limits threads to Auto-accept edits.")
        );
        let _language = crate::localization::test_locale("ja");
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert_eq!(panel.menu_labels(Pick::Permissions, cx)[3], "フルアクセス");
            let descriptions = panel.menu_descriptions(Pick::Permissions, cx);
            assert_eq!(
                descriptions[0].as_deref(),
                Some("コマンドとファイルの変更の前に確認します。")
            );
            assert_eq!(
                descriptions[2].as_deref(),
                Some("Linked Corp により、スレッドは「編集を自動承認」に制限されています。")
            );
        });
        crate::environments::set_sender_for_test("linked-policy", None);
    }

    #[gpui::test]
    fn keep_threads_with_a_pr_needs_the_scope_capability_on_every_connected_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, ref mut cx, _calls) = open_panel_with(
            cx,
            vec![
                environment("primary", true),
                environment("linked-scope", true),
            ],
            Vec::new(),
            vec![
                (
                    "primary",
                    catalog(
                        thread_capability(true),
                        json!({"sidebarAutoSettleAfterDays": 7}),
                        None,
                    ),
                ),
                (
                    "linked-scope",
                    catalog(
                        thread_capability(false),
                        json!({"sidebarAutoSettleAfterDays": 7}),
                        None,
                    ),
                ),
            ],
        );

        assert!(
            cx.debug_bounds("settings-keep-threads-with-pull-requests")
                .is_none()
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.worktree_environments.insert(
                    "linked-scope".to_owned(),
                    WorktreeEnvironmentSettings::from_catalog(&catalog(
                        thread_capability(true),
                        json!({"sidebarAutoSettleAfterDays": 7}),
                        None,
                    )),
                );
                cx.notify();
            });
        });
        draw(cx);
        assert!(
            cx.debug_bounds("settings-keep-threads-with-pull-requests")
                .is_some()
        );
    }

    #[gpui::test]
    fn project_permissions_write_each_environments_project_ids_and_keep_sibling_overrides(
        cx: &mut gpui::TestAppContext,
    ) {
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-project", Some(linked_actions));
        let (panel, ref mut cx, calls) = open_panel_with(
            cx,
            vec![
                environment("primary", true),
                environment("linked-project", true),
            ],
            vec![Project {
                key: "group".to_owned(),
                name: "Group".to_owned(),
                root: "/project".to_owned(),
                icon: ProjectIcon::for_title("Group"),
                archived: false,
                environments: vec!["primary".to_owned(), "linked-project".to_owned()],
            }],
            vec![
                (
                    "primary",
                    catalog(
                        json!({}),
                        json!({
                            "defaultRuntimeMode": "full-access",
                            "projectSettingsOverrides": {
                                "local-id": {
                                    "defaultRuntimeMode": "auto",
                                    "defaultAutoPull": true
                                }
                            }
                        }),
                        None,
                    ),
                ),
                (
                    "linked-project",
                    catalog(
                        json!({}),
                        json!({
                            "defaultRuntimeMode": "full-access",
                            "projectSettingsOverrides": {
                                "remote-id": {
                                    "defaultRuntimeMode": "approval-required",
                                    "defaultThreadEnvMode": "worktree"
                                }
                            }
                        }),
                        None,
                    ),
                ),
            ],
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(
                    panel.config.clone(),
                    [("group".to_owned(), vec!["local-id".to_owned()])].into(),
                    cx,
                );
                panel.set_worktree_projects(
                    [(
                        "linked-project".to_owned(),
                        [("group".to_owned(), vec!["remote-id".to_owned()])].into(),
                    )]
                    .into(),
                    cx,
                );
            });
        });
        select_project(&panel, cx);
        let effective = cx.update(|_, cx| {
            let panel = panel.read(cx);
            let ctx = panel.ctx(cx);
            (
                panel.value(Field::RuntimeMode, &ctx),
                panel.permissions_selection(&ctx, cx),
            )
        });
        assert_eq!(effective, (json!("auto"), usize::MAX));

        open_pick(&panel, Pick::Permissions, cx);
        click(cx, "settings-default-permissions-1");

        let primary = update_settings_payloads(&calls);
        let linked = update_settings_payloads(&linked_calls);
        crate::environments::set_sender_for_test("linked-project", None);
        let local = json!({
            "defaultRuntimeMode": "auto-accept-edits",
            "defaultAutoPull": true
        });
        let remote = json!({
            "defaultRuntimeMode": "auto-accept-edits",
            "defaultThreadEnvMode": "worktree"
        });
        assert_eq!(
            primary,
            vec![json!({"patch": {"projectSettingsOverrides": {"local-id": local}}})]
        );
        assert_eq!(
            linked,
            vec![json!({"patch": {"projectSettingsOverrides": {"remote-id": remote}}})]
        );
    }
}
