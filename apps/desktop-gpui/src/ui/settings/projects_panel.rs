//! The Projects tab: `ProjectsSettings.tsx` (the list under "All projects") and
//! `ProjectSettingsPanel.tsx` (Name, Location, Project icon, Pin, Archive, New threads, Actions,
//! Checkouts and Danger). The icon picker dialogs are not here: the buttons show and stay off.
//! Writes go out as `project.update` and `project.delete` per member, and as settings patches
//! for the New threads and Actions overrides; the streams bring the result back.

use super::components::{
    focus_ring, focus_visible, group, note_row, reset_button_labeled, row, section, switch,
    tab_stop,
};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{
    Variant, button, dialog_of, note, problem, warning, xs_button,
};
use super::model_chips::{ChipCtx, ChipHost, Chips};
use super::scope_pickers::ScopeBar;
use super::secret_field::sm_field;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call, command_id};
use crate::keybindings::Keybindings;
use crate::projects::{MachineKind, Member, ProjectEntry};
use crate::providers::Catalog;
use crate::settings::{DeviceSettings, GroupingMode};
use crate::settings_projects::{self as model};
use crate::settings_source_control::{Field, SourceControlConfig};
use crate::status::CallEvent;
use gpui::{ElementId, KeyDownEvent, PathPromptOptions, Subscription};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

mod sections;

/// What the tab reads from the connection, handed over whenever it changes.
#[derive(Clone, PartialEq)]
pub struct ProjectsData {
    pub live: Vec<ProjectEntry>,
    pub archived: Vec<ProjectEntry>,
    pub can_organize: bool,
    pub environment: String,
    pub environment_id: String,
    pub machine: MachineKind,
    /// The project of every listed thread, for the removal's thread count.
    pub thread_projects: Vec<String>,
    pub config: SourceControlConfig,
    pub catalog: Option<Catalog>,
    pub keybindings: Keybindings,
}

/// The select that is open, and the checkout it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuKind {
    ImportScripts,
    Workspace,
    Grouping(usize),
}

/// The action editor: the switches and icon the form holds besides its three text inputs.
struct Editor {
    /// The id of the action being edited; `None` adds one.
    editing: Option<String>,
    form: model::Script,
    problem: Option<&'static str>,
    /// The shortcut as input text, and what it was when the editor opened.
    keybinding: String,
    initial_keybinding: String,
    recording: bool,
}

/// Members still to remove, one `project.delete` at a time as the web does.
struct Removal {
    queue: VecDeque<Member>,
    current: Option<(u64, String)>,
    whole_group: bool,
}

struct ProjectFileRead {
    environment_id: String,
    root: String,
    pending: Option<u64>,
    invalid: bool,
    scripts: Vec<model::T3ProjectFileScript>,
}

const DIALOG_WIDTH: f32 = 512.;
const INFO: &str =
    "Can't find a setting? Keep this project picked above and hop to any other settings page.";
const CHOOSE: &str = "Choose a project to manage its name, icon, checkouts and actions.";

pub struct ProjectsPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    wide: bool,
    live: Vec<ProjectEntry>,
    archived: Vec<ProjectEntry>,
    can_organize: bool,
    environment: String,
    environment_id: String,
    machine: MachineKind,
    /// The project of every listed thread, for the removal's thread count.
    thread_projects: Vec<String>,
    config: SourceControlConfig,
    chips: Chips,
    /// Client-side grouping rules by physical key, and the global rule they fall back to.
    grouping: BTreeMap<String, GroupingMode>,
    global_grouping: GroupingMode,
    /// Settings writes in flight, with what to put back and the failure title.
    saves: HashMap<u64, (SourceControlConfig, &'static str)>,
    /// The shortcut writes that follow a settings write once it succeeds.
    follow: HashMap<u64, Vec<(Call, Value)>>,
    keybindings: Keybindings,
    _keys: Option<Subscription>,
    menu: Option<(MenuKind, usize)>,
    editor: Option<Editor>,
    script_name: Entity<InputState>,
    script_preview: Entity<InputState>,
    script_command: Entity<TextareaState>,
    /// The action the delete confirmation asks about: its id and name.
    delete_script: Option<(String, String)>,
    name: Entity<InputState>,
    /// The group and title the name input shows.
    seeded: Option<(String, String)>,
    /// Writes in flight, with the failure title each reports.
    pending: HashMap<u64, &'static str>,
    removal: Option<Removal>,
    error: Option<String>,
    /// The members the removal confirmation asks about.
    confirm: Option<Vec<Member>>,
    project_file: Option<ProjectFileRead>,
    _subscriptions: Vec<Subscription>,
}

impl ProjectsPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (chips, _) = Chips::new(window, cx);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Project name"));
        let script_name = cx.new(|cx| InputState::new(window, cx).placeholder("Test"));
        let script_preview =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://localhost:5173"));
        let script_command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("bun test")
                .auto_grow(3, 6)
        });
        let subscriptions = vec![
            cx.observe(&scope, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &name,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Blur | InputEvent::PressEnter { .. } => this.commit_name(cx),
                    _ => {}
                },
            ),
        ];
        Self {
            actions,
            scope,
            wide: true,
            live: Vec::new(),
            archived: Vec::new(),
            can_organize: false,
            environment: String::new(),
            environment_id: String::new(),
            machine: MachineKind::Desktop,
            thread_projects: Vec::new(),
            config: SourceControlConfig::default(),
            chips,
            grouping: DeviceSettings::grouping_overrides(),
            global_grouping: DeviceSettings::load().project_grouping,
            saves: HashMap::new(),
            follow: HashMap::new(),
            keybindings: Keybindings::default(),
            _keys: None,
            menu: None,
            editor: None,
            script_name,
            script_preview,
            script_command,
            delete_script: None,
            name,
            seeded: None,
            pending: HashMap::new(),
            removal: None,
            error: None,
            confirm: None,
            project_file: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub fn set_data(&mut self, data: ProjectsData, cx: &mut Context<Self>) {
        let ProjectsData {
            live,
            archived,
            can_organize,
            environment,
            environment_id,
            machine,
            thread_projects,
            config,
            catalog,
            keybindings,
        } = data;
        let mut changed = false;
        macro_rules! take {
            ($field:ident, $value:expr) => {
                if self.$field != $value {
                    self.$field = $value;
                    changed = true;
                }
            };
        }
        take!(live, live);
        take!(archived, archived);
        take!(can_organize, can_organize);
        take!(environment, environment);
        take!(environment_id, environment_id);
        take!(machine, machine);
        take!(thread_projects, thread_projects);
        changed |= self.chips.set_catalog(catalog);
        take!(keybindings, keybindings);
        if self.saves.is_empty() {
            take!(config, config);
        }
        if changed {
            cx.notify();
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        self.removal = None;
        self.editor = None;
        self.delete_script = None;
        self.menu = None;
        let _ = self.chips.close();
        self.error = None;
        self.project_file = None;
        self.seeded = None;
        self.grouping = DeviceSettings::grouping_overrides();
        self.global_grouping = DeviceSettings::load().project_grouping;
        cx.notify();
    }

    /// Closes the innermost open layer (a select, a confirmation, the editor); returns whether
    /// there was one, so Escape stops there.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.chips.close()
            || self.menu.take().is_some()
            || self.confirm.take().is_some()
            || self.delete_script.take().is_some()
            || self.editor.take().is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    /// Every listed project but the scratch one: the live groups, then the archived.
    /// `useSettingsProjectGroups`: live and archived groups together, by display name.
    fn groups(&self) -> impl Iterator<Item = &ProjectEntry> {
        let mut all: Vec<&ProjectEntry> = self
            .live
            .iter()
            .chain(&self.archived)
            .filter(|entry| !entry.scratch)
            .collect();
        all.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| b.title.cmp(&a.title))
        });
        all.into_iter()
    }

    fn selected(&self, cx: &App) -> Option<&ProjectEntry> {
        let key = self.scope.read(cx).search().project.clone()?;
        self.groups().find(|entry| entry.scope_key() == key)
    }

    fn read_project_file(&mut self, entry: &ProjectEntry, cx: &App) {
        if self.environment_id.is_empty()
            || self
                .scope
                .read(cx)
                .search()
                .machine
                .as_deref()
                .is_some_and(|id| id != "primary")
        {
            self.project_file = None;
            return;
        }
        if self.project_file.as_ref().is_some_and(|read| {
            read.environment_id == self.environment_id && read.root == entry.root
        }) {
            return;
        }
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::ReadFile,
            payload: json!({"cwd": entry.root, "relativePath": "t3.json", "allowMissing": true}),
        };
        self.project_file = Some(ProjectFileRead {
            environment_id: self.environment_id.clone(),
            root: entry.root.clone(),
            pending: self.actions.try_send(action).is_ok().then_some(token),
            invalid: false,
            scripts: Vec::new(),
        });
    }

    /// The selected representative checkout's actions, which decide what the import offers.
    fn representative_scripts(&self, entry: &ProjectEntry) -> Vec<model::Script> {
        self.checkout_scripts(&entry.id)
    }

    fn checkout_scripts(&self, project_id: &String) -> Vec<model::Script> {
        model::decode_scripts(&self.config.effective(
            Field::Scripts,
            std::slice::from_ref(project_id),
            true,
        ))
    }

    /// The web's `Different actions across checkouts` state for the current scope.
    fn actions_mixed(&self, entry: &ProjectEntry) -> bool {
        let Some(first) = entry.members.first() else {
            return false;
        };
        let first = self.checkout_scripts(&first.id);
        entry
            .members
            .iter()
            .skip(1)
            .any(|member| self.checkout_scripts(&member.id) != first)
    }

    fn send(&mut self, project_id: &str, payload: Value, failure: &str) -> Option<u64> {
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::ProjectsMutate,
            payload,
        };
        match self.actions.try_send(action) {
            Ok(()) => Some(token),
            Err(_) => {
                self.error = Some(format!("{failure}: could not send the request"));
                eprintln!("[projects] could not send the update for {project_id}");
                None
            }
        }
    }

    /// One `project.update` per member, the web's `updateProjectGroup`.
    fn update(
        &mut self,
        members: &[Member],
        fields: Value,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        for member in members {
            let payload = model::update_payload(&member.id, command_id(), fields.clone());
            if let Some(token) = self.send(&member.id, payload, failure) {
                self.pending.insert(token, failure);
            }
        }
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if let Some(read) = self.project_file.as_mut()
            && read.pending == Some(token)
        {
            if !matches!(event, CallEvent::Progress(_)) {
                read.pending = None;
                read.invalid = matches!(&event, CallEvent::Done(value) if model::project_file_is_invalid(value));
                read.scripts = match &event {
                    CallEvent::Done(value) if !read.invalid => {
                        model::project_file_scripts(value).unwrap_or_default()
                    }
                    _ => Vec::new(),
                };
                cx.notify();
            }
            return;
        }
        if !matches!(event, CallEvent::Progress(_))
            && self
                .chips
                .settled(token, matches!(event, CallEvent::Failed(_)))
        {
            cx.notify();
            return;
        }
        if let Some((previous, failure)) = self.saves.remove(&token) {
            let follow = self.follow.remove(&token);
            if let CallEvent::Failed(message) = event {
                self.config = previous;
                if self.error.is_none() {
                    self.error = Some(format!("{failure}: {message}"));
                }
            } else if matches!(event, CallEvent::Progress(_)) {
                self.saves.insert(token, (previous, failure));
                if let Some(follow) = follow {
                    self.follow.insert(token, follow);
                }
                return;
            } else {
                for (call, payload) in follow.into_iter().flatten() {
                    self.send_shortcut(call, payload);
                }
            }
            cx.notify();
            return;
        }
        if self
            .removal
            .as_ref()
            .and_then(|removal| removal.current.as_ref())
            .is_some_and(|(current, _)| *current == token)
        {
            self.on_removal(event, cx);
            return;
        }
        let Some(failure) = self.pending.get(&token).copied() else {
            return;
        };
        match event {
            CallEvent::Progress(_) => return,
            CallEvent::Done(_) => {}
            CallEvent::Failed(message) => {
                if self.error.is_none() {
                    self.error = Some(format!("{failure}: {message}"));
                }
            }
        }
        self.pending.remove(&token);
        cx.notify();
    }

    /// One removal answered: the next member goes out, or the removal ends (the web stops at the
    /// first failure and leaves the settings page for the list only when the whole group went).
    fn on_removal(&mut self, event: CallEvent, cx: &mut Context<Self>) {
        let title = self
            .removal
            .as_ref()
            .and_then(|removal| removal.current.as_ref())
            .map(|(_, title)| title.clone())
            .unwrap_or_default();
        match event {
            CallEvent::Progress(_) => return,
            CallEvent::Done(_) => self.next_removal(cx),
            CallEvent::Failed(message) => {
                self.removal = None;
                self.error = Some(format!("Failed to remove \"{title}\": {message}"));
            }
        }
        cx.notify();
    }

    fn next_removal(&mut self, cx: &mut Context<Self>) {
        let Some(removal) = self.removal.as_mut() else {
            return;
        };
        let Some(member) = removal.queue.pop_front() else {
            let whole_group = removal.whole_group;
            self.removal = None;
            if whole_group {
                self.scope
                    .update(cx, |bar, cx| bar.select_project("all", cx));
            }
            return;
        };
        let payload = model::delete_payload(&member.id, command_id());
        let failure = format!("Failed to remove \"{}\"", member.title);
        match self.send(&member.id, payload, &failure) {
            Some(token) => {
                if let Some(removal) = self.removal.as_mut() {
                    removal.current = Some((token, member.title));
                }
            }
            None => self.removal = None,
        }
    }

    fn commit_name(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected(cx).cloned() else {
            return;
        };
        let value = self.name.read(cx).value().to_string();
        match model::title_to_write(&entry.members, &value) {
            Err(message) => {
                self.error = Some(message.to_owned());
                cx.notify();
            }
            Ok(None) => {}
            Ok(Some(title)) => {
                self.update(
                    &entry.members,
                    json!({ "title": title }),
                    "Failed to rename project",
                    cx,
                );
            }
        }
    }

    fn change_location(&mut self, member: Member, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Change location".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await;
            this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.first() {
                        this.update(
                            std::slice::from_ref(&member),
                            json!({ "workspaceRoot": path.to_string_lossy() }),
                            "Failed to change project location",
                            cx,
                        );
                    }
                }
                Ok(Err(error)) => {
                    this.error = Some(format!("Failed to change project location: {error}"));
                    cx.notify();
                }
                _ => {}
            })
            .ok();
        })
        .detach();
    }

    /// Removes the confirmed members, `removeMembers`: one `project.delete` with `force` each.
    fn remove(&mut self, cx: &mut Context<Self>) {
        let Some(members) = self.confirm.take() else {
            return;
        };
        let Some(entry) = self.selected(cx).cloned() else {
            return;
        };
        self.error = None;
        self.removal = Some(Removal {
            whole_group: members.len() == entry.members.len(),
            queue: members.into(),
            current: None,
        });
        self.next_removal(cx);
        cx.notify();
    }

    fn seed_name(&mut self, entry: &ProjectEntry, window: &mut Window, cx: &mut Context<Self>) {
        let seed = (entry.key.clone(), entry.title.clone());
        if self.seeded.as_ref() == Some(&seed) {
            return;
        }
        let editing = self.name.read(cx).focus_handle(cx).is_focused(window);
        if editing && self.seeded.as_ref().is_some_and(|(key, _)| *key == seed.0) {
            return;
        }
        self.name.update(cx, |state, cx| {
            state.set_value(entry.title.clone(), window, cx)
        });
        self.seeded = Some(seed);
    }

    /// `SettingsScopeNotice`'s project choices: the second line is "Archived", the machines when
    /// another group has the same name, then the workspace root.
    fn list_secondary(&self, entry: &ProjectEntry, cx: &App) -> String {
        let shared_name = self
            .groups()
            .any(|other| other.scope_key() != entry.scope_key() && other.title == entry.title);
        let mut parts: Vec<String> = Vec::new();
        if entry.archived {
            parts.push("Archived".to_owned());
        }
        if shared_name {
            let data = self.scope.read(cx).data();
            let mut machines: Vec<String> = Vec::new();
            let environments = data
                .projects
                .iter()
                .find(|project| project.key == entry.scope_key())
                .map(|project| project.environments.as_slice())
                .unwrap_or_default();
            for id in environments {
                let name = data.environments.iter().find(|e| &e.id == id).map_or_else(
                    || id.clone(),
                    |e| crate::settings_labs::environment_label(e, &data.environments),
                );
                if !machines.contains(&name) {
                    machines.push(name);
                }
            }
            parts.push(machines.join(", "));
        }
        parts.push(entry.root.clone());
        parts.retain(|part| !part.is_empty());
        parts.join(" \u{b7} ")
    }

    fn list_row(
        &self,
        entry: &ProjectEntry,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let key = entry.scope_key().to_owned();
        let hover = theme.accent;
        let secondary = self.list_secondary(entry, cx);
        let focus = tab_stop(
            &ElementId::from(("settings-project-row-focus", index)),
            window,
            cx,
        );
        let ring = focus_visible(&focus, window);
        let pick = {
            let key = key.clone();
            cx.listener(move |this, _: &KeyDownEvent, _, cx| {
                this.scope
                    .update(cx, |bar, cx| bar.select_project(&key, cx));
            })
        };
        h_flex()
            .id(("settings-project-row", index))
            .relative()
            .track_focus(&focus)
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .cursor_pointer()
            .hover(move |style| style.bg(hover.opacity(0.5)))
            .on_key_down(move |event, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    pick(event, window, cx);
                }
            })
            .child(project_icon(&entry.icon, 16., cx))
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(entry.title.clone()),
                    )
                    .when(!secondary.is_empty(), |column| {
                        column.child(
                            div()
                                .id(("settings-project-secondary", index))
                                .truncate()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .tooltip(tooltip(secondary.clone()))
                                .child(secondary),
                        )
                    }),
            )
            .child(
                Icon::new(Icons::ChevronRight)
                    .size(px(16.))
                    .text_color(theme.muted_foreground),
            )
            .when(ring, |row| row.child(focus_ring(0., cx)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.scope
                    .update(cx, |bar, cx| bar.select_project(&key, cx));
            }))
            .into_any_element()
    }

    fn callout(text: &'static str, cx: &App) -> AnyElement {
        // `Alert variant="info"`: `--info` is blue-500 in both themes.
        let theme = Tokens::of(cx);
        let info: Hsla = gpui::rgb(0x3b82f6).into();
        h_flex()
            .items_start()
            .gap_2()
            .rounded(px(12.))
            .border_1()
            .border_color(info.opacity(0.32))
            .bg(info.opacity(0.04))
            .px(px(14.))
            .py_3()
            .text_size(px(14.))
            .line_height(px(20.))
            .child(
                div()
                    .h(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(Icon::new(Icons::Info).size(px(16.)).text_color(info)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_color(theme.muted_foreground)
                    .child(text),
            )
            .into_any_element()
    }

    fn detail(
        &mut self,
        entry: ProjectEntry,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.seed_name(&entry, window, cx);
        let theme = Tokens::of(cx);
        let wide = self.wide;
        let members = entry.members.clone();
        let single = (members.len() == 1).then(|| members[0].clone());
        let organize = editable && self.can_organize;
        let pinned = members.iter().any(|m| m.pinned);
        let archived = !members.is_empty() && members.iter().all(|m| m.archived);
        let view = cx.entity();

        let name_field = div()
            .w(px(256.))
            .child(sm_field(&self.name, false, false, !editable, window, cx));
        let mut rows = vec![
            row(
                "Name",
                "The shared name for this project group in the sidebar and thread lists.",
                None,
                name_field.into_any_element(),
                wide,
                cx,
            )
            .into_any_element(),
        ];

        if let Some(member) = single.clone() {
            let change = button("project-location-change", Variant::Outline, editable, cx)
                .child("Change...")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_location(member.clone(), window, cx)
                }));
            rows.push(
                row(
                    "Location",
                    div().child(entry.root.clone()),
                    None,
                    change.into_any_element(),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }

        let icon_reset =
            (editable && members.iter().any(|m| !model::has_default_icon(m))).then(|| {
                let (view, members) = (view.clone(), members.clone());
                reset_button_labeled(
                    "project-icon-reset",
                    "Reset to automatic",
                    move |_, _, cx| {
                        let members = members.clone();
                        view.update(cx, |this, cx| {
                            this.update(
                                &members,
                                json!({ "faviconPath": null, "projectIcon": null }),
                                "Failed to update project icon",
                                cx,
                            )
                        })
                    },
                    window,
                    cx,
                )
            });
        let icon_description = members
            .first()
            .map_or_else(|| "Automatic".to_owned(), model::icon_description);
        let icon_controls = h_flex()
            .gap_2()
            .items_center()
            .child(project_icon(&entry.icon, 24., cx))
            .child(button("project-icon-choose", Variant::Outline, false, cx).child("Choose icon"))
            .child(button("project-file-choose", Variant::Outline, false, cx).child("Choose file"));
        rows.push(
            row(
                "Project icon",
                icon_description,
                icon_reset,
                icon_controls.into_any_element(),
                wide,
                cx,
            )
            .into_any_element(),
        );

        if organize {
            let toggle = {
                let (view, members) = (view.clone(), members.clone());
                Rc::new(move |_: &mut Window, cx: &mut App| {
                    let members = members.clone();
                    view.update(cx, |this, cx| {
                        let next = !pinned;
                        this.update(
                            &members,
                            json!({ "pinned": next }),
                            if next {
                                "Failed to pin project"
                            } else {
                                "Failed to unpin project"
                            },
                            cx,
                        )
                    })
                })
            };
            rows.push(
                row(
                    "Pin",
                    "Pinned projects come first in project pickers.",
                    None,
                    switch("project-pin", pinned, toggle, window, cx),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
            let members_for_archive = members.clone();
            let archive = button("project-archive", Variant::Outline, true, cx)
                .child(if archived { "Unarchive" } else { "Archive" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = !archived;
                    this.update(
                        &members_for_archive,
                        json!({ "archived": next }),
                        if next {
                            "Failed to archive project"
                        } else {
                            "Failed to unarchive project"
                        },
                        cx,
                    )
                }));
            rows.push(
                row(
                    "Archive",
                    if archived {
                        "Hidden from project pickers. Threads and files are kept."
                    } else {
                        "Hides the project from project pickers. Threads and files are kept."
                    },
                    None,
                    archive.into_any_element(),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }

        let mut page = v_flex().gap_8();
        page = page.child(Self::callout(INFO, cx));
        if !editable {
            page = page.child(
                div()
                    .px_4()
                    .child(note("This connection cannot change this project.", cx)),
            );
        }
        if let Some(error) = self.error.clone() {
            page = page.child(div().px_4().child(problem(error, cx)));
        }
        page = page.child(group(rows, cx));

        page = page.child(self.new_threads(&entry, editable, window, cx));
        page = page.child(self.actions_section(&entry, editable, window, cx));
        page = page.child(self.checkouts_section(&entry, editable, window, cx));

        if editable {
            let danger = model::danger(false, members.len());
            let remove = button(
                "project-remove",
                Variant::Outline,
                self.removal.is_none(),
                cx,
            )
            .text_color(theme.destructive)
            .child(Icon::new(Icons::Trash).size(px(14.)))
            .child(danger.button)
            .on_click(cx.listener({
                let members = members.clone();
                move |this, _, _, cx| {
                    this.confirm = Some(members.clone());
                    cx.notify();
                }
            }));
            page = page.child(section(
                "Danger",
                group(
                    vec![
                        row(
                            danger.title,
                            danger.description,
                            None,
                            remove.into_any_element(),
                            wide,
                            cx,
                        )
                        .into_any_element(),
                    ],
                    cx,
                ),
            ));
        }
        page.into_any_element()
    }

    fn confirm_view(
        &self,
        view: Entity<Self>,
        entry: &ProjectEntry,
        targets: &[Member],
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let threads = self
            .thread_projects
            .iter()
            .filter(|id| targets.iter().any(|m| &m.id == *id))
            .count();
        let message = model::confirmation(
            targets,
            entry.members.len(),
            false,
            &entry.title,
            Some(self.environment.as_str()),
            threads,
        );
        let (go, dismiss) = (view.clone(), view);
        confirm_dialog(
            ConfirmSpec::from_message("project-remove", &message).destructive(),
            move |_, cx| go.update(cx, |this, cx| this.remove(cx)),
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.confirm = None;
                    cx.notify();
                })
            },
            window,
            cx,
        )
    }

    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(view) = self.delete_script_view(window, cx) {
            return Some(view);
        }
        if let Some(view) = self.editor_view(window, cx) {
            return Some(view);
        }
        let targets = self.confirm.clone()?;
        let Some(entry) = self.selected(cx).cloned() else {
            self.confirm = None;
            return None;
        };
        Some(self.confirm_view(cx.entity(), &entry, &targets, window, cx))
    }
}

impl Render for ProjectsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wanted = self.scope.read(cx).search().project.clone();
        let Some(key) = wanted else {
            self.project_file = None;
            let theme = Tokens::of(cx);
            let rows: Vec<AnyElement> = self
                .groups()
                .cloned()
                .collect::<Vec<_>>()
                .iter()
                .enumerate()
                .map(|(index, entry)| self.list_row(entry, index, window, cx))
                .collect();
            let body = group(rows, cx).into_any_element();
            return v_flex()
                .gap_4()
                .child(
                    div()
                        .px_4()
                        .text_size(px(14.))
                        .text_color(theme.muted_foreground)
                        .child(CHOOSE),
                )
                .child(body)
                .into_any_element();
        };
        let Some(entry) = self
            .groups()
            .find(|entry| entry.scope_key() == key)
            .cloned()
        else {
            self.project_file = None;
            return div()
                .px_4()
                .child(note("This project is no longer available.", cx))
                .into_any_element();
        };
        self.read_project_file(&entry, cx);
        let editable = !entry.members.is_empty();
        self.detail(entry, editable, window, cx)
    }
}

impl ChipHost for ProjectsPanel {
    fn chips(&self) -> &Chips {
        &self.chips
    }

    fn chips_mut(&mut self) -> &mut Chips {
        &mut self.chips
    }

    fn chip_ctx(&self, cx: &App) -> ChipCtx {
        ChipCtx {
            in_project: true,
            members: self.selected(cx).map(Self::member_ids).unwrap_or_default(),
            connected: true,
        }
    }

    fn chip_config(&self) -> &SourceControlConfig {
        &self.config
    }

    fn chip_write(&mut self, changes: Vec<(Field, Option<Value>)>, cx: &mut Context<Self>) {
        if let Some(entry) = self.selected(cx).cloned() {
            self.write_settings(&entry, changes, "Failed to save model", cx);
        }
    }

    fn chip_call(&mut self, payload: Value) -> Option<u64> {
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload,
        };
        self.actions.try_send(action).ok().map(|()| token)
    }

    fn chip_opened(&mut self) {
        self.menu = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{Member, ProjectEntry, ProjectIcon};
    use crate::settings_labs::{Environment, ScopeData};
    use gpui::{Entity, Modifiers};
    use serde_json::json;

    const TARGET_ID: &str = "p-target";
    const OTHER_ID: &str = "p-other";

    fn member(id: &str, root: &str) -> Member {
        Member {
            id: id.to_owned(),
            title: id.to_owned(),
            root: root.to_owned(),
            ..Member::default()
        }
    }

    fn entry() -> ProjectEntry {
        ProjectEntry {
            key: "repo".to_owned(),
            id: TARGET_ID.to_owned(),
            member_ids: vec![TARGET_ID.to_owned(), OTHER_ID.to_owned()],
            title: "Repo".to_owned(),
            icon: ProjectIcon::for_title("Repo"),
            pinned: false,
            scratch: false,
            root: "/work/target".to_owned(),
            logical_key: Some("repo".to_owned()),
            remote: Vec::new(),
            repository: None,
            members: vec![
                member(TARGET_ID, "/work/target"),
                member(OTHER_ID, "/work/other"),
            ],
            archived: false,
        }
    }

    fn config() -> SourceControlConfig {
        SourceControlConfig::from_settings(&json!({
            "defaultProjectScripts": [],
            "projectSettingsOverrides": {
                TARGET_ID: {
                    "defaultProjectScripts": [{
                        "id": "build",
                        "name": "Build",
                        "command": "make",
                        "icon": "build",
                        "runOnWorktreeCreate": false,
                        "closeOnSuccess": true
                    }]
                },
                OTHER_ID: {
                    "defaultProjectScripts": [{
                        "id": "lint",
                        "name": "Lint",
                        "command": "lint",
                        "icon": "lint",
                        "runOnSettle": true
                    }]
                }
            }
        }))
    }

    fn panel<'a>(
        cx: &'a mut gpui::TestAppContext,
    ) -> (
        Entity<ProjectsPanel>,
        async_channel::Receiver<Action>,
        &'a mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| ScopeBar::new(window, cx));
            ProjectsPanel::new(actions.clone(), scope, window, cx)
        });
        let entry = entry();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_data(
                    ProjectsData {
                        live: vec![entry.clone()],
                        archived: Vec::new(),
                        can_organize: true,
                        environment: "Primary".to_owned(),
                        environment_id: "primary".to_owned(),
                        machine: MachineKind::Desktop,
                        thread_projects: Vec::new(),
                        config: config(),
                        catalog: None,
                        keybindings: Keybindings::default(),
                    },
                    cx,
                );
            });
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |scope, cx| {
                scope.set_data(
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
                        projects: vec![crate::settings_labs::Project {
                            key: "repo".to_owned(),
                            name: "Repo".to_owned(),
                            root: "/work/target".to_owned(),
                            icon: ProjectIcon::for_title("Repo"),
                            archived: false,
                            environments: vec!["primary".to_owned()],
                        }],
                    },
                    cx,
                );
                scope.select_project("repo", cx);
            });
        });
        (panel, calls, cx)
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    #[gpui::test]
    fn import_menu_reads_the_representative_checkout_and_saves_each_checkout(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, cx) = panel(cx);
        let entry = entry();
        assert!(cx.update(|_, cx| panel.read(cx).actions_mixed(&entry)));

        draw(cx);
        let (token, payload) = match calls.try_recv().expect("t3.json read") {
            Action::Call {
                token,
                call: Call::ReadFile,
                payload,
            } => (token, payload),
            other => panic!("unexpected action: {other:?}"),
        };
        assert_eq!(
            payload,
            json!({"cwd": "/work/target", "relativePath": "t3.json", "allowMissing": true})
        );

        let contents = r#"{
            // The first Build is already in the target checkout, and the second shares a command.
            "scripts": [
                {"name": "Build", "command": "make release", "icon": "build"},
                {"name": "Test", "command": "bun test", "icon": "test"},
                {"name": "Build", "command": "make", "icon": "build"},
                {"name": "Deploy", "command": "deploy", "icon": "debug", "closeOnSuccess": true}
            ]
        }"#;
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"exists": true, "contents": contents})),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "project-action-import");

        assert!(cx.debug_bounds("project-action-import-item-0").is_none());
        assert!(cx.debug_bounds("project-action-import-item-1").is_some());
        assert!(cx.debug_bounds("project-action-import-item-2").is_none());
        assert!(cx.debug_bounds("project-action-import-item-3").is_some());

        // The visible Deploy row keeps its t3.json index 3, not filtered position 1.
        click(cx, "project-action-import-item-3");
        let payload = match calls.try_recv().expect("settings update") {
            Action::Call {
                call: Call::UpdateSettings,
                payload,
                ..
            } => payload,
            other => panic!("unexpected action: {other:?}"),
        };
        let overrides = payload["patch"]["projectSettingsOverrides"]
            .as_object()
            .expect("project overrides");
        let target = overrides[TARGET_ID]["defaultProjectScripts"]
            .as_array()
            .expect("target scripts");
        let other = overrides[OTHER_ID]["defaultProjectScripts"]
            .as_array()
            .expect("other scripts");

        assert_eq!(target.len(), 2);
        assert_eq!(target[0]["id"], "build");
        assert_eq!(target[0]["icon"], "build");
        assert_eq!(target[0]["closeOnSuccess"], true);
        assert_eq!(other.len(), 2);
        assert_eq!(other[0]["id"], "lint");
        assert_eq!(other[0]["icon"], "lint");
        assert_eq!(other[0]["runOnSettle"], true);

        assert_eq!(target[1], other[1]);
        assert_eq!(target[1]["id"], "deploy");
        assert_eq!(target[1]["name"], "Deploy");
        assert_eq!(target[1]["icon"], "debug");
        assert_eq!(target[1]["closeOnSuccess"], true);
        assert_eq!(target[1].get("previewUrl"), None);
        assert!(cx.update(|_, cx| panel.read(cx).editor.is_none()));
    }
}
