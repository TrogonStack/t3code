//! The New threads, Actions and Checkouts sections of a project, and the action editor.

use super::model_chips::Slot;
use super::*;
use crate::projects::MachineKind;
use crate::settings_devices::{Layer, LayerKind, State};
use crate::settings_source_control as sc;
use crate::ui::settings::components::{
    HoverHandler, KeyHandler, Menu, PickHandler, SelectTrigger, popup_shell, row_with_preview,
    select_menu,
};
use crate::ui::settings::scope_inheritance::{Marker, MarkerGroup, marker_row_with};
use gpui::{Anchor, ElementId, KeyDownEvent};
use gpui_component::Selectable;
use gpui_component::input::Textarea;
use gpui_component::popover::Popover;

const SHORTCUT_FAILURE: &str = "Failed to save action shortcut";
const WORKSPACES: [(&str, &str); 2] = [("local", "Local"), ("worktree", "New worktree")];
const GROUPINGS: [GroupingMode; 3] = [
    GroupingMode::Repository,
    GroupingMode::RepositoryPath,
    GroupingMode::Separate,
];

fn default_label(mode: GroupingMode) -> &'static str {
    match mode {
        GroupingMode::Repository => "Default (Group by repository)",
        GroupingMode::RepositoryPath => "Default (Group by repository path)",
        GroupingMode::Separate => "Default (Keep separate)",
    }
}

fn marker_id(row: &'static str) -> &'static str {
    match row {
        "project-default-model" => "settings-project-default-model-marker",
        _ => "settings-project-workspace-marker",
    }
}

struct CheckoutWorkspace {
    environment_id: String,
    machine: MachineKind,
    label: String,
    resolution: model::WorkspaceResolution,
    environment_mode: Option<&'static str>,
}

/// What the Workspace select and its marker show for the checkouts in scope.
pub(super) struct WorkspaceState {
    pub label: &'static str,
    pub summary: String,
    pub mixed: bool,
    pub reset: bool,
    pub writable: bool,
    mode: Option<&'static str>,
    inheritance: State,
    layers: Vec<Layer>,
    groups: Vec<MarkerGroup>,
    machine: MachineKind,
    environment: String,
}

fn workspace_layers(choice: &CheckoutWorkspace) -> Vec<Layer> {
    let mode_label = sc::env_mode_label(choice.resolution.mode).to_owned();
    let project = choice.resolution.source == model::WorkspaceSource::Project;
    let file = choice.resolution.source == model::WorkspaceSource::File;
    let environment_set = choice.environment_mode.is_some();
    vec![
        Layer {
            kind: LayerKind::Project,
            label: "Project".to_owned(),
            value: if project {
                mode_label.clone()
            } else {
                "Inherits".to_owned()
            },
            effective: project,
            set: project,
        },
        Layer {
            kind: LayerKind::Environment,
            label: choice.label.clone(),
            value: choice
                .environment_mode
                .map(sc::env_mode_label)
                .unwrap_or("Inherits")
                .to_owned(),
            effective: choice.resolution.source == model::WorkspaceSource::Environment
                && environment_set,
            set: environment_set,
        },
        Layer {
            kind: LayerKind::File,
            label: "t3.json".to_owned(),
            value: if file {
                mode_label
            } else {
                "Inherits".to_owned()
            },
            effective: file,
            set: file,
        },
        Layer {
            kind: LayerKind::Default,
            label: "Default".to_owned(),
            value: "Local".to_owned(),
            effective: choice.resolution.source == model::WorkspaceSource::Environment
                && !environment_set,
            set: true,
        },
    ]
}

fn action_icon(icon: &str) -> Icon {
    let asset = match icon {
        "test" => "flask-conical",
        "lint" => "list-checks",
        "configure" => "wrench",
        "build" => "hammer",
        "debug" => "bug",
        _ => "play",
    };
    Icon::empty().path(crate::assets::lucide_path(asset))
}

#[derive(IntoElement)]
struct ImportScriptsTrigger {
    enabled: bool,
    selected: bool,
}

impl Selectable for ImportScriptsTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl RenderOnce for ImportScriptsTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Tokens::of(cx);
        xs_button("project-action-import", Variant::Ghost, self.enabled, cx)
            .debug_selector(|| "project-action-import".to_owned())
            .when(self.selected, |button| button.bg(theme.accent))
            .child("Import scripts")
            .child(Icon::new(Icons::ChevronDown).size(px(12.)))
    }
}

fn import_scripts_menu(
    scripts: &Rc<Vec<model::ImportableProjectScript>>,
    view: Entity<ProjectsPanel>,
    cx: &App,
) -> gpui::Div {
    let theme = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let hover = theme.accent;
    let hover_foreground = theme.accent_foreground;
    let rows = scripts
        .iter()
        .map(|script| {
            let imported = script.script.clone();
            let view = view.clone();
            let name = script.script.name.clone();
            let command = script.script.command.clone();
            h_flex()
                .id(("project-action-import-item", script.source_index))
                .debug_selector(|| format!("project-action-import-item-{}", script.source_index))
                .min_h(px(40.))
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |style| style.bg(hover).text_color(hover_foreground))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.import_script(imported.clone(), cx));
                })
                .child(
                    action_icon(script.script.icon.as_deref().unwrap_or("play"))
                        .size(px(16.))
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(name),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(command),
                        ),
                )
                .into_any_element()
        })
        .collect::<Vec<_>>();
    popup_shell(320., cx)
        .child(
            v_flex()
                .gap_1()
                .px_2()
                .py_2()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child("Import from t3.json"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Add actions declared by this checkout without editing them first."),
                ),
        )
        .children(rows)
}

impl ProjectsPanel {
    pub(super) fn member_ids(entry: &ProjectEntry) -> Vec<String> {
        entry.members.iter().map(|m| m.id.clone()).collect()
    }

    pub(super) fn config_for_mut(
        &mut self,
        environment_id: &str,
    ) -> Option<&mut SourceControlConfig> {
        if environment_id == "primary" {
            Some(&mut self.config)
        } else {
            self.configs.get_mut(environment_id)
        }
    }

    /// An optimistic settings write for the attached checkout.
    pub(super) fn write_settings(
        &mut self,
        entry: &ProjectEntry,
        changes: Vec<(Field, Option<Value>)>,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if self.selected_primary(cx) != Some(entry) || !self.can_write_settings("primary", cx) {
            return None;
        }
        let members = Self::member_ids(entry);
        if members.is_empty() || !self.saves.is_empty() {
            return None;
        }
        let patch = self.config.patch(&changes, Some(&members));
        let previous = self.config.clone();
        self.config.apply(&changes, Some(&members));
        self.send_settings_patch_to("primary", patch, previous, failure, cx)
    }

    fn send_settings_patch_to(
        &mut self,
        environment_id: &str,
        patch: Value,
        previous: SourceControlConfig,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload: patch,
        };
        self.error = None;
        let sent = self.can_write_settings(environment_id, cx)
            && self
                .sender_for(environment_id)
                .is_some_and(|sender| sender.try_send(action).is_ok());
        if sent {
            self.saves.insert(
                token,
                PendingSave {
                    environment_id: environment_id.to_owned(),
                    previous,
                    confirmed: None,
                    failure,
                },
            );
        } else {
            self.restore_config(environment_id, previous);
            self.error = Some(format!("{failure}: could not send the request"));
        }
        cx.notify();
        sent.then_some(token)
    }

    fn importable_scripts(
        &self,
        _entry: &ProjectEntry,
        cx: &App,
    ) -> Vec<model::ImportableProjectScript> {
        let Some(target) = self.representative_target(cx) else {
            return Vec::new();
        };
        let Some(read) = self.project_file.as_ref() else {
            return Vec::new();
        };
        if read.environment_id != target.environment_id
            || read.root != target.entry.root
            || read.pending.is_some()
            || read.invalid
        {
            return Vec::new();
        }
        model::importable_scripts(&read.scripts, &self.representative_scripts(cx))
    }

    pub(super) fn can_write_settings(&self, environment_id: &str, cx: &App) -> bool {
        self.environment(environment_id, cx)
            .is_some_and(|environment| {
                environment.connected
                    && environment
                        .permission
                        .grants(crate::permissions::ScopeRequirement::SettingsWrite)
            })
    }

    /// The connected scope targets an import writes: every one must grant settings write and
    /// have its settings loaded, as `useScopedSettingsWriteAllowed` requires on the web.
    pub(super) fn import_targets(&self, cx: &App) -> Option<Vec<ScopeTarget>> {
        let targets = self.scope_targets(cx);
        if targets.is_empty() {
            return None;
        }
        let mut writes = Vec::new();
        for target in targets {
            let environment = self.environment(&target.environment_id, cx)?;
            if !environment.connected {
                continue;
            }
            if !self.can_write_settings(&target.environment_id, cx)
                || self.config_for(&target.environment_id).is_none()
            {
                return None;
            }
            self.sender_for(&target.environment_id)?;
            writes.push(target);
        }
        (!writes.is_empty()).then_some(writes)
    }

    pub(super) fn can_import_scripts(&self, cx: &App) -> bool {
        self.saves.is_empty() && self.import_targets(cx).is_some()
    }

    fn can_edit_scripts(&self, cx: &App) -> bool {
        self.saves.is_empty()
            && self.import_targets(cx).is_some_and(|targets| {
                matches!(targets.as_slice(), [target] if target.environment_id == "primary")
            })
    }

    /// The connected environments of an all/environment scope whose settings this panel holds,
    /// the web's `resolveScopedSettingsTargets` for a scope without a project.
    fn scope_action_targets(&self, cx: &App) -> Vec<String> {
        self.scope_environment_ids(cx)
            .into_iter()
            .filter(|id| {
                self.environment(id, cx)
                    .is_some_and(|environment| environment.connected)
            })
            .collect()
    }

    /// `useScopedSettingsWriteAllowed` for the no-project Actions section.
    fn scope_actions_can_write(&self, cx: &App) -> bool {
        let targets = self.scope_action_targets(cx);
        !targets.is_empty()
            && targets.iter().all(|environment_id| {
                self.can_write_settings(environment_id, cx)
                    && self.config_for(environment_id).is_some()
                    && self.sender_for(environment_id).is_some()
            })
    }

    fn scope_action_scripts(&self, cx: &App) -> Vec<model::Script> {
        let targets = self.scope_action_targets(cx);
        let representative = targets
            .iter()
            .find(|id| id.as_str() == "primary")
            .or_else(|| targets.first());
        representative
            .and_then(|id| self.config_for(id))
            .map(|config| model::decode_scripts(&config.effective(Field::Scripts, &[], false)))
            .unwrap_or_default()
    }

    fn scope_actions_mixed(&self, cx: &App) -> bool {
        let mut lists = self.scope_action_targets(cx).into_iter().filter_map(|id| {
            self.config_for(&id)
                .map(|config| model::decode_scripts(&config.effective(Field::Scripts, &[], false)))
        });
        let Some(first) = lists.next() else {
            return false;
        };
        lists.any(|scripts| scripts != first)
    }

    fn can_edit_actions(&self, cx: &App) -> bool {
        if self.scope.read(cx).search().project.is_some() {
            self.can_edit_scripts(cx)
        } else {
            self.saves.is_empty() && self.scope_actions_can_write(cx)
        }
    }

    /// An environment-level `defaultProjectScripts` write to every scope target, as the web's
    /// no-project Actions section does.
    fn write_scope_scripts(
        &mut self,
        update: impl Fn(&[model::Script]) -> Vec<model::Script>,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if !self.saves.is_empty() || !self.scope_actions_can_write(cx) {
            return None;
        }
        let mut primary_write = None;
        for environment_id in self.scope_action_targets(cx) {
            let Some(previous) = self.config_for(&environment_id).cloned() else {
                continue;
            };
            let scripts = model::decode_scripts(&previous.environment_value(Field::Scripts));
            let value = Value::Array(update(&scripts).iter().map(model::Script::encode).collect());
            let changes = [(Field::Scripts, Some(value))];
            let patch = previous.patch(&changes, None);
            if let Some(config) = self.config_for_mut(&environment_id) {
                config.apply(&changes, None);
            }
            let token = self.send_settings_patch_to(&environment_id, patch, previous, failure, cx);
            if environment_id == "primary" {
                primary_write = token;
            }
        }
        primary_write
    }

    fn all_script_ids(&self) -> Vec<String> {
        let mut ids = self.config.script_ids();
        for config in self.configs.values() {
            for id in config.script_ids() {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    }

    /// Adds one t3.json action directly to every selected checkout, preserving that checkout's
    /// own sibling actions and the file's icon and close-on-success fields.
    fn import_script(&mut self, file_script: model::T3ProjectFileScript, cx: &mut Context<Self>) {
        self.menu = None;
        let Some(entry) = self.selected(cx).cloned() else {
            return;
        };
        if !self.can_import_scripts(cx)
            || !self
                .importable_scripts(&entry, cx)
                .iter()
                .any(|candidate| candidate.script == file_script)
        {
            cx.notify();
            return;
        }
        let mut form = file_script.into_script();
        if form.id.is_empty() {
            form.id = model::next_script_id(&form.name, &self.all_script_ids());
        }
        let Some(targets) = self.import_targets(cx) else {
            cx.notify();
            return;
        };
        for target in targets {
            if target.entry.members.is_empty() {
                continue;
            }
            let mut patches = Vec::new();
            let previous = {
                let Some(config) = self.config_for_mut(&target.environment_id) else {
                    continue;
                };
                let previous = config.clone();
                for member in &target.entry.members {
                    let current = model::decode_scripts(&config.effective(
                        Field::Scripts,
                        std::slice::from_ref(&member.id),
                        true,
                    ));
                    let updated = model::saved_scripts(&current, form.clone());
                    let value = Value::Array(updated.iter().map(model::Script::encode).collect());
                    let changes = vec![(Field::Scripts, Some(value))];
                    let members = std::slice::from_ref(&member.id);
                    patches.push(config.patch(&changes, Some(members)));
                    config.apply(&changes, Some(members));
                }
                previous
            };
            let patch = crate::settings_devices::merge_override_patches(patches);
            self.send_settings_patch_to(
                &target.environment_id,
                patch,
                previous,
                "Failed to import action",
                cx,
            );
        }
    }

    /// One shortcut write after the settings write that came with it.
    pub(super) fn send_shortcut(&mut self, environment_id: &str, call: Call, payload: Value) {
        let token = model::next_token();
        let action = Action::Call {
            token,
            call,
            payload,
        };
        if self
            .sender_for(environment_id)
            .is_some_and(|sender| sender.try_send(action).is_ok())
        {
            self.pending.insert(token, SHORTCUT_FAILURE);
        } else if self.error.is_none() {
            self.error = Some(format!("{SHORTCUT_FAILURE}: could not send the request"));
        }
    }

    /// Whether a connected environment lets this app write keybindings.
    pub(super) fn can_write_keys(&self, cx: &App) -> bool {
        self.scope_environment_ids(cx)
            .iter()
            .any(|id| id == "primary")
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .any(|e| e.id == "primary" && e.connected && e.writable)
    }

    fn record_key(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        match keystroke.key.as_str() {
            "escape" => {}
            "backspace" | "delete" => editor.keybinding.clear(),
            _ => match super::super::keybindings_panel::capture(keystroke) {
                Some(input) => editor.keybinding = input,
                None => return,
            },
        }
        editor.recording = false;
        self._keys = None;
        cx.notify();
    }

    fn start_key_recording(&mut self, cx: &mut Context<Self>) {
        if !self.can_write_keys(cx) {
            return;
        }
        let view = cx.weak_entity();
        if let Some(editor) = self.editor.as_mut() {
            editor.recording = true;
        }
        self._keys = Some(cx.intercept_keystrokes(move |event, _, cx| {
            let keystroke = event.keystroke.clone();
            let _ = view.update(cx, |this, cx| this.record_key(&keystroke, cx));
            cx.stop_propagation();
        }));
        cx.notify();
    }

    /// The web's `writeTargets` shortcut step for one action: set the new key, replacing the old
    /// one, or remove the old one when it was cleared.
    fn shortcut_writes(
        &self,
        id: &str,
        next: Option<&str>,
        retained_elsewhere: bool,
    ) -> Vec<(Call, Value)> {
        let command = format!("script.{id}.run");
        let previous =
            crate::keybinding_rules::value_for_command(&self.keybindings.rules, &command);
        match (next, previous) {
            (Some(next), previous) => {
                let replace = previous
                    .filter(|key| key != next)
                    .map(|key| crate::keybinding_rules::target_payload(&command, &key, ""));
                vec![(
                    Call::UpsertKeybinding,
                    crate::keybinding_rules::upsert_payload(&command, next, "", replace),
                )]
            }
            (None, Some(previous)) if !retained_elsewhere => vec![(
                Call::RemoveKeybinding,
                crate::keybinding_rules::target_payload(&command, &previous, ""),
            )],
            _ => Vec::new(),
        }
    }

    fn marker(&self, id: &'static str, field: Field, members: &[String]) -> Marker {
        let project = self.config.project_override(field, members);
        let (state, summary) = sc::inheritance(
            field,
            true,
            project.is_some(),
            self.config.environment_set(field),
            &self.environment,
        );
        Marker {
            id: marker_id(id),
            state,
            summary,
            layers: sc::layers(
                field,
                &self.environment,
                true,
                project.as_ref(),
                &self.config,
            ),
            machine: self.machine,
            environment: self.environment.clone(),
            groups: Vec::new(),
        }
    }

    fn reset_for(
        &self,
        id: &'static str,
        tooltip: &'static str,
        field: Field,
        entry: &ProjectEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.config
            .project_override(field, &Self::member_ids(entry))?;
        let (view, entry) = (cx.entity(), entry.clone());
        Some(reset_button_labeled(
            id,
            tooltip,
            move |_, _, cx| {
                let entry = entry.clone();
                view.update(cx, |this, cx| {
                    this.write_settings(&entry, vec![(field, None)], "Failed to reset", cx);
                })
            },
            window,
            cx,
        ))
    }

    /// A `Select` over a `Popover`, the way the other tabs build one.
    #[allow(clippy::too_many_arguments)]
    fn pick(
        &self,
        kind: MenuKind,
        id: ElementId,
        item_id: &'static str,
        labels: Vec<&'static str>,
        selected: usize,
        width: f32,
        shown: Option<&'static str>,
        debug: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let handle = tab_stop(&id, window, cx);
        let on_key: KeyHandler = {
            let view = view.clone();
            Rc::new(move |event: &KeyDownEvent, _, cx| {
                if matches!(
                    event.keystroke.key.as_str(),
                    "enter" | "space" | "down" | "up"
                ) {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| {
                        this.menu = Some((kind, selected));
                        cx.notify();
                    });
                }
            })
        };
        let label = shown.unwrap_or_else(|| labels.get(selected).copied().unwrap_or("Mixed"));
        let mut trigger = SelectTrigger::new(id.clone(), label, width, handle, on_key);
        if let Some(debug) = debug {
            trigger = trigger.debug_id(debug);
        }
        let open = self.menu.is_some_and(|(current, _)| current == kind);
        let highlighted = self
            .menu
            .filter(|(current, _)| *current == kind)
            .map_or(usize::MAX, |(_, index)| index);
        let on_pick: PickHandler = {
            let view = view.clone();
            Rc::new(move |index, _, cx| view.update(cx, |this, cx| this.choose(kind, index, cx)))
        };
        let on_hover: HoverHandler = {
            let view = view.clone();
            Rc::new(move |index, cx| {
                view.update(cx, |this, cx| {
                    if this
                        .menu
                        .is_some_and(|(k, current)| k == kind && current != index)
                    {
                        this.menu = Some((kind, index));
                        cx.notify();
                    }
                })
            })
        };
        Popover::new(ElementId::from((id, "popover")))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |opened, _, cx| {
                view.update(cx, |this, cx| {
                    if *opened {
                        this.menu = Some((kind, selected));
                    } else {
                        this.menu = None;
                    }
                    cx.notify();
                })
            })
            .trigger(trigger)
            .content(move |_, _, cx| {
                select_menu(
                    &Menu {
                        icons: Vec::new(),
                        headings: Vec::new(),
                        descriptions: Vec::new(),
                        id: item_id,
                        labels: labels.iter().map(|l| l.to_string().into()).collect(),
                        selected,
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

    /// A choice made in an open select.
    fn choose(&mut self, kind: MenuKind, index: usize, cx: &mut Context<Self>) {
        self.menu = None;
        match kind {
            MenuKind::ImportScripts => {}
            MenuKind::Workspace => {
                let Some((mode, _)) = WORKSPACES.get(index) else {
                    return;
                };
                self.write_workspace(Some(mode), "Failed to update workspace", cx);
            }
            MenuKind::Grouping(member) => {
                let checkouts = self.checkouts(cx);
                let Some(checkout) = checkouts.get(member) else {
                    return;
                };
                let key = model::grouping_key(&checkout.environment_id, &checkout.member.root);
                let mode = index.checked_sub(1).and_then(|i| GROUPINGS.get(i)).copied();
                DeviceSettings::save_grouping_override(&key, mode);
                self.grouping = DeviceSettings::grouping_overrides();
                if self.grouping.get(&key).copied() != mode {
                    self.error = Some("Could not save grouping rule".to_owned());
                }
            }
        }
        cx.notify();
    }

    fn workspace_choices(&self, cx: &App) -> Vec<CheckoutWorkspace> {
        let mut choices = Vec::new();
        for checkout in self.checkouts(cx) {
            if !self
                .environment(&checkout.environment, cx)
                .is_some_and(|environment| environment.connected)
            {
                continue;
            }
            let Some(config) = self.config_for(&checkout.environment) else {
                continue;
            };
            let environment = config.environment_value(Field::ThreadEnvMode);
            let environment_mode = match environment.as_str() {
                Some("local") => Some("local"),
                Some("worktree") => Some("worktree"),
                _ => None,
            };
            let stored = config.project_override(
                Field::ThreadEnvMode,
                std::slice::from_ref(&checkout.member.id),
            );
            let file = self.file_workspace(&checkout.environment, &checkout.member.root);
            let machine = self
                .environment(&checkout.environment, cx)
                .map(|environment| environment.machine)
                .unwrap_or(self.machine);
            choices.push(CheckoutWorkspace {
                environment_id: checkout.environment,
                machine,
                label: checkout.label,
                resolution: model::resolve_workspace(
                    stored.as_ref(),
                    Some(&environment),
                    file.as_deref(),
                ),
                environment_mode,
            });
        }
        choices
    }

    pub(super) fn workspace_state(&self, cx: &App) -> WorkspaceState {
        let choices = self.workspace_choices(cx);
        let mixed = choices.first().is_some_and(|first| {
            choices
                .iter()
                .any(|choice| choice.resolution.mode != first.resolution.mode)
        });
        let representative = choices
            .iter()
            .find(|choice| choice.environment_id == "primary")
            .or(choices.first());
        let mode = (representative.is_some() && !mixed).then(|| {
            representative
                .map(|choice| choice.resolution.mode)
                .unwrap_or("local")
        });
        let label = if choices.is_empty() {
            "Unavailable"
        } else if mixed {
            "Mixed"
        } else {
            sc::env_mode_label(mode.unwrap_or("local"))
        };
        let all_file = !choices.is_empty()
            && choices
                .iter()
                .all(|choice| choice.resolution.source == model::WorkspaceSource::File);
        let all_project = !choices.is_empty()
            && choices
                .iter()
                .all(|choice| choice.resolution.source == model::WorkspaceSource::Project);
        let (inheritance, summary) = if choices.is_empty() {
            (
                State::Inherited,
                "Inherited from the environment".to_owned(),
            )
        } else if mixed {
            (
                State::Mixed,
                "Mixed across selected environments".to_owned(),
            )
        } else if all_file {
            (
                State::Inherited,
                "Inherited from the repository's t3.json".to_owned(),
            )
        } else if all_project {
            (State::Overridden, "Overridden for this project".to_owned())
        } else if let Some(choice) = representative {
            sc::inheritance(
                Field::ThreadEnvMode,
                true,
                choice.resolution.source == model::WorkspaceSource::Project,
                choice.environment_mode.is_some(),
                &choice.label,
            )
        } else {
            (
                State::Inherited,
                format!("Inherited from {}", self.environment),
            )
        };
        let layers = representative.map(workspace_layers).unwrap_or_else(|| {
            workspace_layers(&CheckoutWorkspace {
                environment_id: "primary".to_owned(),
                machine: self.machine,
                label: self.environment.clone(),
                resolution: model::resolve_workspace(None, None, None),
                environment_mode: None,
            })
        });
        let mut groups: Vec<MarkerGroup> = Vec::new();
        if mixed {
            for choice in &choices {
                let layers = workspace_layers(choice);
                let signature: Vec<_> = layers
                    .iter()
                    .map(|layer| (layer.kind, layer.value.clone()))
                    .collect();
                if let Some(group) = groups.iter_mut().find(|group| {
                    group
                        .layers
                        .iter()
                        .map(|layer| (layer.kind, layer.value.clone()))
                        .collect::<Vec<_>>()
                        == signature
                }) {
                    if !group
                        .machines
                        .iter()
                        .any(|(_, label)| label == &choice.label)
                    {
                        group.machines.push((choice.machine, choice.label.clone()));
                    }
                } else {
                    groups.push(MarkerGroup {
                        machines: vec![(choice.machine, choice.label.clone())],
                        layers,
                    });
                }
            }
        }
        WorkspaceState {
            label,
            summary,
            mixed,
            reset: choices
                .iter()
                .any(|choice| choice.resolution.source == model::WorkspaceSource::Project),
            writable: self.workspace_can_write(cx),
            mode,
            inheritance,
            layers,
            groups,
            machine: representative
                .map(|choice| choice.machine)
                .unwrap_or(self.machine),
            environment: representative
                .map(|choice| choice.label.clone())
                .unwrap_or_else(|| self.environment.clone()),
        }
    }

    fn workspace_can_write(&self, cx: &App) -> bool {
        if !self.saves.is_empty() {
            return false;
        }
        let targets = self.configured_targets(cx);
        !targets.is_empty()
            && targets.iter().all(|target| {
                !target.entry.members.is_empty()
                    && self.can_write_settings(&target.environment_id, cx)
                    && self.sender_for(&target.environment_id).is_some()
            })
    }

    fn write_workspace(
        &mut self,
        mode: Option<&str>,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace_can_write(cx) {
            return;
        }
        let changes = [(Field::ThreadEnvMode, mode.map(|mode| json!(mode)))];
        for target in self.configured_targets(cx) {
            let members: Vec<String> = target
                .entry
                .members
                .iter()
                .map(|member| member.id.clone())
                .collect();
            let Some(previous) = self.config_for(&target.environment_id).cloned() else {
                continue;
            };
            let patch = previous.patch(&changes, Some(&members));
            if let Some(config) = self.config_for_mut(&target.environment_id) {
                config.apply(&changes, Some(&members));
            }
            self.send_settings_patch_to(&target.environment_id, patch, previous, failure, cx);
        }
    }

    fn workspace_marker(&self, state: &WorkspaceState, _cx: &App) -> Marker {
        Marker {
            id: marker_id("project-workspace"),
            state: state.inheritance,
            summary: state.summary.clone(),
            layers: state.layers.clone(),
            machine: state.machine,
            environment: state.environment.clone(),
            groups: state.groups.clone(),
        }
    }

    pub(super) fn new_threads(
        &mut self,
        entry: &ProjectEntry,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let members = Self::member_ids(entry);
        let wide = self.wide;

        let model_control = self.model_chips(Slot::Default, cx);
        let model_reset = editable
            .then(|| {
                self.reset_for(
                    "project-default-model-reset",
                    "Reset to default model",
                    Field::DefaultModel,
                    entry,
                    window,
                    cx,
                )
            })
            .flatten();
        let model_marker = self.marker("project-default-model", Field::DefaultModel, &members);
        let model_row = marker_row_with(
            "project-default-model",
            "Model",
            "Model for new threads in this project.",
            Some(model_marker),
            model_reset,
            model_control,
            None,
            wide,
            window,
            cx,
        )
        .into_any_element();

        let workspace = self.workspace_state(cx);
        let selected = workspace
            .mode
            .and_then(|mode| WORKSPACES.iter().position(|(wire, _)| *wire == mode))
            .unwrap_or(usize::MAX);
        let labels = WORKSPACES.iter().map(|(_, label)| *label).collect();
        let shown = (workspace.mixed || workspace.mode.is_none()).then_some(workspace.label);
        let select = self.pick(
            MenuKind::Workspace,
            "project-workspace".into(),
            "project-workspace-item",
            labels,
            selected,
            176.,
            shown,
            Some("project-workspace"),
            window,
            cx,
        );
        let control = if workspace.writable {
            select
        } else {
            div().opacity(0.64).child(select).into_any_element()
        };
        let workspace_reset = (workspace.writable && workspace.reset).then(|| {
            let view = cx.entity();
            reset_button_labeled(
                "project-workspace-reset",
                "Reset to default workspace",
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.write_workspace(None, "Failed to reset", cx);
                    });
                },
                window,
                cx,
            )
        });
        let workspace_marker = self.workspace_marker(&workspace, cx);
        let workspace_row = marker_row_with(
            "project-workspace",
            "Workspace",
            "Where new threads in this project start.",
            Some(workspace_marker),
            workspace_reset,
            control,
            None,
            wide,
            window,
            cx,
        )
        .into_any_element();
        section("New threads", group(vec![model_row, workspace_row], cx)).into_any_element()
    }

    fn script_row(
        &self,
        script: &model::Script,
        index: usize,
        editable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let mono = cx.theme().mono_font_family.clone();
        let badge = |text: &'static str| {
            div()
                .px_1()
                .rounded(px(4.))
                .border_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let id = script.id.clone();
        let label: SharedString = format!("Edit {}", script.name).into();
        let shortcut_label = crate::keybinding_rules::settings_shortcut_label(
            &self.keybindings.rules,
            &format!("script.{id}.run"),
            cfg!(target_os = "macos"),
        );
        h_flex()
            .items_start()
            .gap_3()
            .px_4()
            .py_3()
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                action_icon(&script.icon)
                                    .size(px(16.))
                                    .flex_shrink_0()
                                    .text_color(theme.muted_foreground),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(script.name.clone()),
                            )
                            .when(script.run_on_worktree_create, |row| {
                                row.child(badge("setup"))
                            })
                            .when(script.run_on_settle, |row| row.child(badge("on settle")))
                            .when(!script.preview_url.is_empty(), |row| {
                                row.child(badge("preview \u{b7} desktop only"))
                            }),
                    )
                    .child(
                        div()
                            .font_family(mono)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(script.command.clone()),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .children(shortcut_label.map(|shortcut| {
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(shortcut)
                    }))
                    .child(
                        button(
                            ("project-action-edit", index),
                            Variant::Outline,
                            editable,
                            cx,
                        )
                        .child("Edit")
                        .aria_label(label)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_editor(Some(id.clone()), window, cx)
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn effective_scripts(&self, _entry: &ProjectEntry, cx: &App) -> Vec<model::Script> {
        self.representative_scripts(cx)
    }

    fn import_scripts_control(
        &self,
        entry: &ProjectEntry,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scripts = Rc::new(self.importable_scripts(entry, cx));
        if scripts.is_empty() {
            return None;
        }
        if !enabled {
            return Some(
                ImportScriptsTrigger {
                    enabled: false,
                    selected: false,
                }
                .into_any_element(),
            );
        }
        let view = cx.entity();
        let open = self.menu == Some((MenuKind::ImportScripts, 0));
        let trigger = ImportScriptsTrigger {
            enabled,
            selected: false,
        };
        let content_scripts = scripts.clone();
        let content_view = view.clone();
        Some(
            Popover::new("project-action-import-popover")
                .anchor(Anchor::TopRight)
                .offset(px(4.))
                .open(open)
                .p_0()
                .appearance(false)
                .on_open_change({
                    let view = view.clone();
                    move |opened, _, cx| {
                        view.update(cx, |this, cx| {
                            this.menu = opened.then_some((MenuKind::ImportScripts, 0));
                            cx.notify();
                        });
                    }
                })
                .trigger(trigger)
                .content(move |_, _, cx| {
                    import_scripts_menu(&content_scripts, content_view.clone(), cx)
                })
                .into_any_element(),
        )
    }

    pub(super) fn actions_section(
        &mut self,
        entry: &ProjectEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scripts = self.effective_scripts(entry, cx);
        let mixed = self.actions_mixed(entry, cx);
        let can_write = self.can_edit_scripts(cx);
        let marker = self
            .selected_primary(cx)
            .map(|entry| self.marker("project-actions", Field::Scripts, &Self::member_ids(entry)));
        let reset = can_write
            .then(|| {
                self.reset_for(
                    "project-actions-reset",
                    "Reset to default actions",
                    Field::Scripts,
                    entry,
                    window,
                    cx,
                )
            })
            .flatten();
        let import = self.import_scripts_control(entry, self.can_import_scripts(cx), cx);
        let add = xs_button("project-action-add", Variant::Outline, can_write, cx)
            .debug_selector(|| "project-action-add".to_owned())
            .child(Icon::new(Icons::Plus).size(px(14.)))
            .child("Add action")
            .on_click(cx.listener(|this, _, window, cx| this.open_editor(None, window, cx)));
        let controls = h_flex().items_center().gap_2().children(import).child(add);
        let mut rows = vec![
            marker_row_with(
                "project-actions",
                "Actions",
                "Commands that run in this project's checkout or its worktree, with optional shortcuts.",
                marker,
                reset,
                controls.into_any_element(),
                None,
                self.wide,
                window,
                cx,
            )
            .into_any_element(),
        ];
        if mixed {
            rows.push(
                row(
                    "Different actions across checkouts",
                    "Narrow the selection above to one checkout to view its list. Importing an action here adds it to every selected checkout.",
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .debug_selector(|| "project-actions-mixed".to_owned())
                .into_any_element(),
            );
        } else {
            if scripts.is_empty() {
                rows.push(note_row("No actions configured.", false, cx).into_any_element());
            }
            for (index, script) in scripts.iter().enumerate() {
                rows.push(self.script_row(script, index, can_write, cx));
            }
        }
        if self.project_file.as_ref().is_some_and(|read| read.invalid) {
            rows.push(
                row(
                    div()
                        .text_color(warning(&Tokens::of(cx)))
                        .child("t3.json is invalid"),
                    "A t3.json exists in this checkout but fails to parse, so every action and icon it declares is ignored. Check the JSON syntax and icon values.",
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .debug_selector(|| "project-t3-invalid".to_owned())
                .into_any_element(),
            );
        }
        section("Actions", group(rows, cx)).into_any_element()
    }

    /// The no-project Actions section: the scope's environment-wide `defaultProjectScripts`,
    /// which is what `ProjectActionsSettings` edits when there is no project scope.
    pub(super) fn scope_actions_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scripts = self.scope_action_scripts(cx);
        let mixed = self.scope_actions_mixed(cx);
        let can_write = self.can_edit_actions(cx);
        let add = xs_button("project-action-add", Variant::Outline, can_write, cx)
            .debug_selector(|| "project-action-add".to_owned())
            .child(Icon::new(Icons::Plus).size(px(14.)))
            .child("Add action")
            .on_click(cx.listener(|this, _, window, cx| this.open_editor(None, window, cx)));
        let controls = h_flex()
            .items_center()
            .gap_2()
            .child(add)
            .into_any_element();
        let reset = (can_write
            && self.scope_action_targets(cx).iter().any(|id| {
                self.config_for(id)
                    .is_some_and(|config| config.environment_set(Field::Scripts))
            }))
        .then(|| {
            reset_button_labeled(
                "scope-project-actions-reset",
                "Reset actions",
                cx.listener(|this, _, _, cx| {
                    this.write_scope_scripts(|_| Vec::new(), "Failed to reset actions", cx);
                }),
                window,
                cx,
            )
        });
        let mut rows = vec![
            marker_row_with(
                "project-actions",
                "Actions",
                "Commands that run in this project's checkout or its worktree, with optional shortcuts.",
                None,
                None,
                controls,
                reset,
                self.wide,
                window,
                cx,
            )
            .into_any_element(),
        ];
        if mixed {
            rows.push(
                row(
                    "Different actions across checkouts",
                    "Narrow the selection above to one checkout to view its list. Adding an action here adds it to every selected checkout.",
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
                .debug_selector(|| "project-actions-mixed".to_owned())
                .into_any_element(),
            );
        } else {
            if scripts.is_empty() {
                rows.push(note_row("No actions configured.", false, cx).into_any_element());
            }
            for (index, script) in scripts.iter().enumerate() {
                rows.push(self.script_row(script, index, can_write, cx));
            }
        }
        section("Actions", group(rows, cx))
            .debug_selector(|| "project-actions-section".to_owned())
            .into_any_element()
    }

    pub(super) fn checkouts_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wide = self.wide;
        let checkouts = self.checkouts(cx);
        let many = checkouts.len() > 1;
        let mut grouped: Vec<(String, Vec<(usize, Checkout)>)> = Vec::new();
        for (index, checkout) in checkouts.into_iter().enumerate() {
            match grouped
                .iter_mut()
                .find(|(environment, _)| *environment == checkout.environment)
            {
                Some((_, members)) => members.push((index, checkout)),
                None => grouped.push((checkout.environment.clone(), vec![(index, checkout)])),
            }
        }
        let multiple_environments = grouped.len() > 1;
        let mut rows = Vec::new();
        for (_, members) in grouped {
            if !multiple_environments {
                for (index, checkout) in members {
                    rows.push(self.checkout_row(checkout, index, many, window, cx));
                }
                continue;
            }
            let (first_index, first) = members[0].clone();
            let has_multiple = members.len() > 1;
            let title = div()
                .debug_selector(|| format!("project-checkout-environment-{first_index}"))
                .child(first.label.clone());
            let mut description = v_flex().gap_1();
            if !first.secondary.is_empty() {
                description = description.child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(first.secondary.clone()),
                );
            }
            if !has_multiple {
                description = description.child(self.checkout_path(&first, first_index, cx));
            }
            let control = if has_multiple {
                div().into_any_element()
            } else {
                self.checkout_controls(&first, first_index, many, window, cx)
            };
            let mut preview = v_flex().gap_3();
            if has_multiple {
                for (index, checkout) in members {
                    let instructions = self.instruction_editor(&checkout, index, window, cx);
                    preview = preview.child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_3()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .child(self.checkout_path(&checkout, index, cx)),
                                    )
                                    .child(
                                        self.checkout_controls(&checkout, index, many, window, cx),
                                    ),
                            )
                            .children(instructions),
                    );
                }
            } else if let Some(instructions) =
                self.instruction_editor(&first, first_index, window, cx)
            {
                preview = preview.child(instructions);
            }
            rows.push(
                row_with_preview(
                    title,
                    description,
                    None,
                    control,
                    preview.into_any_element(),
                    wide,
                    cx,
                )
                .debug_selector(|| format!("project-checkout-row-{first_index}"))
                .into_any_element(),
            );
        }
        let intro = note_row(
            "Grouping rule decides how each checkout joins project groups in the sidebar. Changing it can move a checkout to a different project.",
            true,
            cx,
        )
        .into_any_element();
        let mut all = vec![intro];
        all.extend(rows);
        section("Checkouts", group(all, cx)).into_any_element()
    }

    fn checkout_row(
        &mut self,
        checkout: Checkout,
        index: usize,
        many: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = div()
            .debug_selector(|| format!("project-checkout-environment-{index}"))
            .child(checkout.label.clone());
        let description = v_flex()
            .gap_1()
            .when(!checkout.secondary.is_empty(), |stack| {
                stack.child(div().truncate().child(checkout.secondary.clone()))
            })
            .child(self.checkout_path(&checkout, index, cx));
        let controls = self.checkout_controls(&checkout, index, many, window, cx);
        let instructions = self.instruction_editor(&checkout, index, window, cx);
        if let Some(instructions) = instructions {
            row_with_preview(
                title,
                description,
                None,
                controls,
                instructions,
                self.wide,
                cx,
            )
            .debug_selector(|| format!("project-checkout-row-{index}"))
            .into_any_element()
        } else {
            row(title, description, None, controls, self.wide, cx)
                .debug_selector(|| format!("project-checkout-row-{index}"))
                .into_any_element()
        }
    }

    /// `ProjectInstructionsEditor` under one checkout, when that environment runs a coordinator.
    fn instruction_editor(
        &mut self,
        checkout: &Checkout,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let environment_id = checkout.environment.clone();
        let project_id = checkout.member.id.clone();
        if !self
            .config_for(&environment_id)
            .is_some_and(|config| config.project_coordinator())
        {
            return None;
        }
        let input = self.prepare_instruction_input(&environment_id, &project_id, window, cx);
        self.capture_instruction_edit(&environment_id, &project_id, &input, window, cx);
        self.sync_instruction_input(&environment_id, &project_id, &input, window, cx);
        let saved = self.saved_instructions(&environment_id, &project_id);
        let pending = self.instruction_pending(&environment_id, &project_id);
        let can_write = self.can_write_settings(&environment_id, cx);
        let key = (environment_id.clone(), project_id.clone());
        let edited = self
            .instruction_drafts
            .get(&key)
            .cloned()
            .unwrap_or_else(|| input.read(cx).value().to_string());
        let show_save = can_write && edited.trim() != saved;
        let theme = Tokens::of(cx);
        let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        let disabled = !can_write || pending;
        let field = div()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(if focused && !disabled {
                theme.ring
            } else {
                theme.input
            })
            .bg(background)
            .text_size(px(14.))
            .when(disabled, |frame| frame.opacity(0.64))
            .debug_selector(|| format!("project-instructions-input-{index}"))
            .child(
                Textarea::new(&input)
                    .appearance(false)
                    .bordered(false)
                    .disabled(disabled)
                    .aria_label("Project instructions"),
            );
        let save = show_save.then(|| {
            let environment_id = environment_id.clone();
            let project_id = project_id.clone();
            button(
                ("project-instructions-save", index),
                Variant::Outline,
                !pending,
                cx,
            )
            .debug_selector(|| format!("project-instructions-save-{index}"))
            .child("Save instructions")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.save_instructions(environment_id.clone(), project_id.clone(), cx);
            }))
        });
        Some(
            v_flex()
                .w_full()
                .gap_2()
                .items_start()
                .pt_2()
                .debug_selector(|| format!("project-instructions-{index}"))
                .child(div().w_full().text_sm().child("Project instructions"))
                .child(field)
                .children(save)
                .into_any_element(),
        )
    }

    fn checkout_path(&self, checkout: &Checkout, index: usize, cx: &App) -> AnyElement {
        div()
            .id(("project-checkout-path", index))
            .debug_selector(|| format!("project-checkout-path-{index}"))
            .truncate()
            .text_xs()
            .line_height(px(18.))
            .text_color(Tokens::of(cx).muted_foreground)
            .tooltip(tooltip(checkout.member.root.clone()))
            .child(checkout.member.root.clone())
            .into_any_element()
    }

    fn checkout_controls(
        &mut self,
        checkout: &Checkout,
        index: usize,
        many: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let key = model::grouping_key(&checkout.environment_id, &checkout.member.root);
        let own = self.grouping.get(&key).copied();
        let mut labels = vec![default_label(self.global_grouping)];
        labels.extend(GROUPINGS.iter().map(|mode| mode.label()));
        let selected = own
            .and_then(|mode| GROUPINGS.iter().position(|m| *m == mode))
            .map_or(0, |i| i + 1);
        let select = self.pick(
            MenuKind::Grouping(index),
            ElementId::from(("project-grouping", index)),
            "project-grouping-item",
            labels,
            selected,
            224.,
            None,
            None,
            window,
            cx,
        );
        let mut controls = h_flex().gap_2().items_center().child(select);
        if !checkout.member.archived
            && self
                .config_for(&checkout.environment)
                .is_some_and(|config| config.project_coordinator())
        {
            let pending = self.conversation_pending(&checkout.environment, &checkout.member.id);
            let enabled = self.can_operate(&checkout.environment, cx) && !pending;
            let mut open = button(
                ("project-conversation", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || {
                if pending {
                    format!("project-conversation-pending-{index}")
                } else {
                    format!("project-conversation-{index}")
                }
            })
            .child("Open project conversation")
            .aria_label("Open project conversation");
            if enabled {
                let target = checkout.clone();
                open = open.on_click(cx.listener(move |this, _, _, cx| {
                    this.open_conversation(&target, cx);
                }));
            }
            controls = controls.child(open);
        }
        if many {
            let target = checkout.clone();
            let label: SharedString = format!("Remove checkout {}", checkout.member.root).into();
            let enabled = self.can_operate(&checkout.environment, cx) && self.removal.is_none();
            controls = controls.child(
                button(
                    ("project-checkout-remove", index),
                    Variant::Outline,
                    enabled,
                    cx,
                )
                .debug_selector(|| format!("project-checkout-remove-{index}"))
                .text_color(theme.destructive)
                .child("Remove")
                .aria_label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm = Some(vec![target.clone()]);
                    cx.notify();
                })),
            );
        }
        controls.into_any_element()
    }

    pub(super) fn open_editor(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_actions(cx) {
            return;
        }
        let project = self.scope.read(cx).search().project.is_some();
        let entry = project
            .then(|| self.selected_primary(cx).cloned())
            .flatten();
        if project && entry.is_none() {
            return;
        }
        let form = id
            .as_ref()
            .and_then(|id| {
                let scripts = match &entry {
                    Some(entry) => self.effective_scripts(entry, cx),
                    None => self.scope_action_scripts(cx),
                };
                scripts.into_iter().find(|script| &script.id == id)
            })
            .unwrap_or_else(model::Script::blank);
        self.script_name.update(cx, |state, cx| {
            state.set_value(form.name.clone(), window, cx)
        });
        self.script_preview.update(cx, |state, cx| {
            state.set_value(form.preview_url.clone(), window, cx)
        });
        self.script_command.update(cx, |state, cx| {
            state.set_value(form.command.clone(), window, cx)
        });
        let keybinding = id
            .as_ref()
            .and_then(|id| {
                crate::keybinding_rules::value_for_command(
                    &self.keybindings.rules,
                    &format!("script.{id}.run"),
                )
            })
            .unwrap_or_default();
        self._keys = None;
        self.editor = Some(Editor {
            editing: id,
            form,
            problem: None,
            initial_keybinding: keybinding.clone(),
            keybinding,
            recording: false,
        });
        cx.notify();
    }

    fn flip(&mut self, edit: impl FnOnce(&mut model::Script), cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.as_mut() {
            edit(&mut editor.form);
            if !editor.form.run_on_worktree_create {
                editor.form.wait_for_setup = false;
            }
            cx.notify();
        }
    }

    fn save_script(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit_actions(cx) {
            return;
        }
        let project = self.scope.read(cx).search().project.is_some();
        let entry = project
            .then(|| self.selected_primary(cx).cloned())
            .flatten();
        if project && entry.is_none() {
            return;
        }
        let name = self.script_name.read(cx).value().trim().to_owned();
        let command = self.script_command.read(cx).value().trim().to_owned();
        let preview = self.script_preview.read(cx).value().trim().to_owned();
        let can_write_keys = self.can_write_keys(cx);
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if let Some(problem) = model::script_problem(&name, &command) {
            editor.problem = Some(problem);
            cx.notify();
            return;
        }
        let key = editor.keybinding.trim().to_owned();
        let changed = key != editor.initial_keybinding.trim();
        if changed && !can_write_keys {
            editor.problem = Some("This connection cannot change keyboard shortcuts.");
            cx.notify();
            return;
        }
        let writes_key = (editor.editing.is_none() && can_write_keys) || changed;
        let mut form = editor.form.clone();
        form.name = name;
        form.command = command;
        form.auto_open_preview = form.auto_open_preview && !preview.is_empty();
        form.preview_url = preview;
        if form.id.is_empty() {
            form.id = model::next_script_id(&form.name, &self.all_script_ids());
        }
        let script_id = form.id.clone();
        let writes = if writes_key {
            let next = (!key.is_empty()).then_some(key.as_str());
            self.shortcut_writes(&script_id, next, false)
        } else {
            Vec::new()
        };
        self._keys = None;
        self.editor = None;
        let token = match &entry {
            Some(entry) => {
                let current = self.effective_scripts(entry, cx);
                let value = Value::Array(
                    model::saved_scripts(&current, form)
                        .iter()
                        .map(model::Script::encode)
                        .collect(),
                );
                self.write_settings(
                    entry,
                    vec![(Field::Scripts, Some(value))],
                    "Failed to save action",
                    cx,
                )
            }
            None => self.write_scope_scripts(
                |current| model::saved_scripts(current, form.clone()),
                "Failed to save action",
                cx,
            ),
        };
        if let Some(token) = token
            && !writes.is_empty()
        {
            self.follow.insert(token, writes);
        }
    }

    fn delete_confirmed(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit_actions(cx) {
            return;
        }
        let Some((id, _)) = self.delete_script.take() else {
            return;
        };
        let project = self.scope.read(cx).search().project.is_some();
        let entry = project
            .then(|| self.selected_primary(cx).cloned())
            .flatten();
        if project && entry.is_none() {
            return;
        }
        let remove = |current: &[model::Script]| {
            current
                .iter()
                .filter(|script| script.id != id)
                .cloned()
                .collect::<Vec<_>>()
        };
        self._keys = None;
        self.editor = None;
        let token = match &entry {
            Some(entry) => {
                let remaining = remove(&self.effective_scripts(entry, cx));
                let changes = vec![(
                    Field::Scripts,
                    Some(Value::Array(
                        remaining.iter().map(model::Script::encode).collect(),
                    )),
                )];
                self.write_settings(entry, changes, "Failed to delete action", cx)
            }
            None => self.write_scope_scripts(remove, "Failed to delete action", cx),
        };
        if let Some(token) = token {
            let retained = self.all_script_ids().contains(&id);
            let writes = self.shortcut_writes(&id, None, retained);
            if !writes.is_empty() {
                self.follow.insert(token, writes);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn switch_row(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        enabled: bool,
        edit: fn(&mut model::Script, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let toggle = Rc::new(move |_: &mut Window, cx: &mut App| {
            if enabled {
                view.update(cx, |this, cx| this.flip(|form| edit(form, !checked), cx))
            }
        });
        h_flex()
            .gap_3()
            .items_center()
            .justify_between()
            .when(!enabled, |row| row.opacity(0.64))
            .child(div().text_sm().child(label))
            .child(switch(id, checked, toggle, window, cx))
            .into_any_element()
    }

    pub(super) fn editor_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.editor.as_ref()?;
        let (form, editing, problem_text) =
            (editor.form.clone(), editor.editing.clone(), editor.problem);
        let (keybinding, recording) = (editor.keybinding.clone(), editor.recording);
        let can_write_keys = self.can_write_keys(cx);
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let icons =
            h_flex()
                .gap_1()
                .flex_wrap()
                .children(
                    model::SCRIPT_ICONS
                        .iter()
                        .enumerate()
                        .map(|(index, (wire, label))| {
                            let selected = form.icon == *wire;
                            let wire = *wire;
                            button(("project-action-icon", index), Variant::Outline, true, cx)
                                .when(selected, |b| b.bg(theme.accent))
                                .child(action_icon(wire).size(px(14.)))
                                .child(*label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.flip(|form| form.icon = wire.to_owned(), cx)
                                }))
                        }),
                );
        let field = |label: &'static str, control: AnyElement| {
            v_flex()
                .gap_1()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
                .child(control)
                .into_any_element()
        };
        let name = sm_field(&self.script_name, false, false, false, window, cx);
        let focused = self
            .script_command
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        let command = div()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(if focused { theme.ring } else { theme.input })
            .bg(background)
            .text_size(px(14.))
            .child(
                Textarea::new(&self.script_command)
                    .appearance(false)
                    .bordered(false)
                    .aria_label("Command"),
            );
        let preview = v_flex()
            .gap_1()
            .child(sm_field(
                &self.script_preview,
                true,
                false,
                false,
                window,
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Open this URL in the in-app preview when this action runs."),
            );
        let has_preview = !self.script_preview.read(cx).value().trim().is_empty();
        let shortcut = v_flex()
            .gap_1()
            .child(
                div()
                    .id("project-action-keybinding")
                    .h(px(32.))
                    .px(px(11.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if recording { theme.ring } else { theme.input })
                    .bg(background)
                    .text_size(px(14.))
                    .when(!can_write_keys, |cell| cell.opacity(0.64))
                    .when(can_write_keys, |cell| cell.cursor_pointer())
                    .child(if recording || keybinding.is_empty() {
                        div()
                            .text_color(theme.muted_foreground)
                            .child("Press shortcut")
                            .into_any_element()
                    } else {
                        div().child(keybinding.clone()).into_any_element()
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.start_key_recording(cx))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        "Press a shortcut. Use Backspace to clear. Shortcuts are environment-wide. Projects using the same action share its shortcut.",
                    ),
            );
        let mut body = vec![
            field("Name", name.into_any_element()),
            field("Icon", icons.into_any_element()),
            field("Keybinding", shortcut.into_any_element()),
            field("Command", command.into_any_element()),
            field("Preview URL (optional)", preview.into_any_element()),
            self.switch_row(
                "project-action-setup",
                "Run automatically on worktree creation",
                form.run_on_worktree_create,
                true,
                |f, v| f.run_on_worktree_create = v,
                window,
                cx,
            ),
            self.switch_row(
                "project-action-wait",
                "Wait for it to finish before the agent starts",
                form.wait_for_setup,
                form.run_on_worktree_create,
                |f, v| f.wait_for_setup = v,
                window,
                cx,
            ),
            self.switch_row(
                "project-action-settle",
                "Run in the thread's worktree when the thread settles",
                form.run_on_settle,
                true,
                |f, v| f.run_on_settle = v,
                window,
                cx,
            ),
            self.switch_row(
                "project-action-stop",
                "Stop this action when the thread settles",
                form.stop_on_settle,
                true,
                |f, v| f.stop_on_settle = v,
                window,
                cx,
            ),
            self.switch_row(
                "project-action-close-on-success",
                "Close the terminal when the command succeeds",
                form.close_on_success,
                true,
                |f, v| f.close_on_success = v,
                window,
                cx,
            ),
            self.switch_row(
                "project-action-auto-preview",
                "Open preview automatically when this action runs",
                form.auto_open_preview,
                has_preview,
                |f, v| f.auto_open_preview = v,
                window,
                cx,
            ),
        ];
        if let Some(text) = problem_text {
            body.push(problem(text, cx).into_any_element());
        }
        let mut footer: Vec<AnyElement> = Vec::new();
        if let Some(id) = editing.clone() {
            let name = form.name.clone();
            footer.push(
                button("project-action-delete", Variant::Outline, true, cx)
                    .text_color(theme.destructive)
                    .child("Delete")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_script = Some((id.clone(), name.clone()));
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            footer.push(div().flex_1().into_any_element());
        }
        let cancel = view.clone();
        footer.push(
            button("project-action-cancel", Variant::Outline, true, cx)
                .debug_selector(|| "project-action-cancel".to_owned())
                .child("Cancel")
                .on_click(move |_, _, cx| {
                    cancel.update(cx, |this, cx| {
                        this.editor = None;
                        cx.notify();
                    })
                })
                .into_any_element(),
        );
        footer.push(
            button("project-action-save", Variant::Primary, true, cx)
                .debug_selector(|| "project-action-save".to_owned())
                .child(if editing.is_some() {
                    "Save changes"
                } else {
                    "Save action"
                })
                .on_click(cx.listener(|this, _, _, cx| this.save_script(cx)))
                .into_any_element(),
        );
        let dismiss = view;
        Some(dialog_of(
            "project-action-editor",
            DIALOG_WIDTH,
            if editing.is_some() {
                "Edit Action"
            } else {
                "Add Action"
            },
            "Actions are project-scoped commands you can run from the top bar or keybindings.",
            body,
            footer,
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.editor = None;
                    cx.notify();
                })
            },
            cx,
        ))
    }

    pub(super) fn delete_script_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, name) = self.delete_script.clone()?;
        let (go, dismiss) = (cx.entity(), cx.entity());
        Some(confirm_dialog(
            ConfirmSpec::titled(
                "project-action-delete",
                format!("Delete action \"{name}\"?"),
                "This action cannot be undone.",
            )
            .destructive()
            .confirm_label("Delete action"),
            move |_, cx| go.update(cx, |this, cx| this.delete_confirmed(cx)),
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.delete_script = None;
                    cx.notify();
                })
            },
            window,
            cx,
        ))
    }
}

#[allow(dead_code)]
fn _shell(width: f32, cx: &App) -> gpui::Div {
    popup_shell(width, cx)
}
