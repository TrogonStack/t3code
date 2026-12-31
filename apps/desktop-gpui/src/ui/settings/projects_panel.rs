//! The Projects tab: `ProjectsSettings.tsx` (the list under "All projects") and
//! `ProjectSettingsPanel.tsx` (Name, Location, Project icon, Pin, Archive, New threads, Actions,
//! Checkouts, Open project conversation, project instructions and Danger). Writes go out as
//! `project.update` and `project.delete` per member, and as
//! settings patches for the New threads and Actions overrides and for each checkout's
//! `setProjectInstructions`; the streams bring the result back.

use super::components::{
    focus_ring, focus_visible, group, note_row, outline_button, reset_button_labeled, row, section,
    switch, tab_stop,
};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{
    Variant, button, dialog_of, note, problem, warning, xs_button,
};
use super::model_chips::Chips;
use super::scope_pickers::ScopeBar;
use super::secret_field::sm_field;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call, command_id};
use crate::keybindings::Keybindings;
use crate::projects::SCRATCH_TITLE;
use crate::projects::{MachineKind, Member, ProjectEntry};
use crate::providers::Catalog;
use crate::settings::{DeviceSettings, GroupingMode};
use crate::settings_labs::{Scope, ScopeSearch, resolve};
use crate::settings_projects::{self as model};
use crate::settings_source_control::{Field, SourceControlConfig};
use crate::status::CallEvent;
use gpui::{
    ElementId, KeyDownEvent, MouseButton, MouseDownEvent, MouseUpEvent, PathPromptOptions,
    Subscription,
};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

mod file_picker;
mod icon_picker;
mod project_model;
mod sections;
mod workspace_sections;

const PROJECT_ICON_FAILURE: &str = "Failed to update project icon";

use workspace_sections::{CheckoutKey, FolderDialog, RepositoryState, WorktreeLayoutState};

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
    /// Every environment's project groups, keyed by the scope bar's environment id
    /// (`primary` for the attached one). A scope resolves its real checkout ids and roots here.
    pub environment_projects: HashMap<String, Vec<ProjectEntry>>,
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
    queue: VecDeque<Checkout>,
    current: Option<(u64, String)>,
    deselect_scope: Option<ScopeSearch>,
}

struct ProjectFileRead {
    environment_id: String,
    root: String,
    pending: Option<u64>,
    invalid: bool,
    scripts: Vec<model::T3ProjectFileScript>,
    /// `defaultThreadEnvMode` from this root's own file. `None` is a missing, invalid, failed,
    /// or still-pending read, which has no file tier.
    workspace: Option<String>,
}

/// One environment's project group, as the scope selects it.
#[derive(Clone, Debug)]
struct ScopeTarget {
    environment_id: String,
    entry: ProjectEntry,
}

/// One checkout of the selected project, with the environment that owns it. The web's
/// `SidebarProjectGroupMember` carries the same pairing.
#[derive(Clone, Debug)]
pub(super) struct Checkout {
    /// The scope bar's environment id (`primary` for the attached one).
    pub environment: String,
    /// The environment id a grouping override is stored under.
    pub environment_id: String,
    pub label: String,
    pub secondary: String,
    pub member: Member,
}

/// One `setProjectInstructions` write. `confirmed` is a config snapshot that arrived while the
/// write was in flight, so a late snapshot cannot put a stale copy over the saved text.
struct InstructionSave {
    environment_id: String,
    project_id: String,
    written: Option<String>,
    confirmed: Option<SourceControlConfig>,
}

/// The name field's seed, so a blur after the scope changes cannot rename the next group.
#[derive(Clone, Debug, PartialEq, Eq)]
struct NameSeed {
    scope: ScopeSearch,
    key: String,
    title: String,
}

/// A settings write in flight, with the environment it went to and what to put back.
struct PendingSave {
    environment_id: String,
    previous: SourceControlConfig,
    confirmed: Option<SourceControlConfig>,
    failure: &'static str,
}

const DIALOG_WIDTH: f32 = 512.;
const INFO: &str =
    "Can't find a setting? Keep this project picked above and hop to any other settings page.";
const CHOOSE: &str = "Choose a project to manage its name, icon, checkouts and actions.";
const CONVERSATION_FAILURE: &str = "Could not open project conversation";

/// The coordinator thread a checkout asked to open. `environment` is the scope id
/// (`primary` for the attached machine). A linked id is not rewritten to that machine:
/// this window has no thread route for another environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ProjectsEvent {
    OpenConversation {
        environment: String,
        thread_id: String,
    },
    OpenWelcome {
        environment: String,
        label: String,
    },
}

/// One `orchestration.openProjectCoordinator` call, so its reply opens that checkout only.
struct ConversationOpen {
    environment: String,
    project_id: String,
}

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
    selection: crate::settings_labs::ScopeSearch,
    /// Each linked environment's settings, read through its own connection.
    configs: HashMap<String, SourceControlConfig>,
    linked_catalogs: HashMap<String, crate::providers::Catalog>,
    /// `server.getConfig` requests in flight, by token and environment.
    config_requests: HashMap<u64, String>,
    /// Linked environments whose config this panel already asked for.
    config_attempted: std::collections::HashSet<String>,
    /// Every environment's project groups, keyed by scope environment id.
    environment_projects: HashMap<String, Vec<ProjectEntry>>,
    chips: Chips,
    /// Client-side grouping rules by physical key, and the global rule they fall back to.
    grouping: BTreeMap<String, GroupingMode>,
    global_grouping: GroupingMode,
    /// Settings writes in flight, with what to put back and the failure title.
    saves: HashMap<u64, PendingSave>,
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
    seeded: Option<NameSeed>,
    /// The scope whose scratch reset the next blur must not write back over.
    name_reset_guard: Option<ScopeSearch>,
    /// A left press on the reset control, cleared unless that press becomes a click.
    /// The press blurs the name field before the click exists.
    name_blur_hold: Option<ScopeSearch>,
    /// Rename tokens, so a reply from a previous scope cannot restore this field.
    rename_scope: HashMap<u64, ScopeSearch>,
    /// `scratchWorkspaceRoot` from each linked environment's `server.getConfig`.
    scratch_roots: HashMap<String, String>,
    /// Writes in flight, with the failure title each reports.
    pending: HashMap<u64, &'static str>,
    removal: Option<Removal>,
    error: Option<String>,
    /// The checkouts the removal confirmation asks about.
    confirm: Option<Vec<Checkout>>,
    project_file: Option<ProjectFileRead>,
    /// `t3.json` reads for checkout roots other than the representative import file, keyed by
    /// environment id and that checkout's own root.
    workspace_files: HashMap<(String, String), ProjectFileRead>,
    /// Per-checkout repository and worktree-layout reads.
    repositories: HashMap<CheckoutKey, RepositoryState>,
    worktree_layouts: HashMap<CheckoutKey, WorktreeLayoutState>,
    /// Every request the workspace sections sent, so stale replies are swallowed.
    workspace_tokens: std::collections::HashSet<u64>,
    /// Project instruction editors, keyed by the scope environment id and the checkout's project id.
    instruction_inputs: HashMap<(String, String), Entity<TextareaState>>,
    /// Text the user typed. Absent means the editor shows the stored instructions.
    instruction_drafts: HashMap<(String, String), String>,
    /// The text last written into each editor, so a refresh is not mistaken for a new edit.
    instruction_shown: HashMap<(String, String), String>,
    /// `setProjectInstructions` calls in flight, by token, so a late reply is ignored.
    instruction_saves: HashMap<u64, InstructionSave>,
    /// Succeeded writes that a snapshot from during the save must not roll back.
    instruction_committed: HashMap<(String, String), Option<String>>,
    /// Set while copying stored text into an editor, so that update is not a new draft.
    instruction_syncing: bool,
    /// `orchestration.openProjectCoordinator` calls in flight, by token.
    conversation_opens: HashMap<u64, ConversationOpen>,
    folder_dialog: Option<FolderDialog>,
    folder_input: Entity<InputState>,
    /// The open project-icon dialog. `None` leaves Choose icon on the row.
    icon_picker: Option<model::IconDraft>,
    icon_search: Entity<InputState>,
    icon_letters: Entity<InputState>,
    icon_custom_emoji: Entity<InputState>,
    file_picker: Option<file_picker::FilePicker>,
    local_server_managed: bool,
    file_query: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

fn conversation_failure(message: &str) -> String {
    let detail = if message.is_empty() {
        "An error occurred."
    } else {
        message
    };
    format!("{CONVERSATION_FAILURE}: {detail}")
}

impl gpui::EventEmitter<ProjectsEvent> for ProjectsPanel {}

impl ProjectsPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (chips, _) = Chips::new(window, cx);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Project name")));
        let script_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Test")));
        let script_preview =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://localhost:5173"));
        let script_command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("bun test")
                .auto_grow(3, 6)
        });
        let folder_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/repository"));
        let file_query =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search image files…")));
        let icon_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search all Lucide icons")));
        let icon_letters = cx.new(|cx| InputState::new(window, cx));
        let icon_custom_emoji =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Paste an emoji")));
        let subscriptions =
            vec![
                cx.observe(&scope, |this, _, cx| {
                    this.sync_scope(cx);
                    cx.notify();
                }),
                cx.subscribe_in(
                    &name,
                    window,
                    |this, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Blur | InputEvent::PressEnter { .. } => this.commit_name(cx),
                        InputEvent::Change => this.release_name_reset_on_edit(cx),
                        _ => {}
                    },
                ),
                cx.subscribe_in(
                    &folder_input,
                    window,
                    |this, _, event: &InputEvent, _, cx| match event {
                        InputEvent::Change => {
                            let query = this.folder_input.read(cx).value().to_string();
                            this.folder_query_changed(query, cx);
                        }
                        InputEvent::PressEnter { .. } => this.submit_folder_dialog(cx),
                        _ => {}
                    },
                ),
                cx.subscribe_in(&icon_search, window, |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }),
                cx.subscribe_in(&icon_letters, window, |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }),
                cx.subscribe_in(
                    &icon_custom_emoji,
                    window,
                    |this, _, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            let value = this.icon_custom_emoji.read(cx).value().to_string();
                            if let Some(emoji) = model::first_emoji(&value)
                                && let Some(draft) = this.icon_picker.as_mut()
                            {
                                draft.emoji = emoji;
                            }
                            cx.notify();
                        }
                    },
                ),
                cx.subscribe_in(&file_query, window, |this, _, event: &InputEvent, _, cx| {
                    match event {
                        InputEvent::Change => {
                            let query = this.file_query.read(cx).value().to_string();
                            this.file_query_changed(query, cx);
                        }
                        InputEvent::PressEnter { .. } => this.select_highlighted_file(cx),
                        _ => {}
                    }
                }),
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
            selection: Default::default(),
            configs: HashMap::new(),
            linked_catalogs: HashMap::new(),
            config_requests: HashMap::new(),
            config_attempted: std::collections::HashSet::new(),
            environment_projects: HashMap::new(),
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
            name_reset_guard: None,
            name_blur_hold: None,
            rename_scope: HashMap::new(),
            scratch_roots: HashMap::new(),
            pending: HashMap::new(),
            removal: None,
            error: None,
            confirm: None,
            project_file: None,
            workspace_files: HashMap::new(),
            repositories: HashMap::new(),
            worktree_layouts: HashMap::new(),
            workspace_tokens: std::collections::HashSet::new(),
            instruction_inputs: HashMap::new(),
            instruction_drafts: HashMap::new(),
            instruction_shown: HashMap::new(),
            instruction_saves: HashMap::new(),
            instruction_committed: HashMap::new(),
            instruction_syncing: false,
            conversation_opens: HashMap::new(),
            folder_dialog: None,
            folder_input,
            icon_picker: None,
            icon_search,
            icon_letters,
            icon_custom_emoji,
            file_picker: None,
            local_server_managed: crate::config::Attach::from_env().is_none()
                && crate::config::Config::from_env().is_some(),
            file_query,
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
            environment_projects,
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
        take!(environment_projects, environment_projects);
        if self.instruction_pending_for("primary") {
            let snapshot = config;
            for save in self.instruction_saves.values_mut() {
                if save.environment_id == "primary" {
                    save.confirmed = Some(snapshot.clone());
                }
            }
        } else if self.saves.is_empty() {
            take!(config, config);
        } else {
            drop(config);
        }
        self.sync_scope(cx);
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
        self.workspace_files.clear();
        self.folder_dialog = None;
        self.icon_picker = None;
        self.file_picker = None;
        self.repositories.clear();
        self.worktree_layouts.clear();
        self.seeded = None;
        self.name_reset_guard = None;
        self.name_blur_hold = None;
        self.rename_scope.clear();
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
            || self.editor.take().is_some()
            || self.folder_dialog.take().is_some()
            || self.icon_picker.take().is_some()
            || self.file_picker.take().is_some();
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
        let scope = self.scope.read(cx);
        let key = scope.search().project.as_deref()?;
        let environments = Self::project_environments(scope);
        self.selected_primary(cx)
            .or_else(|| environments.iter().find_map(|id| self.project_on(id, key)))
    }

    fn project_environments(scope: &ScopeBar) -> Vec<String> {
        match crate::settings_labs::resolve(scope.search(), scope.data()) {
            crate::settings_labs::Scope::Project(ids) => ids,
            _ => Vec::new(),
        }
    }

    fn project_on(&self, environment_id: &str, key: &str) -> Option<&ProjectEntry> {
        self.environment_projects
            .get(environment_id)?
            .iter()
            .find(|entry| entry.scope_key() == key)
    }

    fn selected_primary(&self, cx: &App) -> Option<&ProjectEntry> {
        let scope = self.scope.read(cx);
        let key = scope.search().project.as_deref()?;
        Self::project_environments(scope)
            .iter()
            .any(|id| id == "primary")
            .then(|| self.project_on("primary", key))
            .flatten()
    }

    fn environment(&self, id: &str, cx: &App) -> Option<crate::settings_labs::Environment> {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|environment| environment.id == id)
            .cloned()
    }

    fn config_for(&self, environment_id: &str) -> Option<&SourceControlConfig> {
        if environment_id == "primary" {
            Some(&self.config)
        } else {
            self.configs.get(environment_id)
        }
    }

    fn sender_for(&self, environment_id: &str) -> Option<ActionSender> {
        if environment_id == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment_id)
        }
    }

    /// Every environment checkout the scope selects, with that environment's real project ids.
    fn scope_targets(&self, cx: &App) -> Vec<ScopeTarget> {
        let scope = self.scope.read(cx);
        let Some(key) = scope.search().project.as_deref() else {
            return Vec::new();
        };
        Self::project_environments(scope)
            .into_iter()
            .filter_map(|environment_id| {
                let entry = self.project_on(&environment_id, key)?.clone();
                Some(ScopeTarget {
                    environment_id,
                    entry,
                })
            })
            .collect()
    }

    /// The environment the welcome surface targets: the scope's selected environment, preferring
    /// the attached one, with no environment chosen when the scope selects nothing connected.
    fn selected_welcome_target(&self, cx: &App) -> Option<(String, String)> {
        let scope = self.scope.read(cx);
        let data = scope.data();
        let ids = self.scope_environment_ids(cx);
        let connected = |id: &str| {
            data.environments
                .iter()
                .any(|env| env.id == id && env.connected)
        };
        let id = ids
            .iter()
            .find(|id| id.as_str() == "primary" && connected(id))
            .or_else(|| ids.iter().find(|id| connected(id.as_str())))
            .cloned()?;
        let label = data
            .environments
            .iter()
            .find(|env| env.id == id)
            .map(|env| env.label.clone())
            .unwrap_or_else(|| "Primary".to_owned());
        Some((id, label))
    }

    /// The environment the row opens welcome for and the label its description shows.
    fn welcome_row(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (environment, label) = self.selected_welcome_target(cx)?;
        let key = ElementId::Name("projects-open-welcome".into());
        let handle = tab_stop(&key, window, cx);
        let click_environment = environment.clone();
        let click_label = label.clone();
        let key_environment = environment.clone();
        let key_label = label.clone();
        let button = outline_button("projects-open-welcome", cx)
            .track_focus(&handle)
            .debug_selector(|| "projects-open-welcome".to_owned())
            .child(crate::localization::key_or_text("6d55f7af5d5b5d2c", "Open"))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(ProjectsEvent::OpenWelcome {
                    environment: click_environment.clone(),
                    label: click_label.clone(),
                })
            }))
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    cx.emit(ProjectsEvent::OpenWelcome {
                        environment: key_environment.clone(),
                        label: key_label.clone(),
                    });
                }
            }))
            .into_any_element();
        Some(row(
            tr("Import projects and their threads"),
            label.clone(),
            None,
            button,
            self.wide,
            cx,
        ))
    }

    /// The environments the scope selects, whether it is a project, one environment, all of
    /// them, or unavailable.
    pub(super) fn scope_environment_ids(&self, cx: &App) -> Vec<String> {
        let scope = self.scope.read(cx);
        match crate::settings_labs::resolve(scope.search(), scope.data()) {
            crate::settings_labs::Scope::All => scope
                .data()
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
            crate::settings_labs::Scope::Environment(id) => vec![id],
            crate::settings_labs::Scope::Project(ids) => ids,
            crate::settings_labs::Scope::Unavailable(_) => Vec::new(),
        }
    }

    /// Every checkout the scope selects, grouped by environment in scope order. The detail's
    /// `entry` is only one environment's copy of the group; the web renders all of them.
    pub(super) fn checkouts(&self, cx: &App) -> Vec<Checkout> {
        let targets = self.scope_targets(cx);
        let data = self.scope.read(cx).data();
        targets
            .into_iter()
            .flat_map(|target| {
                let labels = data
                    .environments
                    .iter()
                    .find(|environment| environment.id == target.environment_id)
                    .map(|environment| {
                        crate::settings_labs::environment_labels(environment, &data.environments)
                    })
                    .unwrap_or_else(|| crate::settings_labs::EnvironmentLabels {
                        primary: "Environment".to_owned(),
                        secondary: target.environment_id.clone(),
                    });
                let environment_id = if target.environment_id == "primary" {
                    self.environment_id.clone()
                } else {
                    target.environment_id.clone()
                };
                target
                    .entry
                    .members
                    .into_iter()
                    .map(move |member| Checkout {
                        environment: target.environment_id.clone(),
                        environment_id: environment_id.clone(),
                        label: labels.primary.clone(),
                        secondary: labels.secondary.clone(),
                        member,
                    })
            })
            .collect()
    }

    fn has_other_checkouts(&self, cx: &App) -> bool {
        let scope = self.scope.read(cx);
        let search = scope.search();
        let (Some(key), Some(machine)) = (&search.project, &search.machine) else {
            return false;
        };
        scope
            .data()
            .projects
            .iter()
            .find(|project| &project.key == key)
            .is_some_and(|project| project.environments.iter().any(|id| id != machine))
    }

    pub(super) fn can_operate(&self, environment_id: &str, cx: &App) -> bool {
        self.environment(environment_id, cx)
            .is_some_and(|environment| {
                environment.connected
                    && environment
                        .permission
                        .grants(crate::permissions::ScopeRequirement::OrchestrationOperate)
            })
    }

    /// `canEditGroup`: every checkout in the current scope must allow project writes.
    pub(super) fn can_edit_group(&self, cx: &App) -> bool {
        let checkouts = self.checkouts(cx);
        !checkouts.is_empty()
            && checkouts
                .iter()
                .all(|checkout| self.can_operate(&checkout.environment, cx))
    }

    /// The web's project permission note: the shared-checkout copy for a multi-checkout group,
    /// the single-checkout copy otherwise.
    pub(super) fn permission_note(&self, cx: &App) -> Option<&'static str> {
        let checkouts = self.checkouts(cx);
        if checkouts.is_empty() || self.can_edit_group(cx) {
            return None;
        }
        Some(if checkouts.len() > 1 {
            "Shared settings require permission to change every checkout in this group."
        } else {
            "This connection cannot change this project."
        })
    }

    /// The scope's targets that are connected and have their settings loaded, the web's
    /// `targets`. An offline or still-loading environment is not in this list.
    fn configured_targets(&self, cx: &App) -> Vec<ScopeTarget> {
        self.scope_targets(cx)
            .into_iter()
            .filter(|target| {
                self.environment(&target.environment_id, cx)
                    .is_some_and(|environment| environment.connected)
                    && self.config_for(&target.environment_id).is_some()
            })
            .collect()
    }

    /// `selectScopedSettingsEnvironments`: the primary environment when it is connected, else
    /// the first connected one, as the file read and the action list's representative.
    fn representative_target(&self, cx: &App) -> Option<ScopeTarget> {
        let targets = self.configured_targets(cx);
        targets
            .iter()
            .find(|target| target.environment_id == "primary")
            .or_else(|| targets.first())
            .cloned()
    }

    /// Reads a linked environment's settings through its own connection when it enters scope.
    fn sync_scope(&mut self, cx: &mut Context<Self>) {
        let scope = self.scope.read(cx);
        if &self.selection != scope.search() {
            self.selection = scope.search().clone();
            self.menu = None;
            self.editor = None;
            self.delete_script = None;
            self.confirm = None;
            self._keys = None;
            let _ = self.chips.close();
            self.name_reset_guard = None;
            self.name_blur_hold = None;
            self.rename_scope.clear();
            self.conversation_opens.clear();
            self.seeded = None;
            self.icon_picker = None;
            self.file_picker = None;
        }
        let data = scope.data();
        let can_read = |id: &str| {
            data.environments
                .iter()
                .any(|environment| environment.id == id && Self::can_read_config(environment))
        };
        self.configs.retain(|id, _| can_read(id));
        self.scratch_roots.retain(|id, _| can_read(id));
        self.config_attempted.retain(|id| can_read(id));
        self.config_requests.retain(|_, id| can_read(id));
        if self
            .project_file
            .as_ref()
            .is_some_and(|read| read.environment_id != "primary" && !can_read(&read.environment_id))
        {
            self.project_file = None;
        }
        self.workspace_files.retain(|(environment_id, _), _| {
            environment_id == "primary" || can_read(environment_id)
        });
        self.saves
            .retain(|_, save| save.environment_id == "primary" || can_read(&save.environment_id));
        let instruction_visible =
            |environment_id: &str| environment_id == "primary" || can_read(environment_id);
        self.instruction_saves
            .retain(|_, save| instruction_visible(&save.environment_id));
        self.instruction_drafts
            .retain(|(environment_id, _), _| instruction_visible(environment_id));
        self.instruction_shown
            .retain(|(environment_id, _), _| instruction_visible(environment_id));
        self.instruction_committed
            .retain(|(environment_id, _), _| instruction_visible(environment_id));
        let scoped_environments = if scope.search().project.is_some() {
            self.scope_targets(cx)
                .into_iter()
                .map(|target| target.environment_id)
                .collect()
        } else {
            self.scope_environment_ids(cx)
        };
        for environment_id in scoped_environments {
            if environment_id == "primary"
                || self.configs.contains_key(&environment_id)
                || self.config_attempted.contains(&environment_id)
                || self
                    .config_requests
                    .values()
                    .any(|id| id == &environment_id)
            {
                continue;
            }
            let Some(environment) = self.environment(&environment_id, cx) else {
                continue;
            };
            if !Self::can_read_config(&environment) {
                continue;
            }
            let Some(sender) = self.sender_for(&environment.id) else {
                continue;
            };
            let token = model::next_token();
            if sender
                .try_send(Action::Call {
                    token,
                    call: Call::GetConfig,
                    payload: json!({}),
                })
                .is_ok()
            {
                self.config_attempted.insert(environment.id.clone());
                self.config_requests.insert(token, environment.id.clone());
            }
        }
        self.sync_workspace_reads(cx);
    }

    fn can_read_config(environment: &crate::settings_labs::Environment) -> bool {
        environment.connected
            && environment
                .permission
                .grants(crate::permissions::ScopeRequirement::OrchestrationRead)
    }

    pub(super) fn set_linked_config(
        &mut self,
        environment_id: String,
        config: SourceControlConfig,
        cx: &mut Context<Self>,
    ) {
        if !self
            .environment(&environment_id, cx)
            .as_ref()
            .is_some_and(Self::can_read_config)
        {
            return;
        }
        self.config_requests.retain(|_, id| *id != environment_id);
        if self.instruction_pending_for(&environment_id) {
            for save in self.instruction_saves.values_mut() {
                if save.environment_id == environment_id {
                    save.confirmed = Some(config.clone());
                }
            }
        }
        if let Some(save) = self
            .saves
            .values_mut()
            .find(|save| save.environment_id == environment_id)
        {
            save.confirmed = Some(config);
        } else if !self.instruction_pending_for(&environment_id)
            && self.configs.get(&environment_id) != Some(&config)
        {
            self.configs.insert(environment_id, config);
            cx.notify();
        }
    }

    fn read_project_file(&mut self, _entry: &ProjectEntry, cx: &App) {
        let Some(target) = self.representative_target(cx) else {
            self.project_file = None;
            return;
        };
        let root = target.entry.root.clone();
        if self
            .project_file
            .as_ref()
            .is_some_and(|read| read.environment_id == target.environment_id && read.root == root)
        {
            return;
        }
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::ReadFile,
            payload: json!({"cwd": root, "relativePath": "t3.json", "allowMissing": true}),
        };
        let pending = self
            .sender_for(&target.environment_id)
            .and_then(|sender| sender.try_send(action).ok())
            .is_some()
            .then_some(token);
        self.project_file = Some(ProjectFileRead {
            environment_id: target.environment_id,
            root,
            pending,
            invalid: false,
            scripts: Vec::new(),
            workspace: None,
        });
    }

    /// Checkout roots in scope, in scope order, one entry per environment and root.
    fn workspace_roots(&self, cx: &App) -> Vec<(String, String)> {
        let mut roots = Vec::new();
        for target in self.configured_targets(cx) {
            for member in &target.entry.members {
                let key = (target.environment_id.clone(), member.root.clone());
                if !roots.contains(&key) {
                    roots.push(key);
                }
            }
        }
        roots
    }

    /// Reads each in-scope checkout root's own `t3.json`. The representative read stays the
    /// import source and also covers that root, so it is not requested again.
    fn sync_workspace_files(&mut self, cx: &App) {
        let wanted = self.workspace_roots(cx);
        self.workspace_files
            .retain(|key, _| wanted.iter().any(|candidate| candidate == key));
        let covered = self
            .project_file
            .as_ref()
            .map(|read| (read.environment_id.clone(), read.root.clone()));
        for (environment_id, root) in wanted {
            if covered.as_ref() == Some(&(environment_id.clone(), root.clone()))
                || self
                    .workspace_files
                    .contains_key(&(environment_id.clone(), root.clone()))
            {
                continue;
            }
            self.start_workspace_file(environment_id, root);
        }
    }

    fn start_workspace_file(&mut self, environment_id: String, root: String) {
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::ReadFile,
            payload: json!({"cwd": root, "relativePath": "t3.json", "allowMissing": true}),
        };
        let pending = self
            .sender_for(&environment_id)
            .and_then(|sender| sender.try_send(action).ok())
            .is_some()
            .then_some(token);
        self.workspace_files.insert(
            (environment_id.clone(), root.clone()),
            ProjectFileRead {
                environment_id,
                root,
                pending,
                invalid: false,
                scripts: Vec::new(),
                workspace: None,
            },
        );
    }

    /// The settled workspace mode from this environment and root's own file. A pending, failed,
    /// invalid, or foreign file contributes no tier.
    fn file_workspace(&self, environment_id: &str, root: &str) -> Option<String> {
        let read = if self
            .project_file
            .as_ref()
            .is_some_and(|read| read.environment_id == environment_id && read.root == root)
        {
            self.project_file.as_ref()
        } else {
            self.workspace_files
                .get(&(environment_id.to_owned(), root.to_owned()))
        }?;
        if read.pending.is_some() || read.invalid {
            return None;
        }
        read.workspace.clone()
    }

    fn settle_project_file(read: &mut ProjectFileRead, event: &CallEvent) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        read.pending = None;
        read.invalid =
            matches!(event, CallEvent::Done(value) if model::project_file_is_invalid(value));
        read.scripts = match event {
            CallEvent::Done(value) if !read.invalid => {
                model::project_file_scripts(value).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        read.workspace = match event {
            CallEvent::Done(value) if !read.invalid => model::project_file_workspace(value),
            _ => None,
        };
    }

    /// The selected representative checkout's actions, which decide what the import offers.
    fn representative_scripts(&self, cx: &App) -> Vec<model::Script> {
        let Some(target) = self.representative_target(cx) else {
            return Vec::new();
        };
        let Some(member) = target.entry.members.first() else {
            return Vec::new();
        };
        self.checkout_scripts(&target.environment_id, &member.id)
    }

    fn checkout_scripts(&self, environment_id: &str, project_id: &str) -> Vec<model::Script> {
        self.config_for(environment_id)
            .map(|config| {
                model::decode_scripts(&config.effective(
                    Field::Scripts,
                    std::slice::from_ref(&project_id.to_owned()),
                    true,
                ))
            })
            .unwrap_or_default()
    }

    /// The web's `Different actions across checkouts` state for the current scope.
    fn actions_mixed(&self, _entry: &ProjectEntry, cx: &App) -> bool {
        let mut lists = Vec::new();
        for target in self.configured_targets(cx) {
            for member in &target.entry.members {
                lists.push(self.checkout_scripts(&target.environment_id, &member.id));
            }
        }
        let Some(first) = lists.first() else {
            return false;
        };
        lists.iter().skip(1).any(|scripts| scripts != first)
    }

    fn send(&mut self, project_id: &str, payload: Value, failure: &str) -> Option<u64> {
        self.send_to("primary", project_id, payload, failure)
    }

    fn send_to(
        &mut self,
        environment_id: &str,
        project_id: &str,
        payload: Value,
        failure: &str,
    ) -> Option<u64> {
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::ProjectsMutate,
            payload,
        };
        let sent = self
            .sender_for(environment_id)
            .is_some_and(|sender| sender.try_send(action).is_ok());
        if sent {
            Some(token)
        } else {
            self.error = Some(format!("{failure}: could not send the request"));
            eprintln!("[projects] could not send the update for {project_id} on {environment_id}");
            None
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
        if !self.can_edit_group(cx)
            || !self.selected_primary(cx).is_some_and(|entry| {
                members
                    .iter()
                    .all(|member| entry.member_ids.contains(&member.id))
            })
        {
            return;
        }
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
        if self.file_picker_settled(token, &event, cx) {
            return;
        }
        if self.workspace_tokens.contains(&token) {
            self.on_workspace_call(token, event, cx);
            return;
        }
        if let Some(environment_id) = self.config_requests.get(&token).cloned() {
            if matches!(event, CallEvent::Progress(_)) {
                return;
            }
            self.config_requests.remove(&token);
            if let CallEvent::Done(config) = &event {
                if self
                    .environment(&environment_id, cx)
                    .as_ref()
                    .is_some_and(Self::can_read_config)
                {
                    self.note_scratch_root(&environment_id, config, cx);
                }
                self.set_linked_config(
                    environment_id,
                    SourceControlConfig::from_config(config),
                    cx,
                );
            }
            return;
        }
        let workspace_key = self
            .workspace_files
            .iter()
            .find_map(|(key, read)| (read.pending == Some(token)).then(|| key.clone()));
        if let Some(key) = workspace_key {
            if matches!(event, CallEvent::Progress(_)) {
                return;
            }
            let wanted = self.workspace_roots(cx);
            if !wanted.iter().any(|candidate| candidate == &key) {
                self.workspace_files.remove(&key);
                return;
            }
            if let Some(read) = self.workspace_files.get_mut(&key) {
                Self::settle_project_file(read, &event);
            }
            cx.notify();
            return;
        }
        let current_file = self
            .representative_target(cx)
            .map(|target| (target.environment_id, target.entry.root));
        if let Some(read) = self.project_file.as_mut()
            && read.pending == Some(token)
        {
            if current_file.as_ref() != Some(&(read.environment_id.clone(), read.root.clone())) {
                return;
            }
            Self::settle_project_file(read, &event);
            if !matches!(event, CallEvent::Progress(_)) {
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
        if self.instruction_saves.contains_key(&token) {
            if matches!(event, CallEvent::Progress(_)) {
                return;
            }
            self.finish_instruction_save(token, event, cx);
            return;
        }
        if self.conversation_opens.contains_key(&token) {
            if matches!(event, CallEvent::Progress(_)) {
                return;
            }
            self.finish_conversation(token, event, cx);
            return;
        }
        if let Some(save) = self.saves.remove(&token) {
            if matches!(event, CallEvent::Progress(_)) {
                self.saves.insert(token, save);
                return;
            }
            let follow = self.follow.remove(&token);
            let failed = matches!(event, CallEvent::Failed(_));
            if let Some(config) = save.confirmed.or_else(|| failed.then_some(save.previous)) {
                self.restore_config(&save.environment_id, config);
            }
            if let CallEvent::Failed(message) = event {
                if self.error.is_none() {
                    self.error = Some(format!("{}: {message}", save.failure));
                }
            } else {
                for (call, payload) in follow.into_iter().flatten() {
                    if self.can_write_keys(cx) {
                        self.send_shortcut(&save.environment_id, call, payload);
                    }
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
        let failed = match event {
            CallEvent::Progress(_) => return,
            CallEvent::Failed(message) => Some(message),
            CallEvent::Done(_) => None,
        };
        self.pending.remove(&token);
        let recorded = self.rename_scope.remove(&token);
        let rename = failure == "Failed to rename project";
        let same_scope = recorded.as_ref() == Some(self.scope.read(cx).search());
        if let Some(message) = failed {
            if self.error.is_none() && (!rename || same_scope) {
                self.error = Some(format!("{failure}: {message}"));
            }
            if rename && same_scope && self.name_reset_guard.is_some() {
                self.name_reset_guard = None;
                self.seeded = None;
            }
        }
        cx.notify();
    }

    fn conversation_pending(&self, environment: &str, project_id: &str) -> bool {
        self.conversation_opens
            .values()
            .any(|open| open.environment == environment && open.project_id == project_id)
    }

    fn clear_conversation_error(&mut self) {
        if self
            .error
            .as_ref()
            .is_some_and(|error| error.starts_with(CONVERSATION_FAILURE))
        {
            self.error = None;
        }
    }

    /// `useOpenProjectCoordinator` for one checkout. The request goes to that environment's
    /// connection. A linked checkout never falls back to the attached machine.
    fn open_conversation(&mut self, checkout: &Checkout, cx: &mut Context<Self>) {
        let project_id = checkout.member.id.as_str();
        let environment = checkout.environment.as_str();
        if checkout.member.archived
            || self.conversation_pending(environment, project_id)
            || !self.can_operate(environment, cx)
            || !self
                .config_for(environment)
                .is_some_and(SourceControlConfig::project_coordinator)
            || !self.checkouts(cx).iter().any(|current| {
                current.environment == environment
                    && current.member.id == project_id
                    && !current.member.archived
            })
        {
            return;
        }
        let token = model::next_token();
        let sent = self.sender_for(environment).is_some_and(|sender| {
            sender
                .try_send(Action::Call {
                    token,
                    call: Call::OpenProjectCoordinator,
                    payload: json!({ "projectId": project_id }),
                })
                .is_ok()
        });
        if !sent {
            self.error = Some(conversation_failure("could not send the request"));
            cx.notify();
            return;
        }
        self.clear_conversation_error();
        self.conversation_opens.insert(
            token,
            ConversationOpen {
                environment: environment.to_owned(),
                project_id: project_id.to_owned(),
            },
        );
        cx.notify();
    }

    fn finish_conversation(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some(open) = self.conversation_opens.remove(&token) else {
            return;
        };
        if !self.can_operate(&open.environment, cx)
            || !self.checkouts(cx).iter().any(|checkout| {
                checkout.environment == open.environment
                    && checkout.member.id == open.project_id
                    && !checkout.member.archived
            })
        {
            cx.notify();
            return;
        }
        match event {
            CallEvent::Progress(_) => {
                self.conversation_opens.insert(token, open);
            }
            CallEvent::Failed(message) => {
                self.error = Some(conversation_failure(&message));
                cx.notify();
            }
            CallEvent::Done(value) => {
                let Some(thread_id) = value
                    .get("threadId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                else {
                    self.error = Some(conversation_failure("the server did not return a thread"));
                    cx.notify();
                    return;
                };
                self.clear_conversation_error();
                cx.emit(ProjectsEvent::OpenConversation {
                    environment: open.environment,
                    thread_id,
                });
                cx.notify();
            }
        }
    }

    fn note_scratch_root(&mut self, environment_id: &str, config: &Value, cx: &mut Context<Self>) {
        let root = config
            .get("scratchWorkspaceRoot")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|root| !root.is_empty());
        if self.scratch_roots.get(environment_id).map(String::as_str) == root {
            return;
        }
        match root {
            Some(root) => {
                self.scratch_roots
                    .insert(environment_id.to_owned(), root.to_owned());
            }
            None => {
                self.scratch_roots.remove(environment_id);
            }
        }
        cx.notify();
    }

    fn scratch_root(&self, environment: &str) -> Option<&str> {
        if environment == "primary" {
            self.chips
                .catalog()
                .and_then(crate::providers::Catalog::scratch_workspace_root)
        } else {
            self.scratch_roots.get(environment).map(String::as_str)
        }
    }

    fn checkout_is_scratch(&self, checkout: &Checkout) -> bool {
        crate::projects::is_scratch_project(
            &checkout.member.title,
            &checkout.member.root,
            self.scratch_root(&checkout.environment),
        )
    }

    /// `canResetScratchTitle` for the checkouts the current scope actually owns.
    fn can_reset_scratch_title(&self, cx: &App) -> bool {
        let checkouts = self.checkouts(cx);
        !checkouts.is_empty()
            && checkouts
                .iter()
                .all(|checkout| self.checkout_is_scratch(checkout))
            && checkouts
                .iter()
                .any(|checkout| checkout.member.title != SCRATCH_TITLE)
    }

    fn restore_config(&mut self, environment_id: &str, previous: SourceControlConfig) {
        if environment_id == "primary" {
            self.config = previous;
        } else {
            self.configs.insert(environment_id.to_owned(), previous);
        }
    }

    fn instruction_key(environment_id: &str, project_id: &str) -> (String, String) {
        (environment_id.to_owned(), project_id.to_owned())
    }

    fn instruction_pending(&self, environment_id: &str, project_id: &str) -> bool {
        self.instruction_saves
            .values()
            .any(|save| save.environment_id == environment_id && save.project_id == project_id)
    }

    fn instruction_pending_for(&self, environment_id: &str) -> bool {
        self.instruction_saves
            .values()
            .any(|save| save.environment_id == environment_id)
    }

    fn saved_instructions(&self, environment_id: &str, project_id: &str) -> String {
        self.config_for(environment_id)
            .map(|config| config.project_instructions(project_id))
            .unwrap_or_default()
    }

    fn prepare_instruction_input(
        &mut self,
        environment_id: &str,
        project_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let key = Self::instruction_key(environment_id, project_id);
        if let Some(input) = self.instruction_inputs.get(&key) {
            return input.clone();
        }
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 3));
        let watched = key.clone();
        self._subscriptions.push(cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, window, cx| {
                this.on_instruction_input(&watched, &input, event, window, cx);
            },
        ));
        self.instruction_inputs.insert(key, input.clone());
        input
    }

    fn on_instruction_input(
        &mut self,
        key: &(String, String),
        input: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.instruction_syncing || !matches!(event, InputEvent::Change) {
            return;
        }
        if self.instruction_pending(&key.0, &key.1) || !self.can_write_settings(&key.0, cx) {
            return;
        }
        let mut text = input.read(cx).value().to_string();
        let clamped = model::clamp_project_instructions(&text);
        if clamped != text {
            text = clamped;
            self.instruction_syncing = true;
            input.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
            self.instruction_syncing = false;
        }
        let saved = self.saved_instructions(&key.0, &key.1);
        let changed = if text == saved {
            self.instruction_drafts.remove(key).is_some()
        } else {
            self.instruction_drafts.insert(key.clone(), text.clone()) != Some(text)
        };
        if changed {
            cx.notify();
        }
    }

    /// Keeps a focused edit, including one made without an input event, and enforces the length cap.
    fn capture_instruction_edit(
        &mut self,
        environment_id: &str,
        project_id: &str,
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.instruction_pending(environment_id, project_id)
            || !self.can_write_settings(environment_id, cx)
            || !input.read(cx).focus_handle(cx).is_focused(window)
        {
            return;
        }
        let mut text = input.read(cx).value().to_string();
        let clamped = model::clamp_project_instructions(&text);
        if clamped != text {
            text = clamped;
            self.instruction_syncing = true;
            input.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
            self.instruction_syncing = false;
        }
        let key = Self::instruction_key(environment_id, project_id);
        if self
            .instruction_shown
            .get(&key)
            .is_some_and(|shown| shown == &text)
        {
            return;
        }
        self.instruction_shown.insert(key.clone(), text.clone());
        let saved = self.saved_instructions(environment_id, project_id);
        if text == saved {
            self.instruction_drafts.remove(&key);
        } else {
            self.instruction_drafts.insert(key, text);
        }
    }

    fn sync_instruction_input(
        &mut self,
        environment_id: &str,
        project_id: &str,
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = Self::instruction_key(environment_id, project_id);
        if self.instruction_pending(environment_id, project_id)
            || self.instruction_drafts.contains_key(&key)
        {
            return;
        }
        let saved = self.saved_instructions(environment_id, project_id);
        if input.read(cx).value().as_ref() == saved {
            self.instruction_shown.insert(key, saved);
            return;
        }
        self.instruction_syncing = true;
        input.update(cx, |state, cx| state.set_value(saved.clone(), window, cx));
        self.instruction_syncing = false;
        self.instruction_shown.insert(key, saved);
    }

    fn save_instructions(
        &mut self,
        environment_id: String,
        project_id: String,
        cx: &mut Context<Self>,
    ) {
        let key = Self::instruction_key(&environment_id, &project_id);
        if self.instruction_pending(&environment_id, &project_id)
            || !self.can_write_settings(&environment_id, cx)
            || !self
                .config_for(&environment_id)
                .is_some_and(SourceControlConfig::project_coordinator)
            || !self.checkouts(cx).iter().any(|checkout| {
                checkout.environment == environment_id && checkout.member.id == project_id
            })
        {
            return;
        }
        let Some(input) = self.instruction_inputs.get(&key).cloned() else {
            return;
        };
        let value = model::clamp_project_instructions(&input.read(cx).value());
        let saved = self.saved_instructions(&environment_id, &project_id);
        let written = match model::project_instructions_to_store(&value) {
            Ok(written) => written,
            Err(message) => {
                self.error = Some(format!("Could not save settings: {message}"));
                cx.notify();
                return;
            }
        };
        if written.as_deref().unwrap_or("") == saved {
            return;
        }
        let token = model::next_token();
        let sent = self.sender_for(&environment_id).is_some_and(|sender| {
            sender
                .try_send(Action::Call {
                    token,
                    call: Call::UpdateSettings,
                    payload: model::project_instructions_patch(&project_id, written.as_deref()),
                })
                .is_ok()
        });
        if !sent {
            self.error = Some("Could not save settings: could not send the request".to_owned());
            cx.notify();
            return;
        }
        if self
            .error
            .as_ref()
            .is_some_and(|error| error.starts_with("Could not save settings"))
        {
            self.error = None;
        }
        self.instruction_drafts.insert(key, value);
        self.instruction_saves.insert(
            token,
            InstructionSave {
                environment_id,
                project_id,
                written,
                confirmed: None,
            },
        );
        cx.notify();
    }

    fn apply_project_instructions(
        &mut self,
        environment_id: &str,
        project_id: &str,
        instructions: Option<&str>,
    ) {
        if let Some(config) = self.config_for_mut(environment_id) {
            config.set_project_instructions(project_id, instructions);
        }
    }

    fn overlay_committed_instructions(
        &self,
        environment_id: &str,
        config: &mut SourceControlConfig,
    ) {
        for ((env, project), written) in &self.instruction_committed {
            if env == environment_id {
                config.set_project_instructions(project, written.as_deref());
            }
        }
    }

    fn finish_instruction_save(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some(save) = self.instruction_saves.remove(&token) else {
            return;
        };
        let error = match &event {
            CallEvent::Failed(message) => Some(message.as_str()),
            CallEvent::Done(settings) => {
                let confirmed = settings["projectSettingsOverrides"]
                    .as_object()
                    .is_some_and(|overrides| {
                        overrides
                            .get(&save.project_id)
                            .and_then(|entry| entry["projectInstructions"].as_str())
                            == save.written.as_deref()
                    });
                (!confirmed).then_some("The environment did not confirm the new instructions")
            }
            CallEvent::Progress(_) => {
                self.instruction_saves.insert(token, save);
                return;
            }
        };
        if let Some(message) = error {
            if self.error.is_none() {
                self.error = Some(format!("Could not save settings: {message}"));
            }
        } else {
            let key = Self::instruction_key(&save.environment_id, &save.project_id);
            self.instruction_drafts.remove(&key);
            self.instruction_committed.insert(key, save.written.clone());
            self.apply_project_instructions(
                &save.environment_id,
                &save.project_id,
                save.written.as_deref(),
            );
        }
        let environment_id = save.environment_id.clone();
        if self.instruction_pending_for(&environment_id) {
            if let Some(confirmed) = save.confirmed.clone() {
                for other in self.instruction_saves.values_mut() {
                    if other.environment_id == environment_id {
                        other.confirmed = Some(confirmed.clone());
                    }
                }
            }
            cx.notify();
            return;
        }
        if self.saves.is_empty()
            && let Some(mut confirmed) = save.confirmed
        {
            self.overlay_committed_instructions(&environment_id, &mut confirmed);
            self.restore_config(&environment_id, confirmed);
        }
        if error.is_none()
            && self
                .error
                .as_ref()
                .is_some_and(|error| error.starts_with("Could not save settings"))
        {
            self.error = None;
        }
        self.instruction_committed
            .retain(|(env, _), _| env != &environment_id);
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
        let Some(checkout) = removal.queue.pop_front() else {
            let deselect = removal.deselect_scope.as_ref() == Some(self.scope.read(cx).search());
            self.removal = None;
            if deselect {
                self.scope
                    .update(cx, |bar, cx| bar.select_project("all", cx));
            }
            return;
        };
        let member = checkout.member;
        let payload = model::delete_payload(&member.id, command_id());
        let failure = format!("Failed to remove \"{}\"", member.title);
        if !self.can_operate(&checkout.environment, cx) {
            self.removal = None;
            self.error = Some(format!(
                "{failure}: this connection cannot change the checkout"
            ));
            return;
        }
        match self.send_to(&checkout.environment, &member.id, payload, &failure) {
            Some(token) => {
                if let Some(removal) = self.removal.as_mut() {
                    removal.current = Some((token, member.title));
                }
            }
            None => self.removal = None,
        }
    }

    /// An edit after the reset leaves the field, so the next blur can commit it.
    /// Putting the reset title into the field does not count: `set_value` emits nothing.
    fn release_name_reset_on_edit(&mut self, cx: &App) {
        if self.name_reset_guard.is_some() && self.name.read(cx).value().trim() != SCRATCH_TITLE {
            self.name_reset_guard = None;
        }
    }

    fn hold_name_blur(&mut self, cx: &App) {
        if self.can_edit_name(cx) && self.can_reset_scratch_title(cx) {
            self.name_blur_hold = Some(self.scope.read(cx).search().clone());
        }
    }

    fn can_edit_name(&self, cx: &App) -> bool {
        let scope = self.scope.read(cx).search();
        !self.rename_scope.values().any(|pending| pending == scope) && self.can_edit_group(cx)
    }

    fn commit_name(&mut self, cx: &mut Context<Self>) {
        let scope = self.scope.read(cx).search().clone();
        if self.name_blur_hold.as_ref() == Some(&scope) {
            self.name_blur_hold = None;
            return;
        }
        if self.name_reset_guard.as_ref() == Some(&scope) {
            return;
        }
        let Some(seed) = self.seeded.clone() else {
            return;
        };
        if seed.scope != scope {
            return;
        }
        let Some(entry) = self.selected(cx) else {
            return;
        };
        if entry.key != seed.key {
            return;
        }
        let checkouts = self.checkouts(cx);
        let members: Vec<Member> = checkouts
            .iter()
            .map(|checkout| checkout.member.clone())
            .collect();
        let value = self.name.read(cx).value().to_string();
        match model::title_to_write(&members, &value) {
            Err(message) => {
                self.error = Some(message.to_owned());
                cx.notify();
            }
            Ok(None) => {}
            Ok(Some(title)) => self.write_title(&checkouts, &title, &scope, cx),
        }
    }

    /// One `project.update` per scoped checkout, on that checkout's own connection and id.
    fn write_title(
        &mut self,
        checkouts: &[Checkout],
        title: &str,
        scope: &ScopeSearch,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_name(cx) {
            return;
        }
        self.error = None;
        for checkout in checkouts {
            let payload =
                model::update_payload(&checkout.member.id, command_id(), json!({ "title": title }));
            if let Some(token) = self.send_to(
                &checkout.environment,
                &checkout.member.id,
                payload,
                "Failed to rename project",
            ) {
                self.pending.insert(token, "Failed to rename project");
                self.rename_scope.insert(token, scope.clone());
            }
        }
        cx.notify();
    }

    fn reset_scratch_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.name_blur_hold = None;
        if !self.can_edit_name(cx) || !self.can_reset_scratch_title(cx) {
            return;
        }
        let Some(entry) = self.selected(cx).cloned() else {
            return;
        };
        let scope = self.scope.read(cx).search().clone();
        let checkouts = self.checkouts(cx);
        self.name_reset_guard = Some(scope.clone());
        self.name.update(cx, |state, cx| {
            state.set_value(SCRATCH_TITLE.to_owned(), window, cx);
        });
        self.seeded = Some(NameSeed {
            scope: scope.clone(),
            key: entry.key,
            title: SCRATCH_TITLE.to_owned(),
        });
        let pending = self.pending.len();
        self.write_title(&checkouts, SCRATCH_TITLE, &scope, cx);
        if self.pending.len() == pending {
            self.name_reset_guard = None;
            self.seeded = None;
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
        let Some(checkouts) = self.confirm.take() else {
            return;
        };
        let scoped = self.checkouts(cx);
        if self.removal.is_some()
            || !checkouts.iter().all(|target| {
                self.can_operate(&target.environment, cx)
                    && scoped.iter().any(|checkout| {
                        checkout.environment == target.environment
                            && checkout.member.id == target.member.id
                            && checkout.member.root == target.member.root
                    })
            })
        {
            cx.notify();
            return;
        }
        let deselect_scope = (checkouts.len() == scoped.len() && !self.has_other_checkouts(cx))
            .then(|| self.scope.read(cx).search().clone());
        self.error = None;
        self.removal = Some(Removal {
            deselect_scope,
            queue: checkouts.into(),
            current: None,
        });
        self.next_removal(cx);
        cx.notify();
    }

    fn seed_name(&mut self, entry: &ProjectEntry, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.scope.read(cx).search().clone();
        if self
            .name_reset_guard
            .as_ref()
            .is_some_and(|guard| guard != &scope)
        {
            self.name_reset_guard = None;
        }
        if self.name_reset_guard.is_some() && entry.title == SCRATCH_TITLE {
            self.name_reset_guard = None;
        }
        // Keep the reset title on screen until this scope's group arrives with it.
        if self.name_reset_guard.is_some() {
            self.seeded = Some(NameSeed {
                scope,
                key: entry.key.clone(),
                title: SCRATCH_TITLE.to_owned(),
            });
            return;
        }
        let seed = NameSeed {
            scope,
            key: entry.key.clone(),
            title: entry.title.clone(),
        };
        if self.seeded.as_ref() == Some(&seed) {
            return;
        }
        let editing = self.name.read(cx).focus_handle(cx).is_focused(window);
        if editing
            && self
                .seeded
                .as_ref()
                .is_some_and(|seeded| seeded.key == seed.key && seeded.scope == seed.scope)
        {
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
            parts.push(crate::localization::settings_text("Archived"));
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
            .debug_selector(|| format!("settings-project-row-{index}"))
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

    fn callout(text: impl IntoElement, cx: &App) -> AnyElement {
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
        let wide = self.wide;
        let members = entry.members.clone();
        let single = (members.len() == 1).then(|| members[0].clone());
        let organize = editable && self.can_organize;
        let pinned = members.iter().any(|m| m.pinned);
        let archived = !members.is_empty() && members.iter().all(|m| m.archived);
        let view = cx.entity();

        let name_editable = self.can_edit_name(cx);
        let name_field = div().w(px(256.)).child(sm_field(
            &self.name,
            false,
            false,
            !name_editable,
            window,
            cx,
        ));
        let name_reset = (name_editable
            && self.name_reset_guard.is_none()
            && self.can_reset_scratch_title(cx))
        .then(|| {
            let view = view.clone();
            div()
                .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.button == MouseButton::Left {
                        this.hold_name_blur(cx);
                    }
                }))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, _| {
                        this.name_blur_hold = None;
                    }),
                )
                .child(reset_button_labeled(
                    "project-name-reset",
                    "Reset project name to default",
                    move |event, window, cx| {
                        if !event.standard_click() {
                            return;
                        }
                        view.update(cx, |this, cx| this.reset_scratch_title(window, cx));
                    },
                    window,
                    cx,
                ))
                .into_any_element()
        });
        let mut rows = Vec::new();
        if let Some(text) = self.permission_note(cx) {
            rows.push(
                div()
                    .px_4()
                    .py_2()
                    .child(note(tr(text), cx))
                    .debug_selector(|| "project-permission-note".to_owned())
                    .into_any_element(),
            );
        }
        rows.push(
            row(
                tr("Name"),
                tr("The shared name for this project group in the sidebar and thread lists."),
                name_reset,
                name_field.into_any_element(),
                wide,
                cx,
            )
            .into_any_element(),
        );

        if let Some(member) = single.clone() {
            let change = button("project-location-change", Variant::Outline, editable, cx)
                .child(crate::localization::settings_text("Change…"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_location(member.clone(), window, cx)
                }));
            rows.push(
                row(
                    tr("Location"),
                    div().child(entry.root.clone()),
                    None,
                    change.into_any_element(),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
        }

        let icon_editable = self.can_edit_group(cx) && !self.icon_saving();
        let icon_custom = self
            .checkouts(cx)
            .iter()
            .any(|checkout| !model::has_default_icon(&checkout.member));
        let icon_reset = (icon_editable && icon_custom).then(|| {
            let view = view.clone();
            reset_button_labeled(
                "project-icon-reset",
                "Reset project icon to default",
                move |_, _, cx| {
                    view.update(cx, |this, cx| this.reset_project_icon(cx));
                },
                window,
                cx,
            )
        });
        let icon_description = members.first().map_or_else(
            || tr("Automatic"),
            |member| tr(&model::icon_description(member)),
        );
        let choose = button("project-icon-choose", Variant::Outline, icon_editable, cx)
            .debug_selector(|| "project-icon-choose".to_owned())
            .occlude()
            .child(tr("Choose icon"))
            .when(icon_editable, |button| {
                button
                    .on_click(cx.listener(|this, _, window, cx| this.open_icon_picker(window, cx)))
            });
        let choose_file = button("project-file-choose", Variant::Outline, icon_editable, cx)
            .debug_selector(|| "project-file-choose".to_owned())
            .child(tr("Choose file"))
            .when(icon_editable, |button| {
                button
                    .on_click(cx.listener(|this, _, window, cx| this.open_file_picker(window, cx)))
            });
        let icon_controls = h_flex()
            .gap_2()
            .items_center()
            .child(project_icon(&entry.icon, 24., cx))
            .child(choose)
            .child(choose_file);
        rows.push(
            row(
                tr("Project icon"),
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
                    tr("Pin"),
                    tr("Pinned projects come first in project pickers."),
                    None,
                    switch("project-pin", pinned, toggle, window, cx),
                    wide,
                    cx,
                )
                .into_any_element(),
            );
            let members_for_archive = members.clone();
            let archive = button("project-archive", Variant::Outline, true, cx)
                .child(if archived {
                    tr("Unarchive")
                } else {
                    crate::localization::key_or_text("1e8868890c6605c5", "Archive")
                })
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
                    tr("Archive"),
                    if archived {
                        tr("Hidden from project pickers. Threads and files are kept.")
                    } else {
                        tr("Hides the project from project pickers. Threads and files are kept.")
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
        if let Some(welcome) = self.welcome_row(window, cx) {
            page = page.child(welcome);
        }
        page = page.child(Self::callout(tr(INFO), cx));
        if let Some(error) = self.error.clone() {
            page = page.child(
                div()
                    .px_4()
                    .debug_selector(|| "project-settings-error".to_owned())
                    .child(problem(error, cx)),
            );
        }
        page = page.child(group(rows, cx));

        page = page.child(self.new_threads(window, cx));
        page = page.child(self.actions_section(&entry, window, cx));
        if let Some(section) = self.repositories_section(cx) {
            page = page.child(section);
        }
        if let Some(section) = self.worktree_layout_section(cx) {
            page = page.child(section);
        }
        page = page.child(self.checkouts_section(window, cx));

        let danger_checkouts = self.checkouts(cx);
        if !danger_checkouts.is_empty() {
            let danger = model::danger(self.has_other_checkouts(cx), danger_checkouts.len());
            let enabled = self.can_edit_group(cx) && self.removal.is_none();
            let focus = tab_stop(&ElementId::from("project-remove"), window, cx);
            let remove = button("project-remove", Variant::DestructiveOutline, enabled, cx)
                .debug_selector(|| "project-remove".to_owned())
                .when(enabled, |button| button.track_focus(&focus))
                .child(Icon::new(Icons::Trash).size(px(14.)))
                .child(tr(danger.button))
                .when(enabled, |button| {
                    button
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_scoped_removal(cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                this.confirm_scoped_removal(cx);
                            }
                        }))
                });
            page = page.child(section(
                tr("Danger"),
                group(
                    vec![
                        row(
                            tr(danger.title),
                            danger.description.clone(),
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

    fn confirm_scoped_removal(&mut self, cx: &mut Context<Self>) {
        if self.removal.is_none() && self.can_edit_group(cx) {
            self.confirm = Some(self.checkouts(cx));
            cx.notify();
        }
    }

    fn confirm_view(
        &self,
        view: Entity<Self>,
        entry: &ProjectEntry,
        targets: &[Checkout],
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let members: Vec<Member> = targets
            .iter()
            .map(|checkout| checkout.member.clone())
            .collect();
        let threads = self
            .thread_projects
            .iter()
            .filter(|id| {
                targets
                    .iter()
                    .any(|checkout| checkout.environment == "primary" && &checkout.member.id == *id)
            })
            .count();
        let environment = (targets.len() == 1).then(|| targets[0].label.as_str());
        let message = model::confirmation(
            &members,
            self.checkouts(cx).len(),
            self.has_other_checkouts(cx),
            &entry.title,
            environment,
            threads,
        );
        let (go, dismiss) = (view.clone(), view);
        confirm_dialog(
            ConfirmSpec::from_message("project-remove", &message)
                .confirm_enabled(
                    targets
                        .iter()
                        .all(|target| self.can_operate(&target.environment, cx)),
                )
                .destructive(),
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
        if let Some(view) = self.icon_picker_view(window, cx) {
            return Some(view);
        }
        if let Some(view) = self.file_picker_view(window, cx) {
            return Some(view);
        }
        if let Some(view) = self.folder_dialog_view(window, cx) {
            return Some(view);
        }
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

    fn unavailable(&self, message: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let recovery = self.scope.read(cx).search().machine.is_some().then(|| {
            xs_button("project-show-all-environments", Variant::Outline, true, cx)
                .child(Icon::new(Icons::Layers).size(px(14.)))
                .child(tr("Show all environments"))
                .debug_selector(|| "project-show-all-environments".to_owned())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.scope
                        .update(cx, |scope, cx| scope.show_all_environments(cx));
                }))
        });
        v_flex()
            .items_start()
            .gap_3()
            .px_4()
            .child(note(message, cx))
            .children(recovery)
            .into_any_element()
    }
}

impl Render for ProjectsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for (input, label) in [
            (&self.name, "Project name"),
            (&self.file_query, "Search image files…"),
            (&self.icon_search, "Search all Lucide icons"),
            (&self.icon_custom_emoji, "Paste an emoji"),
        ] {
            sync_placeholder(input, label, window, cx);
        }
        let scope = self.scope.read(cx);
        if let Scope::Unavailable(message) = resolve(scope.search(), scope.data()) {
            self.project_file = None;
            self.workspace_files.clear();
            return self.unavailable(message, cx);
        }
        if scope.search().project.is_none() {
            self.project_file = None;
            self.workspace_files.clear();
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
            let actions = self.scope_actions_section(window, cx);
            let notice = v_flex()
                .gap_3()
                .child(
                    div()
                        .px_4()
                        .text_size(px(14.))
                        .text_color(theme.muted_foreground)
                        .debug_selector(|| "project-scope-notice".to_owned())
                        .child(tr(CHOOSE)),
                )
                .child(body);
            let mut column = v_flex().gap_6().child(actions);
            if let Some(welcome) = self.welcome_row(window, cx) {
                column = column.child(welcome);
            }
            column = column.child(notice);
            return column.into_any_element();
        }
        let Some(entry) = self.selected(cx).cloned() else {
            self.project_file = None;
            self.workspace_files.clear();
            return div()
                .px_4()
                .child(note(tr("This project is no longer available."), cx))
                .into_any_element();
        };
        self.read_project_file(&entry, cx);
        self.sync_workspace_files(cx);
        self.sync_workspace_reads(cx);
        let editable = self.can_edit_group(cx)
            && self
                .selected_primary(cx)
                .is_some_and(|entry| !entry.members.is_empty());
        self.detail(entry, editable, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{self, environment, expect_call};
    use super::*;
    use crate::permissions::{PermissionState, SessionGrants};
    use crate::projects::{Member, ProjectEntry, ProjectIcon, TrackedFolder, build_entries};
    use crate::providers::Catalog;
    use crate::settings_labs::{Environment, ScopeData, ScopeSearch, scope_data};
    use gpui::Entity;
    use serde_json::json;
    use std::collections::HashMap;

    struct Host(Entity<ProjectsPanel>);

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

    const TARGET_ID: &str = "p-target";
    const OTHER_ID: &str = "p-other";
    const LINKED_TARGET_ID: &str = "p-linked-target";
    const LINKED_OTHER_ID: &str = "p-linked-other";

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

    fn linked_entry() -> ProjectEntry {
        ProjectEntry {
            key: "repo".to_owned(),
            id: LINKED_TARGET_ID.to_owned(),
            member_ids: vec![LINKED_TARGET_ID.to_owned(), LINKED_OTHER_ID.to_owned()],
            title: "Repo".to_owned(),
            icon: ProjectIcon::for_title("Repo"),
            pinned: false,
            scratch: false,
            root: "/srv/repo".to_owned(),
            logical_key: Some("repo".to_owned()),
            remote: Vec::new(),
            repository: None,
            members: vec![
                member(LINKED_TARGET_ID, "/srv/repo"),
                member(LINKED_OTHER_ID, "/srv/other"),
            ],
            archived: false,
        }
    }

    fn linked_config_json() -> serde_json::Value {
        json!({
            "defaultProjectScripts": [],
            "projectSettingsOverrides": {
                "p-linked-target": {
                    "defaultProjectScripts": [{
                        "id": "linked-build",
                        "name": "Linked Build",
                        "command": "make linked",
                        "icon": "build",
                        "runOnSettle": false
                    }]
                },
                "p-linked-other": {
                    "defaultProjectScripts": [{
                        "id": "linked-lint",
                        "name": "Linked Lint",
                        "command": "lint linked",
                        "icon": "lint",
                        "runOnSettle": true
                    }]
                }
            }
        })
    }

    #[cfg(feature = "headless-screenshots")]
    fn screenshot_linked_config_json() -> serde_json::Value {
        json!({
            "defaultProjectScripts": [],
            "projectSettingsOverrides": {
                "p-linked-target": {
                    "defaultProjectScripts": [{
                        "id": "linked-build",
                        "name": "Linked Build",
                        "command": "make linked",
                        "icon": "build"
                    }]
                },
                "p-linked-other": {
                    "defaultProjectScripts": [{
                        "id": "linked-build",
                        "name": "Linked Build",
                        "command": "make linked",
                        "icon": "build",
                        "runOnSettle": false
                    }]
                }
            }
        })
    }

    fn grants(permissions: &[&str]) -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            permissions
                .iter()
                .map(|permission| (*permission).to_owned())
                .collect(),
        ))
    }

    fn linked_panel(
        cx: &mut gpui::TestAppContext,
        environment_id: &str,
        project_key: &str,
        permission: PermissionState,
        connected: bool,
    ) -> (
        Entity<ProjectsPanel>,
        async_channel::Receiver<Action>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, primary_calls) = async_channel::unbounded();
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(environment_id, Some(linked_actions));
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| ScopeBar::new(window, cx));
            Host(cx.new(|cx| ProjectsPanel::new(actions.clone(), scope, window, cx)))
        });
        let panel = cx.update(|_, cx| host.read(cx).0.clone());
        cx.update(|_, cx| {
            configure_linked_panel(
                &panel,
                cx,
                environment_id,
                project_key,
                permission,
                connected,
            );
        });
        (panel, primary_calls, linked_calls, cx)
    }

    fn configure_linked_panel(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::App,
        environment_id: &str,
        project_key: &str,
        permission: PermissionState,
        connected: bool,
    ) {
        let primary = entry();
        let mut linked = linked_entry();
        linked.logical_key = Some(project_key.to_owned());
        panel.update(cx, |panel, cx| {
            panel.set_data(
                ProjectsData {
                    live: vec![primary.clone()],
                    archived: Vec::new(),
                    can_organize: true,
                    environment: "Primary".to_owned(),
                    environment_id: "primary".to_owned(),
                    machine: MachineKind::Desktop,
                    thread_projects: Vec::new(),
                    config: config(),
                    catalog: None,
                    keybindings: Keybindings::default(),
                    environment_projects: HashMap::from([
                        ("primary".to_owned(), vec![primary.clone()]),
                        (environment_id.to_owned(), vec![linked.clone()]),
                    ]),
                },
                cx,
            );
        });
        let scope = panel.read(cx).scope.clone();
        scope.update(cx, |scope, cx| {
            scope.set_data(
                ScopeData {
                    ready: true,
                    environments: vec![
                        environment(
                            "primary",
                            "Primary",
                            PermissionState::granted(
                                crate::permissions::ScopeRequirement::SettingsWrite,
                            ),
                        ),
                        Environment {
                            machine: MachineKind::Laptop,
                            connected,
                            writable: false,
                            ..environment(environment_id, "Linked", permission)
                        },
                    ],
                    projects: vec![crate::settings_labs::Project {
                        key: project_key.to_owned(),
                        name: "Repo".to_owned(),
                        root: "/work/target".to_owned(),
                        icon: ProjectIcon::for_title("Repo"),
                        archived: false,
                        environments: if project_key == "repo" {
                            vec!["primary".to_owned(), environment_id.to_owned()]
                        } else {
                            vec![environment_id.to_owned()]
                        },
                    }],
                },
                cx,
            );
            scope.set_search_for_test(
                ScopeSearch {
                    project: Some(project_key.to_owned()),
                    machine: Some(environment_id.to_owned()),
                },
                cx,
            );
        });
    }

    fn answer(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        value: Value,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(value), cx);
            });
        });
    }

    pub(super) fn panel(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<ProjectsPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| ScopeBar::new(window, cx));
            Host(cx.new(|cx| ProjectsPanel::new(actions.clone(), scope, window, cx)))
        });
        let panel = cx.update(|_, cx| host.read(cx).0.clone());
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
                        environment_projects: HashMap::from([(
                            "primary".to_owned(),
                            vec![entry.clone()],
                        )]),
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
                            display_url: "http://127.0.0.1:3773".to_owned(),
                            ..environment(
                                "primary",
                                "Primary",
                                PermissionState::granted(
                                    crate::permissions::ScopeRequirement::SettingsWrite,
                                ),
                            )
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
        draw(&mut cx);
        (panel, calls, cx)
    }

    pub(super) fn draw(cx: &mut gpui::VisualTestContext) {
        test_support::draw(cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked_with_frame();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        test_support::click(cx, selector);
    }

    #[gpui::test]
    fn unavailable_environment_can_be_cleared_without_deselecting_the_project(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx);
        let (_, initial) = expect_call(&calls, Call::ReadFile);
        assert_eq!(initial["cwd"], "/work/target");
        let (_, sibling) = expect_call(&calls, Call::ReadFile);
        assert_eq!(sibling["cwd"], "/work/other");
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_search_for_test(
                    ScopeSearch {
                        project: Some("repo".to_owned()),
                        machine: Some("removed-environment".to_owned()),
                    },
                    cx,
                );
            });
        });
        draw(cx);
        assert!(calls.try_recv().is_err());

        click(cx, "project-show-all-environments");

        cx.update(|_, cx| {
            let search = scope.read(cx).search();
            assert_eq!(search.project.as_deref(), Some("repo"));
            assert!(search.machine.is_none());
        });
        assert!(cx.debug_bounds("project-show-all-environments").is_none());
        let (_, payload) = expect_call(&calls, Call::ReadFile);
        assert_eq!(payload["cwd"], "/work/target");
    }

    #[gpui::test]
    fn import_menu_reads_the_representative_checkout_and_saves_each_checkout(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx);
        let entry = entry();
        assert!(cx.update(|_, cx| panel.read(cx).actions_mixed(&entry, cx)));
        assert!(cx.debug_bounds("project-actions-mixed").is_some());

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
        let (_, sibling) = expect_call(&calls, Call::ReadFile);
        assert_eq!(sibling["cwd"], "/work/other");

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

    fn linked_import_flow(
        panel: &Entity<ProjectsPanel>,
        primary_calls: &async_channel::Receiver<Action>,
        linked_calls: &async_channel::Receiver<Action>,
        cx: &mut gpui::VisualTestContext,
        linked_config: serde_json::Value,
        other_first_id: &str,
        other_run_on_settle: Option<bool>,
        mut capture: impl FnMut(&str),
    ) {
        draw(cx);
        let (config_token, payload) = expect_call(linked_calls, Call::GetConfig);
        assert_eq!(payload, json!({}));
        answer(panel, cx, config_token, json!({"settings": linked_config}));
        draw(cx);

        let (read_token, payload) = expect_call(linked_calls, Call::ReadFile);
        assert_eq!(
            payload,
            json!({"cwd": "/srv/repo", "relativePath": "t3.json", "allowMissing": true})
        );
        let (_, sibling) = expect_call(linked_calls, Call::ReadFile);
        assert_eq!(sibling["cwd"], "/srv/other");
        answer(
            panel,
            cx,
            read_token,
            json!({"exists": true, "contents": r#"{
                "scripts": [{"name": "Deploy", "command": "deploy", "icon": "debug", "closeOnSuccess": true}]
            }"#}),
        );
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).can_import_scripts(cx)));
        click(cx, "project-action-import");
        assert!(cx.debug_bounds("project-action-import-item-0").is_some());
        capture("projects-import-menu-open");

        click(cx, "project-action-import-item-0");

        let (save_token, payload) = expect_call(linked_calls, Call::UpdateSettings);
        assert!(primary_calls.try_recv().is_err(), "no primary write");
        let overrides = payload["patch"]["projectSettingsOverrides"]
            .as_object()
            .expect("project overrides");
        let target = overrides[LINKED_TARGET_ID]["defaultProjectScripts"]
            .as_array()
            .expect("target scripts");
        let other = overrides[LINKED_OTHER_ID]["defaultProjectScripts"]
            .as_array()
            .expect("other scripts");
        assert_eq!(target.len(), 2);
        assert_eq!(target[0]["id"], "linked-build");
        assert_eq!(target[1]["id"], "deploy");
        assert_eq!(target[1]["icon"], "debug");
        assert_eq!(target[1]["closeOnSuccess"], true);
        assert_eq!(other.len(), 2);
        assert_eq!(other[0]["id"], other_first_id);
        assert_eq!(
            other[0].get("runOnSettle").and_then(Value::as_bool),
            other_run_on_settle
        );
        assert_eq!(other[1], target[1]);

        answer(panel, cx, save_token, json!({}));
        draw(cx);
        capture("projects-import-after-import");
    }

    #[gpui::test]
    fn linked_import_reads_the_linked_root_and_writes_only_the_linked_overrides(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment_id = "linked-import";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "linked-only",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        linked_import_flow(
            &panel,
            &primary_calls,
            &linked_calls,
            cx,
            linked_config_json(),
            "linked-lint",
            Some(true),
            |_| {},
        );
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[cfg(feature = "headless-screenshots")]
    #[test]
    fn linked_import_captures_menu_and_saved_action() {
        use gpui::AppContext as _;

        let Some(output_dir) = crate::headless_screenshots::output_dir() else {
            return;
        };
        let environment_id = "linked-screenshot";
        let (actions, primary_calls) = async_channel::unbounded();
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(environment_id, Some(linked_actions));

        let panel = Rc::new(std::cell::RefCell::new(None));
        let panel_in_window = panel.clone();
        let mut harness = crate::headless_screenshots::HeadlessHarness::new(
            output_dir,
            gpui::size(gpui::px(1200.), gpui::px(900.)),
            move |window, cx| {
                let scope = cx.new(|cx| ScopeBar::new(window, cx));
                let view = cx.new(|cx| ProjectsPanel::new(actions.clone(), scope, window, cx));
                configure_linked_panel(
                    &view,
                    cx,
                    environment_id,
                    "linked-only",
                    grants(&["orchestration:read", "settings:write"]),
                    true,
                );
                *panel_in_window.borrow_mut() = Some(view.clone());
                view
            },
        );
        let panel = panel.borrow_mut().take().expect("headless Projects panel");
        let (mut cx, mut capture) = harness.visual_and_capture();
        let mut paths = Vec::new();
        linked_import_flow(
            &panel,
            &primary_calls,
            &linked_calls,
            &mut cx,
            screenshot_linked_config_json(),
            "linked-build",
            None,
            |name| paths.push(capture.capture(name)),
        );
        drop(capture);
        drop(cx);
        crate::environments::set_sender_for_test(environment_id, None);

        assert_eq!(paths.len(), 2);
        for path in paths {
            assert!(
                path.metadata().is_ok_and(|metadata| metadata.len() > 0),
                "missing screenshot: {}",
                path.display()
            );
            println!("HEADLESS_SCREENSHOT={}", path.display());
        }
    }

    #[gpui::test]
    fn all_environment_import_writes_each_environments_own_overrides(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment_id = "linked-mixed";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_search_for_test(
                    ScopeSearch {
                        project: Some("repo".to_owned()),
                        machine: None,
                    },
                    cx,
                );
            });
        });
        draw(cx);
        let (config_token, _) = expect_call(&linked_calls, Call::GetConfig);
        answer(
            &panel,
            cx,
            config_token,
            json!({"settings": linked_config_json()}),
        );
        draw(cx);
        let entry = entry();
        assert!(cx.update(|_, cx| panel.read(cx).actions_mixed(&entry, cx)));

        let (read_token, payload) = expect_call(&primary_calls, Call::ReadFile);
        assert_eq!(
            payload,
            json!({"cwd": "/work/target", "relativePath": "t3.json", "allowMissing": true})
        );
        let (_, sibling) = expect_call(&primary_calls, Call::ReadFile);
        assert_eq!(sibling["cwd"], "/work/other");
        answer(
            &panel,
            cx,
            read_token,
            json!({"exists": true, "contents": r#"{
                "scripts": [{"name": "Deploy", "command": "deploy"}]
            }"#}),
        );
        draw(cx);
        click(cx, "project-action-import");
        click(cx, "project-action-import-item-0");

        let (_, linked_repo) = expect_call(&linked_calls, Call::ReadFile);
        assert_eq!(linked_repo["cwd"], "/srv/repo");
        let (_, linked_other) = expect_call(&linked_calls, Call::ReadFile);
        assert_eq!(linked_other["cwd"], "/srv/other");
        let (_, primary_payload) = expect_call(&primary_calls, Call::UpdateSettings);
        let (_, linked_payload) = expect_call(&linked_calls, Call::UpdateSettings);
        let primary_overrides = primary_payload["patch"]["projectSettingsOverrides"]
            .as_object()
            .expect("primary overrides");
        let linked_overrides = linked_payload["patch"]["projectSettingsOverrides"]
            .as_object()
            .expect("linked overrides");
        assert_eq!(
            primary_overrides[TARGET_ID]["defaultProjectScripts"][0]["id"],
            "build"
        );
        assert_eq!(
            primary_overrides[OTHER_ID]["defaultProjectScripts"][0]["id"],
            "lint"
        );
        assert_eq!(
            primary_overrides[TARGET_ID]["defaultProjectScripts"][1]["id"],
            "deploy"
        );
        assert_eq!(
            linked_overrides[LINKED_TARGET_ID]["defaultProjectScripts"][0]["id"],
            "linked-build"
        );
        assert_eq!(
            linked_overrides[LINKED_OTHER_ID]["defaultProjectScripts"][0]["id"],
            "linked-lint"
        );
        assert_eq!(
            linked_overrides[LINKED_TARGET_ID]["defaultProjectScripts"][1]["id"],
            "deploy"
        );
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn a_stale_read_does_not_replace_the_selected_linked_checkout(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-stale";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_search_for_test(
                    ScopeSearch {
                        project: Some("repo".to_owned()),
                        machine: Some("primary".to_owned()),
                    },
                    cx,
                );
            });
        });
        draw(cx);
        let (primary_read, _) = expect_call(&primary_calls, Call::ReadFile);

        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_search_for_test(
                    ScopeSearch {
                        project: Some("repo".to_owned()),
                        machine: Some(environment_id.to_owned()),
                    },
                    cx,
                );
            });
        });
        draw(cx);
        let (config_token, _) = expect_call(&linked_calls, Call::GetConfig);
        answer(
            &panel,
            cx,
            config_token,
            json!({"settings": linked_config_json()}),
        );
        draw(cx);
        let (linked_read, _) = expect_call(&linked_calls, Call::ReadFile);

        answer(
            &panel,
            cx,
            primary_read,
            json!({"exists": true, "contents": r#"{
                "scripts": [{"name": "Stale", "command": "stale"}]
            }"#}),
        );
        assert!(cx.update(|_, cx| {
            let read = panel.read(cx).project_file.as_ref().expect("linked read");
            read.pending == Some(linked_read) && read.scripts.is_empty()
        }));

        answer(
            &panel,
            cx,
            linked_read,
            json!({"exists": true, "contents": r#"{
                "scripts": [{"name": "Linked", "command": "linked"}]
            }"#}),
        );
        draw(cx);
        assert!(cx.update(|_, cx| {
            let read = panel.read(cx).project_file.as_ref().expect("linked read");
            read.pending.is_none() && read.scripts.len() == 1 && read.scripts[0].name == "Linked"
        }));
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn linked_config_obeys_current_permissions_and_prefers_stream_updates(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment_id = "linked-config-refresh";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        let (stale_token, _) = expect_call(&linked_calls, Call::GetConfig);
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(environment_id, grants(&[]), cx);
            });
        });
        cx.run_until_parked();
        answer(
            &panel,
            cx,
            stale_token,
            json!({"settings": linked_config_json()}),
        );
        assert!(cx.update(|_, cx| panel.read(cx).config_for(environment_id).is_none()));

        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(
                    environment_id,
                    grants(&["orchestration:read", "settings:write"]),
                    cx,
                );
            });
        });
        cx.run_until_parked();
        let (superseded_token, _) = expect_call(&linked_calls, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_linked_config(
                    environment_id.to_owned(),
                    SourceControlConfig::from_settings(&linked_config_json()),
                    cx,
                );
            });
        });
        answer(&panel, cx, superseded_token, json!({"settings": {}}));
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .checkout_scripts(environment_id, LINKED_TARGET_ID)
                .iter()
                .any(|script| script.id == "linked-build")
        }));
        assert!(primary_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn read_only_and_offline_linked_checkouts_cannot_import(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-read-only";
        let (panel, _primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read"]),
            true,
        );
        draw(cx);
        let (config_token, _) = expect_call(&linked_calls, Call::GetConfig);
        answer(
            &panel,
            cx,
            config_token,
            json!({"settings": linked_config_json()}),
        );
        draw(cx);
        let (read_token, _) = expect_call(&linked_calls, Call::ReadFile);
        let (_, sibling) = expect_call(&linked_calls, Call::ReadFile);
        assert_eq!(sibling["cwd"], "/srv/other");
        answer(
            &panel,
            cx,
            read_token,
            json!({"exists": true, "contents": r#"{
                "scripts": [{"name": "Deploy", "command": "deploy"}]
            }"#}),
        );
        draw(cx);
        assert!(cx.debug_bounds("project-action-import").is_some());
        click(cx, "project-action-import");
        assert!(cx.debug_bounds("project-action-import-item-0").is_none());
        assert!(linked_calls.try_recv().is_err());
        click(cx, "project-action-add");
        assert!(cx.update(|_, cx| panel.read(cx).editor.is_none()));
        crate::environments::set_sender_for_test(environment_id, None);

        let environment_id = "linked-offline";
        let (panel, _primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            false,
        );
        draw(cx);
        assert!(cx.update(|_, cx| !panel.read(cx).can_import_scripts(cx)));
        assert!(linked_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn linked_invalid_and_truncated_files_keep_their_status(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-invalid";
        let (panel, _primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        draw(cx);
        let (config_token, _) = expect_call(&linked_calls, Call::GetConfig);
        answer(
            &panel,
            cx,
            config_token,
            json!({"settings": linked_config_json()}),
        );
        draw(cx);
        let (read_token, _) = expect_call(&linked_calls, Call::ReadFile);
        let (_, sibling) = expect_call(&linked_calls, Call::ReadFile);
        assert_eq!(sibling["cwd"], "/srv/other");
        answer(
            &panel,
            cx,
            read_token,
            json!({"exists": true, "contents": r#"{
                "scripts": [{"name": "Bad", "command": "bad", "icon": "unknown"}]
            }"#}),
        );
        draw(cx);
        assert!(cx.update(|_, cx| {
            let read = panel.read(cx).project_file.as_ref().expect("read");
            read.invalid && read.scripts.is_empty()
        }));
        assert!(cx.debug_bounds("project-action-import").is_none());
        assert!(cx.debug_bounds("project-t3-invalid").is_some());

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.reload(cx)));
        draw(cx);
        let (read_token, _) = expect_call(&linked_calls, Call::ReadFile);
        answer(
            &panel,
            cx,
            read_token,
            json!({"exists": true, "truncated": true, "contents": "{"}),
        );
        draw(cx);
        assert!(cx.update(|_, cx| {
            let read = panel.read(cx).project_file.as_ref().expect("read");
            !read.invalid && read.scripts.is_empty()
        }));
        assert!(cx.debug_bounds("project-t3-invalid").is_none());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    fn next_settings(calls: &async_channel::Receiver<Action>) -> (u64, Value) {
        loop {
            match calls.try_recv() {
                Ok(Action::Call {
                    call: Call::ReadFile,
                    ..
                }) => {}
                Ok(Action::Call {
                    token,
                    call: Call::UpdateSettings,
                    payload,
                }) => return (token, payload),
                other => panic!("expected settings update, got {other:?}"),
            }
        }
    }

    fn take_root(calls: &async_channel::Receiver<Action>, cwd: &str) -> u64 {
        let (token, payload) = expect_call(calls, Call::ReadFile);
        assert_eq!(
            payload,
            json!({"cwd": cwd, "relativePath": "t3.json", "allowMissing": true})
        );
        token
    }

    fn file_mode(mode: &str) -> Value {
        json!({"exists": true, "contents": format!(r#"{{"defaultThreadEnvMode":"{mode}"}}"#)})
    }

    #[gpui::test]
    fn workspace_select_uses_each_checkouts_own_file_and_keeps_precedence(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx);
        let target = take_root(&calls, "/work/target");
        let other = take_root(&calls, "/work/other");
        answer(&panel, cx, target, file_mode("worktree"));
        let partial = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(partial.label, "Mixed");

        answer(&panel, cx, other, file_mode("local"));
        draw(cx);
        let mixed = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(mixed.label, "Mixed");
        assert_eq!(mixed.summary, "Mixed across selected environments");
        assert!(!mixed.reset);
        assert!(cx.debug_bounds("project-workspace-reset").is_none());

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.reload(cx)));
        draw(cx);
        let target = take_root(&calls, "/work/target");
        let other = take_root(&calls, "/work/other");
        answer(&panel, cx, target, file_mode("worktree"));
        answer(&panel, cx, other, file_mode("worktree"));
        draw(cx);
        let from_file = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(from_file.label, "New worktree");
        assert_eq!(from_file.summary, "Inherited from the repository's t3.json");
        assert!(!from_file.reset);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .config
                    .apply(&[(Field::ThreadEnvMode, Some(json!("local")))], None);
                cx.notify();
            });
        });
        let from_environment = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(from_environment.label, "Local");
        assert_eq!(from_environment.summary, "Inherited from Primary");
        assert!(!from_environment.reset);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config.apply(
                    &[(Field::ThreadEnvMode, Some(json!("worktree")))],
                    Some(&[TARGET_ID.to_owned(), OTHER_ID.to_owned()]),
                );
                cx.notify();
            });
        });
        draw(cx);
        let from_project = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(from_project.label, "New worktree");
        assert_eq!(from_project.summary, "Overridden for this project");
        assert!(from_project.reset);
        assert!(cx.debug_bounds("project-workspace-reset").is_some());

        click(cx, "project-workspace-reset");
        let (_, payload) = expect_call(&calls, Call::UpdateSettings);
        let overrides = &payload["patch"]["projectSettingsOverrides"];
        assert!(overrides[TARGET_ID].get("defaultThreadEnvMode").is_none());
        assert_eq!(
            overrides[TARGET_ID]["defaultProjectScripts"][0]["id"],
            "build"
        );
        assert!(overrides[OTHER_ID].get("defaultThreadEnvMode").is_none());
        assert_eq!(
            overrides[OTHER_ID]["defaultProjectScripts"][0]["id"],
            "lint"
        );
        let reset = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(reset.label, "Local");
        assert!(!reset.reset);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config.apply(&[(Field::ThreadEnvMode, None)], None);
                cx.notify();
            });
        });
        let file_again = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(file_again.label, "New worktree");
        assert_eq!(
            file_again.summary,
            "Inherited from the repository's t3.json"
        );

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.reload(cx)));
        draw(cx);
        let target = take_root(&calls, "/work/target");
        let other = take_root(&calls, "/work/other");
        answer(&panel, cx, target, json!({"exists": true, "contents": "{"}));
        answer(&panel, cx, other, json!({"exists": true, "contents": "{"}));
        draw(cx);
        assert!(cx.debug_bounds("project-t3-invalid").is_some());
        let invalid = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(invalid.label, "Local");
        assert_eq!(invalid.summary, "Inherited from Primary");

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.reload(cx)));
        draw(cx);
        let target = take_root(&calls, "/work/target");
        let other = take_root(&calls, "/work/other");
        answer(&panel, cx, target, json!({"exists": false}));
        answer(&panel, cx, other, json!({"exists": false}));
        draw(cx);
        assert!(cx.debug_bounds("project-t3-invalid").is_none());
        let missing = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(missing.label, "Local");
        assert_eq!(missing.summary, "Inherited from Primary");
    }

    #[gpui::test]
    fn workspace_select_fans_out_to_each_scoped_checkout_and_keeps_sibling_overrides(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment_id = "linked-workspace-fanout";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        draw(cx);
        let (config_token, _) = expect_call(&linked_calls, Call::GetConfig);
        answer(
            &panel,
            cx,
            config_token,
            json!({"settings": linked_config_json()}),
        );
        draw(cx);
        let repo = take_root(&linked_calls, "/srv/repo");
        let other = take_root(&linked_calls, "/srv/other");
        answer(&panel, cx, repo, json!({"exists": false}));
        answer(&panel, cx, other, json!({"exists": false}));
        draw(cx);
        click(cx, "project-workspace");
        click(cx, "project-workspace-item-1");
        assert!(primary_calls.try_recv().is_err());
        let (linked_only, payload) = next_settings(&linked_calls);
        let overrides = &payload["patch"]["projectSettingsOverrides"];
        assert_eq!(
            overrides[LINKED_TARGET_ID]["defaultThreadEnvMode"],
            "worktree"
        );
        assert_eq!(
            overrides[LINKED_TARGET_ID]["defaultProjectScripts"][0]["id"],
            "linked-build"
        );
        assert_eq!(
            overrides[LINKED_OTHER_ID]["defaultThreadEnvMode"],
            "worktree"
        );
        assert_eq!(
            overrides[LINKED_OTHER_ID]["defaultProjectScripts"][0]["id"],
            "linked-lint"
        );
        assert!(overrides.get(TARGET_ID).is_none());
        answer(&panel, cx, linked_only, json!({}));

        set_search(
            &panel,
            cx,
            ScopeSearch {
                project: Some("repo".to_owned()),
                machine: None,
            },
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config.apply(
                    &[(Field::ThreadEnvMode, Some(json!("local")))],
                    Some(&[TARGET_ID.to_owned(), OTHER_ID.to_owned()]),
                );
                cx.notify();
            });
        });
        draw(cx);
        let target = take_root(&primary_calls, "/work/target");
        let other = take_root(&primary_calls, "/work/other");
        answer(&panel, cx, target, json!({"exists": false}));
        answer(&panel, cx, other, json!({"exists": false}));
        draw(cx);
        let mixed = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(mixed.label, "Mixed");
        assert!(mixed.reset && mixed.writable);

        click(cx, "project-workspace");
        click(cx, "project-workspace-item-1");
        let (primary_token, primary_payload) = next_settings(&primary_calls);
        let (linked_token, linked_payload) = next_settings(&linked_calls);
        let primary_overrides = &primary_payload["patch"]["projectSettingsOverrides"];
        let linked_overrides = &linked_payload["patch"]["projectSettingsOverrides"];
        assert_eq!(
            primary_overrides[TARGET_ID]["defaultThreadEnvMode"],
            "worktree"
        );
        assert_eq!(
            primary_overrides[TARGET_ID]["defaultProjectScripts"][0]["id"],
            "build"
        );
        assert_eq!(
            primary_overrides[OTHER_ID]["defaultThreadEnvMode"],
            "worktree"
        );
        assert_eq!(
            primary_overrides[OTHER_ID]["defaultProjectScripts"][0]["id"],
            "lint"
        );
        assert_eq!(
            linked_overrides[LINKED_TARGET_ID]["defaultThreadEnvMode"],
            "worktree"
        );
        assert_eq!(
            linked_overrides[LINKED_TARGET_ID]["defaultProjectScripts"][0]["id"],
            "linked-build"
        );
        assert_eq!(
            linked_overrides[LINKED_OTHER_ID]["defaultThreadEnvMode"],
            "worktree"
        );
        assert_eq!(
            linked_overrides[LINKED_OTHER_ID]["defaultProjectScripts"][0]["id"],
            "linked-lint"
        );
        fail(&panel, cx, primary_token);
        answer(&panel, cx, linked_token, json!({}));
        let rolled_back = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(rolled_back.label, "Mixed");
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn workspace_select_ignores_stale_and_failed_reads_and_blocks_read_only_and_offline(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx);
        let stale_target = take_root(&calls, "/work/target");
        let stale_other = take_root(&calls, "/work/other");
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.reload(cx)));
        draw(cx);
        let target = take_root(&calls, "/work/target");
        let other = take_root(&calls, "/work/other");
        answer(&panel, cx, stale_other, file_mode("worktree"));
        let ignored = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(ignored.label, "Local");
        answer(&panel, cx, target, file_mode("worktree"));
        fail(&panel, cx, other);
        let failed = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(failed.label, "Mixed");
        assert_ne!(failed.summary, "Inherited from the repository's t3.json");
        let _ = stale_target;

        let environment_id = "linked-workspace-readonly";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read"]),
            true,
        );
        draw(cx);
        let (config_token, _) = expect_call(&linked_calls, Call::GetConfig);
        answer(
            &panel,
            cx,
            config_token,
            json!({"settings": linked_config_json()}),
        );
        draw(cx);
        let repo = take_root(&linked_calls, "/srv/repo");
        let other = take_root(&linked_calls, "/srv/other");
        answer(&panel, cx, repo, file_mode("worktree"));
        answer(&panel, cx, other, file_mode("worktree"));
        draw(cx);
        let view = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(view.label, "New worktree");
        assert!(!view.writable);
        click(cx, "project-workspace");
        click(cx, "project-workspace-item-0");
        assert!(!has_call(&linked_calls, Call::UpdateSettings));
        assert!(primary_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(environment_id, None);

        let environment_id = "linked-workspace-offline";
        let (panel, _primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            false,
        );
        draw(cx);
        let offline = cx.update(|_, cx| panel.read(cx).workspace_state(cx));
        assert_eq!(offline.label, "Unavailable");
        assert!(!offline.writable);
        assert!(linked_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    fn set_search(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::VisualTestContext,
        search: ScopeSearch,
    ) {
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| scope.set_search_for_test(search, cx));
        });
    }

    fn expect_project_mutate(calls: &async_channel::Receiver<Action>) -> Value {
        loop {
            match calls.try_recv() {
                Ok(Action::Call {
                    call: Call::ProjectsMutate,
                    payload,
                    ..
                }) => return payload,
                Ok(_) => {}
                Err(_) => panic!("no project mutation"),
            }
        }
    }

    fn has_project_mutate(calls: &async_channel::Receiver<Action>) -> bool {
        let mut found = false;
        while let Ok(action) = calls.try_recv() {
            found |= matches!(
                action,
                Action::Call {
                    call: Call::ProjectsMutate,
                    ..
                }
            );
        }
        found
    }

    fn has_call(calls: &async_channel::Receiver<Action>, wanted: Call) -> bool {
        let mut found = false;
        while let Ok(action) = calls.try_recv() {
            found |= matches!(
                action,
                Action::Call { call, .. } if call == wanted
            );
        }
        found
    }

    fn take_calls(calls: &async_channel::Receiver<Action>) -> Vec<(u64, Call, Value)> {
        let mut taken = Vec::new();
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call,
                payload,
            } = action
            {
                taken.push((token, call, payload));
            }
        }
        taken
    }

    #[track_caller]
    fn expect_any_call(calls: &async_channel::Receiver<Action>, call: Call) -> (u64, Value) {
        loop {
            match calls.try_recv() {
                Ok(Action::Call {
                    token,
                    call: actual,
                    payload,
                }) if actual == call => return (token, payload),
                Ok(_) => {}
                Err(_) => panic!("no {call:?}"),
            }
        }
    }

    fn fail(panel: &Entity<ProjectsPanel>, cx: &mut gpui::VisualTestContext, token: u64) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Failed("offline".to_owned()), cx);
            });
        });
    }

    fn set_folder_input(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::VisualTestContext,
        value: &str,
    ) {
        let value = value.to_owned();
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.folder_input.update(cx, |input, cx| {
                    input.set_value(value.clone(), window, cx);
                });
                panel.folder_query_changed(value.clone(), cx);
            });
        });
    }

    fn workspace_entry() -> ProjectEntry {
        let mut entry = entry();
        entry.member_ids = vec![TARGET_ID.to_owned()];
        entry.members = vec![Member {
            id: TARGET_ID.to_owned(),
            title: TARGET_ID.to_owned(),
            root: "/work/target".to_owned(),
            tracked_folders: vec![
                TrackedFolder {
                    path: "/work/target/added".to_owned(),
                    name: "added".to_owned(),
                    discovered: false,
                },
                TrackedFolder {
                    path: "/work/target/inside".to_owned(),
                    name: "inside".to_owned(),
                    discovered: true,
                },
            ],
            ..Member::default()
        }];
        entry
    }

    fn workspace_panel(
        cx: &mut gpui::TestAppContext,
        permissions: &[&str],
    ) -> (
        Entity<ProjectsPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| ScopeBar::new(window, cx));
            Host(cx.new(|cx| ProjectsPanel::new(actions.clone(), scope, window, cx)))
        });
        let panel = cx.update(|_, cx| host.read(cx).0.clone());
        let entry = workspace_entry();
        let permission = grants(permissions);
        cx.simulate_resize(gpui::Size {
            width: px(2600.),
            height: px(2200.),
        });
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
                        environment_projects: HashMap::from([(
                            "primary".to_owned(),
                            vec![entry.clone()],
                        )]),
                    },
                    cx,
                );
            });
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |scope, cx| {
                scope.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![environment("primary", "Primary", permission)],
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

    #[gpui::test]
    fn repositories_show_disk_state_suggestions_and_scope_writes(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            workspace_panel(cx, &["orchestration:operate", "filesystem:read"]);
        draw(cx);
        let (list_token, payload) = expect_any_call(&calls, Call::WorkspaceListFolders);
        assert_eq!(payload, json!({ "projectId": TARGET_ID }));
        let (scan_token, payload) = expect_any_call(&calls, Call::WorkspaceScanFolders);
        assert_eq!(payload, json!({ "workspaceRoot": "/work/target" }));
        let (layout_token, _) = expect_any_call(&calls, Call::WorkspaceLayoutCommands);
        answer(
            &panel,
            cx,
            list_token,
            json!({ "folders": [
                { "name": "inside", "path": "/work/target/inside", "state": "git", "discovered": true },
                { "name": "added", "path": "/work/target/added", "state": "plain" },
                { "name": "gone", "path": "/work/target/gone", "state": "missing" }
            ] }),
        );
        answer(
            &panel,
            cx,
            scan_token,
            json!({
                "workspaceRoot": "/work/target",
                "isGitRepository": true,
                "codeWorkspaceFile": "/work/target/repo.code-workspace",
                "folders": [
                    { "path": "/work/target/added", "name": "added", "isGitRepository": true, "source": "child" },
                    { "path": "/work/shared", "name": "shared", "isGitRepository": true, "source": "code-workspace" }
                ]
            }),
        );
        answer(&panel, cx, layout_token, json!({ "commands": [] }));
        draw(cx);

        assert!(cx.debug_bounds("project-repositories-section").is_some());
        assert!(cx.debug_bounds("project-repositories-row-0-0").is_some());
        assert!(cx.debug_bounds("project-repositories-remove-0-0").is_none());
        assert!(cx.debug_bounds("project-repositories-remove-0-1").is_some());
        assert!(
            cx.debug_bounds("project-repositories-suggested-0-0")
                .is_some()
        );
        assert!(cx.debug_bounds("project-worktree-layout-section").is_none());
        click(cx, "project-repositories-remove-0-1");
        let (save_token, payload) = expect_any_call(&calls, Call::ProjectsMutate);
        assert_eq!(payload["projectId"], TARGET_ID);
        assert_eq!(payload["untrackFolders"], json!(["/work/target/added"]));
        answer(&panel, cx, save_token, json!({}));
        let (refresh_token, _) = expect_any_call(&calls, Call::WorkspaceListFolders);
        answer(
            &panel,
            cx,
            refresh_token,
            json!({ "folders": [
                { "name": "inside", "path": "/work/target/inside", "state": "git", "discovered": true }
            ] }),
        );
        draw(cx);
        click(cx, "project-repositories-suggested-add-0-0");
        let (_, payload) = expect_any_call(&calls, Call::ProjectsMutate);
        assert_eq!(payload["projectId"], TARGET_ID);
        assert_eq!(
            payload["trackFolders"],
            json!([{ "path": "/work/shared", "name": "shared" }])
        );
    }

    #[gpui::test]
    fn add_folder_dialog_browses_validates_and_ignores_stale_replies(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) =
            workspace_panel(cx, &["orchestration:operate", "filesystem:read"]);
        draw(cx);
        let (list_token, _) = expect_any_call(&calls, Call::WorkspaceListFolders);
        let (scan_token, _) = expect_any_call(&calls, Call::WorkspaceScanFolders);
        let (layout_token, _) = expect_any_call(&calls, Call::WorkspaceLayoutCommands);
        answer(&panel, cx, list_token, json!({ "folders": [] }));
        answer(
            &panel,
            cx,
            scan_token,
            json!({ "workspaceRoot": "/work/target", "isGitRepository": true, "codeWorkspaceFile": null, "folders": [] }),
        );
        answer(&panel, cx, layout_token, json!({ "commands": [] }));
        draw(cx);

        click(cx, "project-repositories-add-0");
        let (first_browse, payload) = expect_any_call(&calls, Call::FilesystemBrowse);
        assert_eq!(
            payload,
            json!({ "partialPath": "/work/", "cwd": "/work/target" })
        );
        answer(
            &panel,
            cx,
            first_browse,
            json!({
                "parentPath": "/",
                "entries": [
                    { "name": "repo", "fullPath": "/work/repo" },
                    { "name": "other", "fullPath": "/work/other" }
                ]
            }),
        );
        draw(cx);
        assert!(cx.debug_bounds("project-folder-entry-0").is_some());

        click(cx, "project-folder-entry-0");
        let (second_browse, payload) = expect_any_call(&calls, Call::FilesystemBrowse);
        assert_eq!(payload["partialPath"], "/work/repo/");
        set_folder_input(&panel, cx, "/work/other/");
        let (third_browse, payload) = expect_any_call(&calls, Call::FilesystemBrowse);
        assert_eq!(payload["partialPath"], "/work/other/");
        answer(
            &panel,
            cx,
            second_browse,
            json!({ "parentPath": "/work/repo", "entries": [{ "name": "stale", "fullPath": "/work/repo/stale" }] }),
        );
        answer(
            &panel,
            cx,
            third_browse,
            json!({ "parentPath": "/work/other", "entries": [] }),
        );
        draw(cx);
        assert!(cx.update(|_, cx| {
            let dialog = panel.read(cx).folder_dialog.as_ref().expect("dialog");
            dialog.entries.is_empty()
        }));

        set_folder_input(&panel, cx, "relative");
        draw(cx);
        click(cx, "project-folder-add");
        assert!(!has_project_mutate(&calls));

        set_folder_input(&panel, cx, "/work/other/");
        draw(cx);
        let (fourth_browse, _) = expect_any_call(&calls, Call::FilesystemBrowse);
        answer(
            &panel,
            cx,
            fourth_browse,
            json!({ "parentPath": "/work/other", "entries": [] }),
        );
        draw(cx);
        click(cx, "project-folder-add");
        let (save_token, payload) = expect_any_call(&calls, Call::ProjectsMutate);
        assert_eq!(payload["projectId"], TARGET_ID);
        assert_eq!(
            payload["trackFolders"],
            json!([{ "path": "/work/other", "name": "other" }])
        );
        answer(&panel, cx, save_token, json!({}));
        assert!(cx.update(|_, cx| panel.read(cx).folder_dialog.is_none()));
    }

    #[gpui::test]
    fn folder_browse_drops_the_listing_when_read_access_is_revoked(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            workspace_panel(cx, &["orchestration:operate", "filesystem:read"]);
        draw(cx);
        let (list, _) = expect_any_call(&calls, Call::WorkspaceListFolders);
        let (scan, _) = expect_any_call(&calls, Call::WorkspaceScanFolders);
        let (layout, _) = expect_any_call(&calls, Call::WorkspaceLayoutCommands);
        answer(&panel, cx, list, json!({ "folders": [] }));
        answer(&panel, cx, scan, json!({ "folders": [] }));
        answer(&panel, cx, layout, json!({ "commands": [] }));
        draw(cx);

        click(cx, "project-repositories-add-0");
        let (browse, _) = expect_any_call(&calls, Call::FilesystemBrowse);
        cx.update(|_, cx| {
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |scope, cx| {
                let mut data = scope.data().clone();
                data.environments[0].permission = grants(&["orchestration:operate"]);
                scope.set_data(data, cx);
            });
        });
        draw(cx);
        answer(
            &panel,
            cx,
            browse,
            json!({"parentPath": "/work", "entries": [{"name": "private", "fullPath": "/work/private"}]}),
        );
        set_folder_input(&panel, cx, "/work/elsewhere/");
        draw(cx);
        assert!(cx.debug_bounds("project-folder-entry-0").is_none());
        assert!(!has_call(&calls, Call::FilesystemBrowse));
    }

    #[gpui::test]
    fn worktree_layout_approves_revokes_and_refreshes(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            workspace_panel(cx, &["filesystem:read", "terminal:operate"]);
        let set_policy = |cx: &mut gpui::VisualTestContext, allowed: bool| {
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.config = SourceControlConfig::from_config(&json!({
                        "managedPolicy": {
                            "organization": "Example",
                            "limits": {"worktreeLayoutCommands": allowed}
                        }
                    }));
                    cx.notify();
                });
            });
        };
        draw(cx);
        let (list_token, _) = expect_any_call(&calls, Call::WorkspaceListFolders);
        let (scan_token, _) = expect_any_call(&calls, Call::WorkspaceScanFolders);
        let (layout_token, _) = expect_any_call(&calls, Call::WorkspaceLayoutCommands);
        answer(&panel, cx, list_token, json!({ "folders": [] }));
        answer(
            &panel,
            cx,
            scan_token,
            json!({ "workspaceRoot": "/work/target", "isGitRepository": true, "codeWorkspaceFile": null, "folders": [] }),
        );
        answer(
            &panel,
            cx,
            layout_token,
            json!({ "commands": [
                { "kind": "create", "command": "make setup", "approved": false },
                { "kind": "remove", "command": "make clean", "approved": true }
            ] }),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("project-worktree-command-0-create")
                .is_some()
        );
        assert!(
            cx.debug_bounds("project-worktree-approve-0-create")
                .is_some()
        );
        assert!(
            cx.debug_bounds("project-worktree-revoke-0-remove")
                .is_some()
        );
        set_policy(cx, false);
        click(cx, "project-worktree-approve-0-create");
        assert!(!has_call(&calls, Call::WorkspaceApproveLayoutCommands));
        set_policy(cx, true);
        click(cx, "project-worktree-approve-0-create");
        let (approval_token, payload) =
            expect_any_call(&calls, Call::WorkspaceApproveLayoutCommands);
        assert_eq!(payload["projectId"], TARGET_ID);
        assert_eq!(
            payload["approvals"],
            json!([{ "kind": "create", "command": "make setup" }])
        );
        answer(
            &panel,
            cx,
            approval_token,
            json!({ "commands": [
                { "kind": "create", "command": "make setup", "approved": true },
                { "kind": "remove", "command": "make clean", "approved": true }
            ] }),
        );
        let (refresh_token, _) = expect_any_call(&calls, Call::WorkspaceLayoutCommands);
        answer(
            &panel,
            cx,
            refresh_token,
            json!({ "commands": [
                { "kind": "create", "command": "make setup", "approved": true },
                { "kind": "remove", "command": "make clean", "approved": true }
            ] }),
        );
        set_policy(cx, false);
        click(cx, "project-worktree-revoke-0-remove");
        let (_, payload) = expect_any_call(&calls, Call::WorkspaceApproveLayoutCommands);
        assert_eq!(
            payload["approvals"],
            json!([{ "kind": "remove", "command": null }])
        );
    }

    #[gpui::test]
    fn worktree_layout_error_retries_and_ignores_stale_events(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            workspace_panel(cx, &["orchestration:operate", "filesystem:read"]);
        draw(cx);
        let (list_token, _) = expect_any_call(&calls, Call::WorkspaceListFolders);
        let (scan_token, _) = expect_any_call(&calls, Call::WorkspaceScanFolders);
        let (layout_token, _) = expect_any_call(&calls, Call::WorkspaceLayoutCommands);
        answer(&panel, cx, list_token, json!({ "folders": [] }));
        answer(
            &panel,
            cx,
            scan_token,
            json!({ "workspaceRoot": "/work/target", "isGitRepository": true, "codeWorkspaceFile": null, "folders": [] }),
        );
        fail(&panel, cx, layout_token);
        draw(cx);
        assert!(cx.debug_bounds("project-worktree-retry-0").is_some());

        click(cx, "project-worktree-retry-0");
        let (retry_token, _) = expect_any_call(&calls, Call::WorkspaceLayoutCommands);
        fail(&panel, cx, layout_token);
        draw(cx);
        assert!(cx.update(|_, cx| {
            let key = CheckoutKey::of(&panel.read(cx).checkouts(cx)[0]);
            panel.read(cx).worktree_layouts[&key].read_pending == Some(retry_token)
        }));

        answer(
            &panel,
            cx,
            retry_token,
            json!({ "commands": [
                { "kind": "create", "command": "make setup", "approved": false }
            ] }),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("project-worktree-permission-note")
                .is_some()
        );
        assert!(cx.update(|_, cx| {
            let key = CheckoutKey::of(&panel.read(cx).checkouts(cx)[0]);
            panel.read(cx).worktree_layouts[&key].commands.len() == 1
        }));
        click(cx, "project-worktree-approve-0-create");
        assert!(!has_call(&calls, Call::WorkspaceApproveLayoutCommands));
    }

    #[gpui::test]
    fn workspace_reads_and_writes_stay_on_their_checkout_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment_id = "linked-workspace";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&[
                "orchestration:operate",
                "filesystem:read",
                "terminal:operate",
            ]),
            true,
        );
        draw(cx);
        let calls = take_calls(&linked_calls);
        let list_calls: Vec<_> = calls
            .iter()
            .filter(|(_, call, _)| *call == Call::WorkspaceListFolders)
            .collect();
        assert_eq!(list_calls.len(), 2);
        let ids: Vec<&str> = list_calls
            .iter()
            .filter_map(|(_, _, payload)| payload["projectId"].as_str())
            .collect();
        assert!(ids.contains(&LINKED_TARGET_ID));
        assert!(ids.contains(&LINKED_OTHER_ID));
        assert!(!ids.contains(&TARGET_ID));
        assert!(!has_call(&primary_calls, Call::WorkspaceListFolders));

        for (token, call, _) in calls {
            match call {
                Call::WorkspaceListFolders => answer(
                    &panel,
                    cx,
                    token,
                    json!({ "folders": [
                        { "name": "added", "path": "/srv/added", "state": "plain" }
                    ] }),
                ),
                Call::WorkspaceScanFolders => answer(
                    &panel,
                    cx,
                    token,
                    json!({ "workspaceRoot": "/srv/repo", "isGitRepository": true, "codeWorkspaceFile": null, "folders": [] }),
                ),
                Call::WorkspaceLayoutCommands => {
                    answer(&panel, cx, token, json!({ "commands": [] }))
                }
                _ => {}
            }
        }
        draw(cx);
        assert!(cx.debug_bounds("project-repositories-remove-0-0").is_some());
        click(cx, "project-repositories-remove-0-0");
        let (_, payload) = expect_any_call(&linked_calls, Call::ProjectsMutate);
        assert_eq!(payload["projectId"], LINKED_TARGET_ID);
        assert_eq!(payload["untrackFolders"], json!(["/srv/added"]));
        assert!(!has_call(&primary_calls, Call::ProjectsMutate));
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn no_project_shows_actions_and_still_selects_a_project(cx: &mut gpui::TestAppContext) {
        let (panel, _calls, ref mut cx) = panel(cx);
        set_search(&panel, cx, ScopeSearch::default());
        draw(cx);

        assert!(cx.debug_bounds("project-actions-section").is_some());
        assert!(cx.debug_bounds("project-scope-notice").is_some());
        assert!(cx.debug_bounds("project-action-add").is_some());
        assert!(cx.debug_bounds("settings-project-row-0").is_some());

        click(cx, "settings-project-row-0");
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).scope.read(cx).search().project.clone()),
            Some("repo".to_owned())
        );
    }

    #[gpui::test]
    fn no_project_actions_write_the_environment_default(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx);
        set_search(&panel, cx, ScopeSearch::default());
        draw(cx);
        while calls.try_recv().is_ok() {}
        assert!(cx.update(|_, cx| panel.read(cx).scope.read(cx).search().project.is_none()));
        click(cx, "project-action-add");
        assert!(cx.update(|_, cx| panel.read(cx).editor.is_some()));
        assert!(cx.update(|_, cx| panel.read(cx).scope.read(cx).search().project.is_none()));

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .script_name
                    .update(cx, |state, cx| state.set_value("Deploy", window, cx));
                panel
                    .script_command
                    .update(cx, |state, cx| state.set_value("make deploy", window, cx));
            });
        });
        click(cx, "project-action-save");
        assert!(cx.update(|_, cx| panel.read(cx).scope.read(cx).search().project.is_none()));

        let (_, payload) = expect_call(&calls, Call::UpdateSettings);
        let scripts = payload["patch"]["defaultProjectScripts"]
            .as_array()
            .expect("environment scripts");
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0]["name"], "Deploy");
        assert_eq!(scripts[0]["command"], "make deploy");
        assert!(payload["patch"].get("projectSettingsOverrides").is_none());
    }

    #[gpui::test]
    fn no_project_actions_preserve_each_environments_defaults(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-scope-actions";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        set_search(&panel, cx, ScopeSearch::default());
        draw(cx);

        click(cx, "project-action-add");
        assert!(cx.update(|_, cx| panel.read(cx).editor.is_none()));
        assert!(primary_calls.try_recv().is_err());

        let (token, payload) = expect_call(&linked_calls, Call::GetConfig);
        assert_eq!(payload, json!({}));
        let mut settings = linked_config_json();
        settings["defaultProjectScripts"] = json!([{
            "id": "linked-default",
            "name": "Linked default",
            "command": "make linked",
            "icon": "build",
            "runOnWorktreeCreate": false
        }]);
        answer(&panel, cx, token, json!({"settings": settings}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.config.apply(
                    &[(
                        Field::Scripts,
                        Some(json!([{
                            "id": "primary-default",
                            "name": "Primary default",
                            "command": "make primary",
                            "icon": "build",
                            "runOnWorktreeCreate": false
                        }])),
                    )],
                    None,
                );
            });
        });
        draw(cx);

        assert!(cx.debug_bounds("project-actions-mixed").is_some());
        click(cx, "project-action-add");
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .script_name
                    .update(cx, |state, cx| state.set_value("Deploy", window, cx));
                panel
                    .script_command
                    .update(cx, |state, cx| state.set_value("make deploy", window, cx));
            });
        });
        click(cx, "project-action-save");
        for (calls, sibling) in [
            (&primary_calls, "primary-default"),
            (&linked_calls, "linked-default"),
        ] {
            let (_, payload) = expect_call(calls, Call::UpdateSettings);
            let scripts = payload["patch"]["defaultProjectScripts"]
                .as_array()
                .unwrap();
            assert_eq!(scripts.len(), 2);
            assert_eq!(scripts[0]["id"], sibling);
            assert_eq!(scripts[1]["id"], "deploy");
        }
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn shared_settings_note_follows_every_checkouts_write_access(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-permission";
        let (panel, _primary_calls, _linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        set_search(
            &panel,
            cx,
            ScopeSearch {
                project: Some("repo".to_owned()),
                machine: None,
            },
        );
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(
                    "primary",
                    grants(&[
                        "orchestration:read",
                        "orchestration:operate",
                        "settings:write",
                    ]),
                    cx,
                );
            });
        });
        draw(cx);

        assert_eq!(
            cx.update(|_, cx| panel.read(cx).permission_note(cx)),
            Some("Shared settings require permission to change every checkout in this group.")
        );
        assert!(cx.debug_bounds("project-permission-note").is_some());

        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(
                    environment_id,
                    grants(&[
                        "orchestration:read",
                        "orchestration:operate",
                        "settings:write",
                    ]),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(cx.update(|_, cx| panel.read(cx).permission_note(cx)), None);
        assert!(cx.debug_bounds("project-permission-note").is_none());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn checkout_rows_use_their_environment_and_keep_grouping_and_removal(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment_id = "linked-checkouts";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&[
                "orchestration:read",
                "orchestration:operate",
                "settings:write",
            ]),
            true,
        );
        set_search(
            &panel,
            cx,
            ScopeSearch {
                project: Some("repo".to_owned()),
                machine: Some(environment_id.to_owned()),
            },
        );
        draw(cx);

        let checkouts = cx.update(|_, cx| panel.read(cx).checkouts(cx));
        assert_eq!(checkouts.len(), 2);
        assert!(
            checkouts
                .iter()
                .all(|checkout| checkout.environment == environment_id
                    && checkout.environment_id == environment_id
                    && checkout.label == "Linked")
        );
        assert_eq!(checkouts[0].member.root, "/srv/repo");
        assert_eq!(checkouts[1].member.root, "/srv/other");
        assert!(cx.debug_bounds("project-checkout-environment-0").is_some());
        assert!(cx.debug_bounds("project-checkout-path-0").is_some());
        assert!(cx.debug_bounds("project-checkout-path-1").is_some());
        assert!(cx.debug_bounds("project-checkout-remove-0").is_some());
        assert!(cx.debug_bounds("project-checkout-remove-1").is_some());

        set_search(
            &panel,
            cx,
            ScopeSearch {
                project: Some("repo".to_owned()),
                machine: None,
            },
        );
        draw(cx);
        let checkouts = cx.update(|_, cx| panel.read(cx).checkouts(cx));
        assert_eq!(checkouts.len(), 4);
        assert_eq!(
            checkouts
                .iter()
                .map(|checkout| checkout.label.as_str())
                .collect::<Vec<_>>(),
            ["Primary", "Primary", "Linked", "Linked"]
        );
        assert!(cx.debug_bounds("project-checkout-path-2").is_some());
        assert!(cx.debug_bounds("project-checkout-path-3").is_some());
        assert!(cx.update(|_, cx| panel.read(cx).selected(cx).is_some()));
        assert!(cx.update(|_, cx| panel.read(cx).can_operate(environment_id, cx)));

        let linked = checkouts
            .iter()
            .find(|checkout| checkout.environment == environment_id)
            .cloned()
            .expect("linked checkout");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.confirm = Some(vec![linked]);
                panel.remove(cx);
            });
        });
        let payload = expect_project_mutate(&linked_calls);
        assert_eq!(payload["projectId"], LINKED_TARGET_ID);
        assert!(!has_project_mutate(&primary_calls));
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn danger_removes_only_the_selected_environments_checkouts(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-project-danger";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "orchestration:operate"]),
            true,
        );
        cx.simulate_resize(gpui::size(px(1500.), px(1600.)));
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).has_other_checkouts(cx)));
        assert!(!has_project_mutate(&primary_calls));
        assert!(!has_project_mutate(&linked_calls));

        click(cx, "project-remove");
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let targets = panel.confirm.as_ref().expect("removal confirmation");
            assert_eq!(targets.len(), 2);
            assert!(
                targets
                    .iter()
                    .all(|target| target.environment == environment_id)
            );
        });
        assert!(linked_calls.try_recv().is_err());
        click(cx, "project-remove-confirm");

        for project in [LINKED_TARGET_ID, LINKED_OTHER_ID] {
            let (token, payload) = expect_call(&linked_calls, Call::ProjectsMutate);
            assert_eq!(payload["projectId"], project);
            assert_eq!(payload["force"], true);
            assert!(linked_calls.try_recv().is_err());
            answer(&panel, cx, token, json!({}));
        }
        assert!(!has_project_mutate(&primary_calls));
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert_eq!(
                panel.scope.read(cx).search().project.as_deref(),
                Some("repo")
            );
            assert!(panel.removal.is_none());
        });
        crate::environments::set_sender_for_test(environment_id, None);
    }

    fn resize(cx: &mut gpui::VisualTestContext) {
        cx.simulate_resize(gpui::size(px(1500.), px(2000.)));
    }

    fn instruction_input(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::VisualTestContext,
        index: usize,
    ) -> Entity<TextareaState> {
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let checkout = panel.checkouts(cx)[index].clone();
            let key = (checkout.environment, checkout.member.id);
            panel
                .instruction_inputs
                .get(&key)
                .unwrap_or_else(|| panic!("no instruction editor at {index}"))
                .clone()
        })
    }

    fn instruction_value(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::VisualTestContext,
        index: usize,
    ) -> String {
        let input = instruction_input(panel, cx, index);
        cx.update(|_, cx| input.read(cx).value().to_string())
    }

    fn set_instruction(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::VisualTestContext,
        index: usize,
        text: &str,
    ) {
        let input = instruction_input(panel, cx, index);
        let text = text.to_owned();
        cx.update(|window, cx| {
            window.focus(&input.focus_handle(cx), cx);
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        });
        cx.run_until_parked();
        draw(cx);
    }

    fn fail_with(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        message: &str,
    ) {
        let message = message.to_owned();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Failed(message), cx);
            });
        });
    }

    #[gpui::test]
    fn project_instructions_save_trim_retry_and_keep_the_other_checkout(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx);
        resize(cx);
        draw(cx);
        assert!(cx.debug_bounds("project-instructions-input-0").is_none());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config.set_project_coordinator(true);
                panel
                    .config
                    .set_project_instructions(TARGET_ID, Some("Ship it"));
                cx.notify();
            });
        });
        draw(cx);

        assert!(cx.debug_bounds("project-instructions-0").is_some());
        assert!(cx.debug_bounds("project-instructions-input-0").is_some());
        assert!(cx.debug_bounds("project-instructions-input-1").is_some());
        assert!(cx.debug_bounds("project-instructions-save-0").is_none());
        assert_eq!(instruction_value(&panel, cx, 0), "Ship it");

        set_instruction(&panel, cx, 1, "Keep this draft");
        assert!(cx.debug_bounds("project-instructions-save-1").is_some());
        set_instruction(&panel, cx, 0, "  Run smoke tests  ");
        assert!(cx.debug_bounds("project-instructions-save-0").is_some());
        click(cx, "project-instructions-save-0");

        let (token, payload) = expect_any_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({
                "patch": {
                    "setProjectInstructions": {
                        "projectId": TARGET_ID,
                        "instructions": "Run smoke tests"
                    }
                }
            })
        );
        assert!(calls.try_recv().is_err());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(1, CallEvent::Done(json!({})), cx);
            });
        });
        draw(cx);
        assert_eq!(instruction_value(&panel, cx, 0), "  Run smoke tests  ");
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).config.project_instructions(TARGET_ID)),
            "Ship it"
        );
        assert!(cx.debug_bounds("project-instructions-save-0").is_some());

        fail_with(&panel, cx, token, "Offline");
        draw(cx);
        assert!(cx.debug_bounds("project-settings-error").is_some());
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).error.clone()).as_deref(),
            Some("Could not save settings: Offline")
        );
        assert_eq!(instruction_value(&panel, cx, 0), "  Run smoke tests  ");
        assert_eq!(instruction_value(&panel, cx, 1), "Keep this draft");
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).config.project_instructions(TARGET_ID)),
            "Ship it"
        );

        click(cx, "project-instructions-save-0");
        let (retry, payload) = expect_any_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["setProjectInstructions"]["projectId"],
            TARGET_ID
        );
        assert_eq!(
            payload["patch"]["setProjectInstructions"]["instructions"],
            "Run smoke tests"
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({})), cx);
            });
        });
        draw(cx);
        assert_eq!(instruction_value(&panel, cx, 0), "  Run smoke tests  ");
        assert!(cx.debug_bounds("project-instructions-save-0").is_some());

        answer(&panel, cx, retry, json!({"projectSettingsOverrides": {}}));
        draw(cx);
        assert!(cx.debug_bounds("project-settings-error").is_some());
        assert_eq!(instruction_value(&panel, cx, 0), "  Run smoke tests  ");
        assert_eq!(instruction_value(&panel, cx, 1), "Keep this draft");

        click(cx, "project-instructions-save-0");
        let (confirmed, _) = expect_any_call(&calls, Call::UpdateSettings);
        answer(
            &panel,
            cx,
            confirmed,
            json!({"projectSettingsOverrides": {
                (TARGET_ID): {"projectInstructions": "Run smoke tests"}
            }}),
        );
        draw(cx);
        assert_eq!(instruction_value(&panel, cx, 0), "Run smoke tests");
        assert!(cx.debug_bounds("project-instructions-save-0").is_none());
        assert!(cx.debug_bounds("project-settings-error").is_none());
        assert_eq!(instruction_value(&panel, cx, 1), "Keep this draft");
        assert!(cx.debug_bounds("project-instructions-save-1").is_some());
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).config.project_instructions(OTHER_ID)),
            ""
        );
        assert!(
            cx.update(|_, cx| {
                panel
                    .read(cx)
                    .config
                    .effective(Field::Scripts, &[TARGET_ID.to_owned()], true)
            })
            .as_array()
            .is_some_and(|scripts| !scripts.is_empty())
        );

        set_instruction(&panel, cx, 0, "   ");
        click(cx, "project-instructions-save-0");
        let (clear, payload) = expect_any_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["setProjectInstructions"]["instructions"],
            Value::Null
        );
        answer(&panel, cx, clear, json!({"projectSettingsOverrides": {}}));
        draw(cx);
        assert_eq!(instruction_value(&panel, cx, 0), "");
        assert!(cx.debug_bounds("project-instructions-save-0").is_none());
        assert_eq!(instruction_value(&panel, cx, 1), "Keep this draft");

        let too_long = "a".repeat(model::MAX_PROJECT_INSTRUCTIONS_LENGTH + 1);
        set_instruction(&panel, cx, 0, &too_long);
        assert_eq!(
            instruction_value(&panel, cx, 0).encode_utf16().count(),
            model::MAX_PROJECT_INSTRUCTIONS_LENGTH
        );
        click(cx, "project-instructions-save-0");
        let (_, payload) = expect_any_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["setProjectInstructions"]["instructions"]
                .as_str()
                .expect("instructions")
                .encode_utf16()
                .count(),
            model::MAX_PROJECT_INSTRUCTIONS_LENGTH
        );
        assert_eq!(instruction_value(&panel, cx, 1), "Keep this draft");
    }

    #[gpui::test]
    fn project_instructions_follow_each_checkout_and_stay_read_only_without_settings_write(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment_id = "linked-instructions";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read"]),
            true,
        );
        resize(cx);
        draw(cx);
        assert!(cx.debug_bounds("project-instructions-input-0").is_none());
        let (config_token, _) = expect_call(&linked_calls, Call::GetConfig);
        let mut settings = linked_config_json();
        settings["projectSettingsOverrides"][LINKED_TARGET_ID]["projectInstructions"] =
            json!("On the server");
        answer(
            &panel,
            cx,
            config_token,
            json!({
                "settings": settings,
                "environment": {"capabilities": {"projectCoordinator": true}}
            }),
        );
        draw(cx);

        assert!(cx.debug_bounds("project-instructions-input-0").is_some());
        assert!(cx.debug_bounds("project-instructions-save-0").is_none());
        assert_eq!(instruction_value(&panel, cx, 0), "On the server");
        assert_eq!(instruction_value(&panel, cx, 1), "");
        set_instruction(&panel, cx, 0, "Local edit");
        draw(cx);
        assert!(cx.debug_bounds("project-instructions-save-0").is_none());
        assert!(!has_call(&linked_calls, Call::UpdateSettings));
        assert_eq!(instruction_value(&panel, cx, 0), "On the server");

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config.set_project_coordinator(true);
                cx.notify();
            });
        });
        set_search(
            &panel,
            cx,
            ScopeSearch {
                project: Some("repo".to_owned()),
                machine: None,
            },
        );
        draw(cx);
        assert!(cx.debug_bounds("project-instructions-input-0").is_some());
        assert!(cx.debug_bounds("project-instructions-save-0").is_none());
        assert!(cx.debug_bounds("project-instructions-input-2").is_some());
        assert!(cx.debug_bounds("project-instructions-save-2").is_none());
        assert_eq!(instruction_value(&panel, cx, 2), "On the server");

        set_instruction(&panel, cx, 0, "  Primary note  ");
        assert!(cx.debug_bounds("project-instructions-save-0").is_some());
        click(cx, "project-instructions-save-0");
        let (_, payload) = expect_any_call(&primary_calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["setProjectInstructions"],
            json!({"projectId": TARGET_ID, "instructions": "Primary note"})
        );
        assert!(!has_call(&linked_calls, Call::UpdateSettings));
        assert_eq!(instruction_value(&panel, cx, 2), "On the server");
        crate::environments::set_sender_for_test(environment_id, None);
    }

    fn project_mutates(calls: &async_channel::Receiver<Action>) -> Vec<(u64, Value)> {
        take_calls(calls)
            .into_iter()
            .filter_map(|(token, call, payload)| {
                (call == Call::ProjectsMutate).then_some((token, payload))
            })
            .collect()
    }

    fn shell_project(
        id: &str,
        title: &str,
        root: &str,
        created: &str,
        updated: &str,
    ) -> crate::wire::Project {
        let mut value: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/shell-snapshot.json"))
                .expect("shell snapshot");
        let mut project = value["snapshot"]["projects"][0].take();
        project["id"] = id.into();
        project["title"] = title.into();
        project["workspaceRoot"] = root.into();
        project["createdAt"] = created.into();
        project["updatedAt"] = updated.into();
        project["archivedAt"] = Value::Null;
        project["pinnedAt"] = Value::Null;
        project["repositoryIdentity"] = Value::Null;
        serde_json::from_value(project).expect("project decodes")
    }

    fn scratch_catalog(root: &str) -> Catalog {
        Catalog::decode(json!({
            "providers": [],
            "settings": {},
            "scratchWorkspaceRoot": format!("{root}/"),
        }))
        .expect("config decodes")
    }

    fn operate() -> PermissionState {
        grants(&["orchestration:read", "orchestration:operate"])
    }

    fn install_scope(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::App,
        entries: Vec<ProjectEntry>,
        catalog: Option<Catalog>,
        linked: Option<(&str, Vec<ProjectEntry>)>,
        permission: PermissionState,
    ) {
        let mut environment_projects = HashMap::from([("primary".to_owned(), entries.clone())]);
        let mut environments = vec![environment("primary", "Primary", permission.clone())];
        let mut projects = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for entry in entries.iter().filter(|entry| !entry.scratch) {
            let key = entry.scope_key().to_owned();
            if seen.insert(key.clone()) {
                projects.push(crate::settings_labs::Project {
                    key,
                    name: entry.title.clone(),
                    root: entry.root.clone(),
                    icon: entry.icon.clone(),
                    archived: entry.archived,
                    environments: vec!["primary".to_owned()],
                });
            }
        }
        if let Some((id, linked_entries)) = linked {
            environment_projects.insert(id.to_owned(), linked_entries.clone());
            environments.push(Environment {
                machine: MachineKind::Laptop,
                writable: false,
                ..environment(id, "Linked", permission)
            });
            for entry in linked_entries.iter().filter(|entry| !entry.scratch) {
                let key = entry.scope_key().to_owned();
                if let Some(project) = projects.iter_mut().find(|project| project.key == key) {
                    project.environments.push(id.to_owned());
                } else {
                    projects.push(crate::settings_labs::Project {
                        key,
                        name: entry.title.clone(),
                        root: entry.root.clone(),
                        icon: entry.icon.clone(),
                        archived: entry.archived,
                        environments: vec![id.to_owned()],
                    });
                }
            }
        }
        panel.update(cx, |panel, cx| {
            panel.set_data(
                ProjectsData {
                    live: entries
                        .iter()
                        .filter(|entry| !entry.archived)
                        .cloned()
                        .collect(),
                    archived: Vec::new(),
                    can_organize: true,
                    environment: "Primary".to_owned(),
                    environment_id: "primary".to_owned(),
                    machine: MachineKind::Desktop,
                    thread_projects: Vec::new(),
                    config: SourceControlConfig::default(),
                    catalog,
                    keybindings: Keybindings::default(),
                    environment_projects,
                },
                cx,
            );
        });
        let scope = panel.read(cx).scope.clone();
        scope.update(cx, |scope, cx| {
            scope.set_data(
                ScopeData {
                    ready: true,
                    environments,
                    projects,
                },
                cx,
            );
        });
    }

    #[gpui::test]
    fn renamed_scratch_from_shell_config_resets_without_rewriting_on_blur(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = "/home/me/.t3/userdata/scratch";
        let projects = [
            shell_project(
                "scratch-old",
                "No project",
                root,
                "2026-01-01T00:00:00.000Z",
                "2026-01-01T00:00:00.000Z",
            ),
            shell_project(
                "scratch-new",
                "Notes",
                root,
                "2026-01-02T00:00:00.000Z",
                "2026-02-01T00:00:00.000Z",
            ),
            shell_project(
                "folder-scratch",
                "scratch",
                "/work/scratch",
                "2026-01-01T00:00:00.000Z",
                "2026-01-01T00:00:00.000Z",
            ),
            shell_project(
                "scratch-legacy",
                "No project",
                "/tmp/legacy/scratch",
                "2026-01-01T00:00:00.000Z",
                "2026-01-01T00:00:00.000Z",
            ),
        ];
        let entries = build_entries(&projects, []);
        let renamed = entries
            .iter()
            .find(|entry| {
                entry
                    .members
                    .iter()
                    .any(|member| member.id == "scratch-new")
            })
            .expect("renamed scratch group")
            .clone();
        let folder = entries
            .iter()
            .find(|entry| entry.id == "folder-scratch")
            .expect("regular scratch folder")
            .clone();
        assert!(!renamed.scratch);
        assert!(renamed.members.iter().any(|member| !member.is_scratch));
        assert!(
            entries
                .iter()
                .any(|entry| entry.id == "scratch-legacy" && entry.scratch)
        );
        assert!(!folder.scratch);
        let scoped = scope_data(
            "env-1",
            "Primary",
            MachineKind::Desktop,
            "http://127.0.0.1:13773",
            &entries,
            &[],
            &HashMap::from([("env-1".to_owned(), operate())]),
        );
        let listed: Vec<_> = scoped
            .projects
            .iter()
            .map(|project| project.key.as_str())
            .collect();
        assert!(listed.contains(&renamed.scope_key()));
        assert!(listed.contains(&folder.scope_key()));
        assert!(
            entries
                .iter()
                .filter(|entry| entry.scratch)
                .all(|entry| { !listed.contains(&entry.scope_key()) })
        );

        let (panel, calls, ref mut cx) = panel(cx);
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            install_scope(&panel, cx, entries, None, None, operate());
            scope.update(cx, |scope, cx| {
                scope.set_data(scoped.clone(), cx);
                scope.select_project(renamed.scope_key(), cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("project-name-reset").is_none());
        let _ = take_calls(&calls);

        cx.update(|_, cx| {
            install_scope(
                &panel,
                cx,
                build_entries(&projects, []),
                Some(scratch_catalog(root)),
                None,
                operate(),
            );
            scope.update(cx, |scope, cx| {
                scope.set_data(scoped.clone(), cx);
                scope.select_project(renamed.scope_key(), cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("project-name-reset").is_some());

        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| scope.select_project(folder.scope_key(), cx));
        });
        draw(cx);
        assert!(cx.debug_bounds("project-name-reset").is_none());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.select_project(renamed.scope_key(), cx)
            });
        });
        draw(cx);
        let _ = take_calls(&calls);

        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission("primary", grants(&["orchestration:read"]), cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("project-name-reset").is_none());
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.reset_scratch_title(window, cx));
        });
        assert!(project_mutates(&calls).is_empty());

        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission("primary", operate(), cx);
            });
        });
        draw(cx);
        let name = cx.update(|_, cx| panel.read(cx).name.clone());
        cx.update(|window, cx| {
            window.focus(&name.read(cx).focus_handle(cx), cx);
            name.update(cx, |state, cx| state.set_value("Draft", window, cx));
        });
        draw(cx);
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| scope.select_project(folder.scope_key(), cx));
        });
        draw(cx);
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked_with_frame();
        assert!(project_mutates(&calls).is_empty());
        assert_ne!(
            cx.update(|_, cx| panel.read(cx).name.read(cx).value().to_string()),
            "Draft"
        );

        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.select_project(renamed.scope_key(), cx)
            });
        });
        draw(cx);
        let point = cx
            .debug_bounds("project-name-reset")
            .expect("reset")
            .center();
        cx.update(|window, cx| {
            window.focus(&name.read(cx).focus_handle(cx), cx);
            name.update(cx, |state, cx| state.set_value("Side", window, cx));
        });
        cx.simulate_mouse_down(point, gpui::MouseButton::Right, gpui::Modifiers::default());
        cx.simulate_mouse_up(point, gpui::MouseButton::Right, gpui::Modifiers::default());
        cx.run_until_parked();
        let side = project_mutates(&calls);
        assert!(side.iter().all(|(_, payload)| payload["title"] == "Side"));
        for (token, _) in side {
            answer(&panel, cx, token, json!({}));
        }

        cx.update(|window, cx| {
            window.focus(&name.read(cx).focus_handle(cx), cx);
            name.update(cx, |state, cx| state.set_value("Temporary", window, cx));
        });
        cx.simulate_mouse_down(point, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_up(
            point + gpui::point(px(400.), px(400.)),
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        cx.run_until_parked();
        assert!(project_mutates(&calls).is_empty());
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).name.read(cx).value().to_string()),
            "Temporary"
        );
        cx.update(|window, cx| {
            window.focus(&name.read(cx).focus_handle(cx), cx);
            window.blur(cx);
        });
        cx.run_until_parked();
        for (token, payload) in project_mutates(&calls) {
            assert_eq!(payload["title"], "Temporary");
            answer(&panel, cx, token, json!({}));
        }

        click(cx, "project-name-reset");
        let reset = project_mutates(&calls);
        assert_eq!(reset.len(), 2);
        let mut ids: Vec<&str> = reset
            .iter()
            .map(|(_, payload)| {
                assert_eq!(payload["type"], "project.update");
                assert_eq!(payload["title"], "No project");
                payload["projectId"].as_str().unwrap()
            })
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, ["scratch-new", "scratch-old"]);
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked_with_frame();
        assert!(project_mutates(&calls).is_empty());
        for (token, _) in &reset {
            fail(&panel, cx, *token);
        }
        draw(cx);
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.pending.is_empty()
                && panel.name_reset_guard.is_none()
                && panel
                    .error
                    .as_deref()
                    .is_some_and(|error| error.starts_with("Failed to rename project"))
                && panel.name.read(cx).value() == "Notes"
        }));

        click(cx, "project-name-reset");
        let reset = project_mutates(&calls);
        assert_eq!(reset.len(), 2);
        for (token, _) in reset {
            answer(&panel, cx, token, json!({}));
        }
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).name.read(cx).value().to_string()),
            "No project"
        );
        cx.update(|window, cx| {
            name.update(cx, |state, cx| state.set_value("Notes", window, cx));
            window.focus(&name.read(cx).focus_handle(cx), cx);
        });
        draw(cx);
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked_with_frame();
        assert!(project_mutates(&calls).is_empty());
        assert!(cx.update(|_, cx| {
            panel
                .read(cx)
                .name_reset_guard
                .as_ref()
                .is_some_and(|guard| guard.project.as_deref() == Some(renamed.scope_key()))
        }));
    }

    #[gpui::test]
    fn linked_scratch_reset_uses_the_linked_sender_and_project(cx: &mut gpui::TestAppContext) {
        let linked_id = "linked-scratch-host";
        let root = "/srv/linked/userdata/scratch";
        let projects = [
            shell_project(
                "linked-scratch-id",
                "Field notes",
                root,
                "2026-01-02T00:00:00.000Z",
                "2026-02-01T00:00:00.000Z",
            ),
            shell_project(
                "linked-folder",
                "scratch",
                "/srv/scratch",
                "2026-01-01T00:00:00.000Z",
                "2026-01-01T00:00:00.000Z",
            ),
        ];
        let linked_entries = build_entries(&projects, []);
        let renamed = linked_entries
            .iter()
            .find(|entry| entry.id == "linked-scratch-id")
            .expect("linked scratch")
            .clone();
        let folder = linked_entries
            .iter()
            .find(|entry| entry.id == "linked-folder")
            .expect("linked folder")
            .clone();
        assert!(!renamed.scratch && !folder.scratch);
        let linked_scope = scope_data(
            "env-1",
            "Primary",
            MachineKind::Desktop,
            "http://127.0.0.1:13773",
            &[],
            &[crate::projects::EnvironmentProjects {
                id: linked_id.to_owned(),
                label: "Linked".to_owned(),
                url: "http://linked.example:13774".to_owned(),
                connected: true,
                machine: MachineKind::Laptop,
                projects: linked_entries.clone(),
                thread_titles: Default::default(),
                notification_activities: Vec::new(),
                project_scripts: Default::default(),
                thread_scopes: Default::default(),
                relationships: Default::default(),
                thread_groups: false,
                thread_groups_supported: false,
                rows: Vec::new(),
                group_threads: Default::default(),
                side_threads: Default::default(),
            }],
            &HashMap::from([
                ("env-1".to_owned(), operate()),
                (linked_id.to_owned(), operate()),
            ]),
        );
        assert!(
            linked_scope
                .projects
                .iter()
                .any(|project| project.key == renamed.scope_key())
        );
        assert!(
            linked_scope
                .projects
                .iter()
                .any(|project| project.key == folder.scope_key())
        );

        let (actions, primary_calls) = async_channel::unbounded();
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked_id, Some(linked_actions));
        cx.update(gpui_component::init);
        let (host, ref mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| ScopeBar::new(window, cx));
            Host(cx.new(|cx| ProjectsPanel::new(actions.clone(), scope, window, cx)))
        });
        let panel = cx.update(|_, cx| host.read(cx).0.clone());
        cx.update(|_, cx| {
            install_scope(
                &panel,
                cx,
                Vec::new(),
                Some(scratch_catalog("/home/me/.t3/userdata/scratch")),
                Some((linked_id, linked_entries)),
                operate(),
            );
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |scope, cx| {
                scope.set_data(linked_scope, cx);
                scope.set_search_for_test(
                    ScopeSearch {
                        project: Some(renamed.scope_key().to_owned()),
                        machine: Some(linked_id.to_owned()),
                    },
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("project-name-reset").is_none());
        let (token, _) = expect_any_call(&linked_calls, Call::GetConfig);
        assert!(project_mutates(&primary_calls).is_empty());
        answer(
            &panel,
            cx,
            token,
            json!({
                "providers": [],
                "settings": {},
                "scratchWorkspaceRoot": format!("{root}/"),
            }),
        );
        draw(cx);
        assert!(cx.debug_bounds("project-name-reset").is_some());

        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| scope.select_project(folder.scope_key(), cx));
        });
        draw(cx);
        assert!(cx.debug_bounds("project-name-reset").is_none());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.select_project(renamed.scope_key(), cx)
            });
        });
        draw(cx);
        let _ = take_calls(&linked_calls);
        let _ = take_calls(&primary_calls);

        click(cx, "project-name-reset");
        let reset = project_mutates(&linked_calls);
        assert_eq!(reset.len(), 1);
        assert_eq!(reset[0].1["type"], "project.update");
        assert_eq!(reset[0].1["projectId"], "linked-scratch-id");
        assert_eq!(reset[0].1["title"], "No project");
        assert!(project_mutates(&primary_calls).is_empty());
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        assert!(project_mutates(&linked_calls).is_empty());

        fail(&panel, cx, reset[0].0);
        draw(cx);
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.pending.is_empty()
                && panel.name_reset_guard.is_none()
                && panel
                    .error
                    .as_deref()
                    .is_some_and(|error| error.starts_with("Failed to rename project"))
                && panel.name.read(cx).value() == "Field notes"
        }));

        click(cx, "project-name-reset");
        let reset = project_mutates(&linked_calls);
        assert_eq!(reset.len(), 1);
        assert_eq!(reset[0].1["projectId"], "linked-scratch-id");
        answer(&panel, cx, reset[0].0, json!({}));
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).name.read(cx).value().to_string()),
            "No project"
        );
        let name = cx.update(|_, cx| panel.read(cx).name.clone());
        cx.update(|window, cx| {
            name.update(cx, |state, cx| state.set_value("Field notes", window, cx));
            window.focus(&name.read(cx).focus_handle(cx), cx);
        });
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        assert!(project_mutates(&linked_calls).is_empty());
        assert!(project_mutates(&primary_calls).is_empty());
        crate::environments::set_sender_for_test(linked_id, None);
    }

    fn listen(
        panel: &Entity<ProjectsPanel>,
        cx: &mut gpui::VisualTestContext,
    ) -> async_channel::Receiver<ProjectsEvent> {
        let (events, received) = async_channel::unbounded();
        cx.update(|_, cx| {
            cx.subscribe(panel, move |_, event: &ProjectsEvent, _| {
                let _ = events.try_send(event.clone());
            })
            .detach();
        });
        received
    }

    fn conversation_payloads(calls: &async_channel::Receiver<Action>) -> Vec<Value> {
        take_calls(calls)
            .into_iter()
            .filter(|(_, call, _)| *call == Call::OpenProjectCoordinator)
            .map(|(_, _, payload)| payload)
            .collect()
    }

    #[gpui::test]
    fn open_project_conversation_scopes_the_request_and_reports_pending_failure_and_the_thread(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx);
        resize(cx);
        draw(cx);
        let _ = expect_call(&calls, Call::ReadFile);
        assert!(cx.debug_bounds("project-conversation-0").is_none());
        assert!(cx.debug_bounds("project-instructions-input-0").is_none());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config.set_project_coordinator(true);
                cx.notify();
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("project-conversation-0").is_some());
        assert!(cx.debug_bounds("project-conversation-1").is_some());
        assert!(cx.debug_bounds("project-instructions-input-0").is_some());
        assert!(cx.debug_bounds("project-instructions-input-1").is_some());

        let received = listen(&panel, cx);
        click(cx, "project-conversation-0");
        assert!(conversation_payloads(&calls).is_empty());
        assert!(received.try_recv().is_err());

        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(
                    "primary",
                    grants(&["orchestration:operate", "settings:write"]),
                    cx,
                );
            });
        });
        draw(cx);

        click(cx, "project-conversation-0");
        let (first, payload) = expect_any_call(&calls, Call::OpenProjectCoordinator);
        assert_eq!(payload, json!({ "projectId": TARGET_ID }));
        assert!(cx.debug_bounds("project-conversation-pending-0").is_some());
        assert!(cx.debug_bounds("project-conversation-0").is_none());
        assert!(cx.debug_bounds("project-instructions-input-0").is_some());
        click(cx, "project-conversation-pending-0");
        assert!(conversation_payloads(&calls).is_empty());

        click(cx, "project-conversation-1");
        let (second, payload) = expect_any_call(&calls, Call::OpenProjectCoordinator);
        assert_eq!(payload, json!({ "projectId": OTHER_ID }));
        assert!(cx.debug_bounds("project-conversation-pending-1").is_some());

        fail_with(&panel, cx, first, "offline");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).error.clone()).as_deref(),
            Some("Could not open project conversation: offline")
        );
        assert!(received.try_recv().is_err());
        assert!(cx.debug_bounds("project-conversation-0").is_some());
        assert!(cx.debug_bounds("project-conversation-pending-0").is_none());
        assert!(cx.debug_bounds("project-conversation-pending-1").is_some());

        answer(&panel, cx, second, json!({ "threadId": "thread-other" }));
        draw(cx);
        assert_eq!(
            received.try_recv().expect("other checkout navigation"),
            ProjectsEvent::OpenConversation {
                environment: "primary".to_owned(),
                thread_id: "thread-other".to_owned(),
            }
        );
        assert!(received.try_recv().is_err());
        assert!(cx.update(|_, cx| panel.read(cx).error.is_none()));

        click(cx, "project-conversation-0");
        let (retry, payload) = expect_any_call(&calls, Call::OpenProjectCoordinator);
        assert_eq!(payload, json!({ "projectId": TARGET_ID }));
        answer(&panel, cx, retry, json!({ "threadId": "" }));
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).error.clone()).as_deref(),
            Some("Could not open project conversation: the server did not return a thread")
        );
        assert!(received.try_recv().is_err());

        click(cx, "project-conversation-0");
        let (retry, _) = expect_any_call(&calls, Call::OpenProjectCoordinator);
        answer(&panel, cx, retry, json!({ "threadId": "thread-target" }));
        draw(cx);
        assert_eq!(
            received.try_recv().expect("target checkout navigation"),
            ProjectsEvent::OpenConversation {
                environment: "primary".to_owned(),
                thread_id: "thread-target".to_owned(),
            }
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .environment_projects
                    .get_mut("primary")
                    .expect("primary projects")
                    .iter_mut()
                    .find(|entry| entry.scope_key() == "repo")
                    .expect("repo")
                    .members[1]
                    .archived = true;
                cx.notify();
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("project-conversation-1").is_none());
        assert!(cx.debug_bounds("project-conversation-pending-1").is_none());
        assert!(cx.debug_bounds("project-conversation-0").is_some());
        assert!(cx.debug_bounds("project-instructions-input-0").is_some());
        assert!(cx.debug_bounds("project-instructions-input-1").is_some());

        click(cx, "project-conversation-0");
        let (revoked, _) = expect_any_call(&calls, Call::OpenProjectCoordinator);
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission("primary", grants(&["orchestration:read"]), cx);
            });
        });
        answer(&panel, cx, revoked, json!({ "threadId": "thread-revoked" }));
        assert!(received.try_recv().is_err());
    }

    #[gpui::test]
    fn open_project_conversation_dispatches_on_the_linked_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let environment_id = "linked-conversation";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "orchestration:operate"]),
            true,
        );
        resize(cx);
        draw(cx);
        let (config_token, _) = expect_any_call(&linked_calls, Call::GetConfig);
        answer(
            &panel,
            cx,
            config_token,
            json!({
                "settings": linked_config_json(),
                "environment": {"capabilities": {"projectCoordinator": true}}
            }),
        );
        draw(cx);
        assert!(cx.debug_bounds("project-conversation-0").is_some());
        assert!(cx.debug_bounds("project-instructions-input-0").is_some());
        assert!(cx.debug_bounds("project-instructions-input-1").is_some());

        let received = listen(&panel, cx);
        click(cx, "project-conversation-0");
        let (token, payload) = expect_any_call(&linked_calls, Call::OpenProjectCoordinator);
        assert_eq!(payload, json!({ "projectId": LINKED_TARGET_ID }));
        assert!(conversation_payloads(&primary_calls).is_empty());
        assert!(cx.debug_bounds("project-conversation-pending-0").is_some());
        click(cx, "project-conversation-pending-0");
        assert!(conversation_payloads(&linked_calls).is_empty());
        assert!(conversation_payloads(&primary_calls).is_empty());

        fail_with(&panel, cx, token, "denied");
        draw(cx);
        assert!(received.try_recv().is_err());
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).error.clone()).as_deref(),
            Some("Could not open project conversation: denied")
        );
        assert!(conversation_payloads(&primary_calls).is_empty());

        click(cx, "project-conversation-0");
        let (token, payload) = expect_any_call(&linked_calls, Call::OpenProjectCoordinator);
        assert_eq!(payload, json!({ "projectId": LINKED_TARGET_ID }));
        assert!(conversation_payloads(&primary_calls).is_empty());
        answer(&panel, cx, token, json!({ "threadId": "thread-linked" }));
        draw(cx);
        assert_eq!(
            received.try_recv().expect("linked navigation"),
            ProjectsEvent::OpenConversation {
                environment: environment_id.to_owned(),
                thread_id: "thread-linked".to_owned(),
            }
        );
        assert!(received.try_recv().is_err());
        assert!(conversation_payloads(&primary_calls).is_empty());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    fn grant_primary_operate(panel: &Entity<ProjectsPanel>, cx: &mut gpui::VisualTestContext) {
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission("primary", grants(&["orchestration:operate"]), cx);
            });
        });
    }

    fn assert_icon_update(payload: &Value, project_id: &str, icon: Value) {
        assert_eq!(payload["type"], "project.update");
        assert_eq!(payload["projectId"], project_id);
        assert!(
            payload["commandId"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
        );
        assert!(payload["faviconPath"].is_null());
        assert_eq!(payload["projectIcon"], icon);
        assert_eq!(payload.as_object().expect("object").len(), 5, "{payload}");
    }

    #[gpui::test]
    fn choosing_an_icon_updates_every_scoped_checkout_and_a_failure_settles(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx);
        grant_primary_operate(&panel, cx);
        draw(cx);
        let _ = take_calls(&calls);

        click(cx, "project-icon-choose");
        assert!(cx.debug_bounds("project-icon-save").is_some());
        click(cx, "project-icon-cancel");
        assert!(cx.debug_bounds("project-icon-save").is_none());
        assert!(project_mutates(&calls).is_empty());

        click(cx, "project-icon-choose");
        click(cx, "project-icon-option-terminal");
        click(cx, "project-icon-color-red");
        click(cx, "project-icon-save");
        assert!(cx.debug_bounds("project-icon-save").is_none());
        assert_eq!(cx.update(|_, cx| panel.read(cx).pending.len()), 2);

        let updates = project_mutates(&calls);
        assert_eq!(updates.len(), 2);
        let icon = json!({"kind": "lucide", "name": "terminal", "color": "red"});
        let mut ids = Vec::new();
        for (_, payload) in &updates {
            let id = payload["projectId"].as_str().expect("project id");
            ids.push(id);
            assert_icon_update(payload, id, icon.clone());
        }
        ids.sort_unstable();
        assert_eq!(ids, vec![OTHER_ID, TARGET_ID]);

        fail(&panel, cx, updates[0].0);
        fail(&panel, cx, updates[1].0);
        draw(cx);
        assert!(cx.debug_bounds("project-settings-error").is_some());
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.pending.is_empty()
                && panel
                    .error
                    .as_ref()
                    .is_some_and(|error| error.starts_with("Failed to update project icon:"))
        }));
        click(cx, "project-icon-choose");
        assert!(cx.debug_bounds("project-icon-save").is_some());
    }

    #[gpui::test]
    fn resetting_an_icon_clears_every_scoped_checkout(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx);
        grant_primary_operate(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let mut entry = panel.environment_projects["primary"][0].clone();
                entry.members[0].icon = Some("rocket \u{b7} sky".to_owned());
                entry.members[0].favicon_path = Some("icon.svg".to_owned());
                panel
                    .environment_projects
                    .insert("primary".to_owned(), vec![entry]);
                cx.notify();
            });
        });
        draw(cx);
        let _ = take_calls(&calls);
        click(cx, "project-icon-reset");
        let updates = project_mutates(&calls);
        assert_eq!(updates.len(), 2);
        for (_, payload) in &updates {
            let id = payload["projectId"].as_str().expect("project id");
            assert!(id == TARGET_ID || id == OTHER_ID);
            assert_icon_update(payload, id, Value::Null);
        }
    }

    #[gpui::test]
    fn a_linked_icon_choice_updates_only_that_connection(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-icon";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:operate"]),
            true,
        );
        resize(cx);
        draw(cx);
        let _ = take_calls(&primary_calls);
        let _ = take_calls(&linked_calls);
        assert!(
            cx.update(|_, cx| panel.read(cx).can_edit_group(cx)),
            "linked operate permission did not enable the icon row"
        );

        click(cx, "project-icon-choose");
        assert!(
            cx.update(|_, cx| panel.read(cx).icon_picker.is_some()),
            "choose icon did not open the picker"
        );
        click(cx, "project-icon-mode-emoji");
        click(cx, "project-icon-emoji-2");
        click(cx, "project-icon-save");

        let updates = project_mutates(&linked_calls);
        assert_eq!(updates.len(), 2);
        let icon = json!({"kind": "emoji", "emoji": "\u{1f680}"});
        let mut ids = Vec::new();
        for (_, payload) in &updates {
            let id = payload["projectId"].as_str().expect("project id");
            ids.push(id);
            assert_icon_update(payload, id, icon.clone());
        }
        ids.sort_unstable();
        assert_eq!(ids, vec![LINKED_OTHER_ID, LINKED_TARGET_ID]);
        assert!(project_mutates(&primary_calls).is_empty());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn a_read_only_linked_project_cannot_choose_an_icon(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-icon-readonly";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "linked-only",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        draw(cx);
        let _ = take_calls(&primary_calls);
        let _ = take_calls(&linked_calls);

        assert!(cx.debug_bounds("project-icon-choose").is_some());
        assert!(!cx.update(|_, cx| { panel.read(cx).can_edit_group(cx) }));
        click(cx, "project-icon-choose");
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.open_icon_picker(window, cx));
        });
        assert!(cx.update(|_, cx| panel.read(cx).icon_picker.is_none()));
        assert!(cx.debug_bounds("project-icon-save").is_none());
        assert!(project_mutates(&linked_calls).is_empty());
        assert!(project_mutates(&primary_calls).is_empty());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn choose_file_reads_the_image_then_updates_every_checkout(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx);
        resize(cx);
        cx.update(|_, cx| {
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(
                    "primary",
                    grants(&["orchestration:operate", "filesystem:read"]),
                    cx,
                );
            });
        });
        draw(cx);
        let _ = take_calls(&calls);

        click(cx, "project-file-choose");
        let (search, payload) = expect_any_call(&calls, Call::SearchEntries);
        assert_eq!(
            payload,
            json!({
                "cwd": "/work/target",
                "query": "",
                "limit": 200,
                "kind": "file",
                "imageOnly": true,
            })
        );
        answer(
            &panel,
            cx,
            search,
            json!({
                "entries": [
                    { "path": "notes.txt", "kind": "file" },
                    { "path": "public/icon.png", "kind": "file" },
                    { "path": "src", "kind": "directory" }
                ],
                "truncated": false
            }),
        );
        draw(cx);
        assert!(cx.debug_bounds("project-file-entry-0").is_some());
        assert!(cx.debug_bounds("project-file-entry-1").is_none());

        click(cx, "project-file-entry-0");
        let (read, payload) = expect_any_call(&calls, Call::GetMetadata);
        assert_eq!(
            payload,
            json!({ "paths": ["/work/target/public/icon.png"] })
        );
        assert!(project_mutates(&calls).is_empty());
        answer(
            &panel,
            cx,
            read,
            json!({ "entries": [{ "kind": "file", "byteLength": 32, "mimeType": "image/png" }] }),
        );
        draw(cx);
        assert!(cx.debug_bounds("project-file-picker").is_none());

        let updates = project_mutates(&calls);
        assert_eq!(updates.len(), 2);
        for (index, project_id) in [TARGET_ID, OTHER_ID].into_iter().enumerate() {
            assert_eq!(updates[index].1["type"], "project.update");
            assert_eq!(updates[index].1["projectId"], project_id);
            assert_eq!(updates[index].1["faviconPath"], "public/icon.png");
            assert!(updates[index].1["projectIcon"].is_null());
            assert!(updates[index].1.get("title").is_none());
        }
        answer(&panel, cx, updates[0].0, json!({}));
        fail(&panel, cx, updates[1].0);
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).error.clone()).as_deref(),
            Some("Failed to update project icon: offline")
        );
    }

    #[gpui::test]
    fn native_file_selection_validates_on_the_local_owner_before_saving(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, calls, ref mut cx) = panel(cx);
        resize(cx);
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        let editable = grants(&["orchestration:operate", "filesystem:read"]);
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission("primary", editable.clone(), cx)
            });
        });
        draw(cx);
        click(cx, "project-file-choose");
        let (search, _) = expect_any_call(&calls, Call::SearchEntries);
        answer(&panel, cx, search, json!({"entries": []}));
        draw(cx);

        assert!(cx.debug_bounds("project-file-native").is_none());
        panel.update(cx, |panel, cx| {
            panel.local_server_managed = true;
            cx.notify();
        });

        let respond = |cx: &mut gpui::VisualTestContext, path: Option<&'static str>| {
            assert!(cx.platform().did_prompt_for_paths());
            cx.platform().simulate_path_prompt_response(move |options| {
                assert!(options.files && !options.directories && !options.multiple);
                path.map(|path| vec![path.into()])
            });
            draw(cx);
        };
        click(cx, "project-file-native");
        respond(cx, None);
        assert!(!has_call(&calls, Call::GetMetadata));
        click(cx, "project-file-native");
        respond(cx, Some("/fixture/external.txt"));
        assert!(!has_call(&calls, Call::GetMetadata));
        assert!(cx.debug_bounds("project-file-picker-status").is_some());

        click(cx, "project-file-native");
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission("primary", grants(&["filesystem:read"]), cx)
            });
        });
        respond(cx, Some("/fixture/external.png"));
        assert!(!has_call(&calls, Call::GetMetadata));
        assert!(cx.debug_bounds("project-file-native").is_none());

        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission("primary", editable, cx)
            });
        });
        draw(cx);
        if cx.debug_bounds("project-file-picker").is_none() {
            click(cx, "project-file-choose");
            let (search, _) = expect_any_call(&calls, Call::SearchEntries);
            answer(&panel, cx, search, json!({"entries": []}));
            draw(cx);
        }
        click(cx, "project-file-native");
        respond(cx, Some("/fixture/external.png"));
        let (read, payload) = expect_any_call(&calls, Call::GetMetadata);
        assert_eq!(payload, json!({"paths": ["/fixture/external.png"]}));
        assert!(project_mutates(&calls).is_empty());
        answer(
            &panel,
            cx,
            read,
            json!({"entries": [{"kind": "file", "byteLength": 64, "mimeType": "image/png"}]}),
        );
        let writes = project_mutates(&calls);
        assert_eq!(writes.len(), 2);
        assert!(writes.iter().all(|(_, write)| {
            write["faviconPath"] == "/fixture/external.png" && write["projectIcon"].is_null()
        }));
    }

    #[gpui::test]
    fn choose_file_reports_type_and_size_without_saving(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            workspace_panel(cx, &["orchestration:operate", "filesystem:read"]);
        resize(cx);
        draw(cx);
        let _ = take_calls(&calls);
        click(cx, "project-file-choose");
        let (search, _) = expect_any_call(&calls, Call::SearchEntries);
        answer(
            &panel,
            cx,
            search,
            json!({ "entries": [{ "path": "icon.png", "kind": "file" }], "truncated": false }),
        );
        draw(cx);
        click(cx, "project-file-select");
        let (read, _) = expect_any_call(&calls, Call::GetMetadata);
        answer(
            &panel,
            cx,
            read,
            json!({ "entries": [{ "kind": "file", "byteLength": 4 * 1024 * 1024 + 1, "mimeType": "image/png" }] }),
        );
        draw(cx);
        assert!(cx.debug_bounds("project-file-picker").is_some());
        assert!(project_mutates(&calls).is_empty());
        assert_eq!(cx.update(|_, cx| panel.read(cx).error.clone()), None);
    }

    #[gpui::test]
    fn choose_file_needs_file_access_and_project_permission(cx: &mut gpui::TestAppContext) {
        let (_panel, calls, ref mut cx) = workspace_panel(cx, &["orchestration:operate"]);
        resize(cx);
        draw(cx);
        let _ = take_calls(&calls);
        click(cx, "project-file-choose");
        draw(cx);
        assert!(cx.debug_bounds("project-file-picker-status").is_some());
        assert!(!has_call(&calls, Call::SearchEntries));

        click(cx, "project-file-close");
        draw(cx);
        assert!(cx.debug_bounds("project-file-picker").is_none());

        let (_panel, calls, ref mut cx) = workspace_panel(cx, &["filesystem:read"]);
        resize(cx);
        draw(cx);
        let _ = take_calls(&calls);
        click(cx, "project-file-choose");
        assert!(!has_call(&calls, Call::SearchEntries));
        assert!(cx.debug_bounds("project-file-picker").is_none());
    }

    #[gpui::test]
    fn choose_file_on_a_remote_checkout_uses_that_environment(cx: &mut gpui::TestAppContext) {
        let environment_id = "linked-files";
        let (panel, primary_calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:operate", "filesystem:read"]),
            true,
        );
        resize(cx);
        draw(cx);
        let _ = take_calls(&linked_calls);
        let _ = take_calls(&primary_calls);

        click(cx, "project-file-choose");
        assert!(cx.debug_bounds("project-file-native").is_none());
        assert!(!cx.platform().did_prompt_for_paths());
        let (search, payload) = expect_any_call(&linked_calls, Call::SearchEntries);
        assert_eq!(payload["cwd"], "/srv/repo");
        assert_eq!(payload["imageOnly"], true);
        assert!(!has_call(&primary_calls, Call::SearchEntries));
        answer(
            &panel,
            cx,
            search,
            json!({ "entries": [{ "path": "brand/icon.svg", "kind": "file" }], "truncated": false }),
        );
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).file_picker_paths_for_test()),
            Some(vec!["brand/icon.svg".to_owned()])
        );
        click(cx, "project-file-select");
        let (read, payload) = expect_any_call(&linked_calls, Call::GetMetadata);
        assert_eq!(payload, json!({ "paths": ["/srv/repo/brand/icon.svg"] }));
        assert!(!has_call(&primary_calls, Call::GetMetadata));
        answer(
            &panel,
            cx,
            read,
            json!({ "entries": [{ "kind": "file", "byteLength": 8, "mimeType": "image/svg+xml" }] }),
        );
        let updates = project_mutates(&linked_calls);
        assert_eq!(updates.len(), 2);
        assert!(updates.iter().all(|(_, payload)| {
            payload["faviconPath"] == "brand/icon.svg" && payload["projectIcon"].is_null()
        }));
        assert!(project_mutates(&primary_calls).is_empty());
        for (token, _) in &updates {
            answer(&panel, cx, *token, json!({}));
        }
        draw(cx);

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inject_file_panel(vec!["/tmp/local.png".to_owned()], window, cx);
            });
        });
        draw(cx);
        click(cx, "project-file-select");
        draw(cx);
        assert!(cx.debug_bounds("project-file-picker-status").is_some());
        assert!(!has_call(&linked_calls, Call::GetMetadata));
        assert!(project_mutates(&linked_calls).is_empty());

        click(cx, "project-file-close");
        click(cx, "project-file-choose");
        let (search, _) = expect_any_call(&linked_calls, Call::SearchEntries);
        answer(
            &panel,
            cx,
            search,
            json!({ "entries": [{ "path": "/srv/repo/brand/icon.svg", "kind": "file" }] }),
        );
        draw(cx);
        click(cx, "project-file-select");
        let (read, payload) = expect_any_call(&linked_calls, Call::GetMetadata);
        assert_eq!(payload, json!({ "paths": ["/srv/repo/brand/icon.svg"] }));
        cx.update(|_, cx| {
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(environment_id, grants(&["filesystem:read"]), cx);
            });
        });
        answer(
            &panel,
            cx,
            read,
            json!({ "entries": [{ "kind": "file", "byteLength": 8, "mimeType": "image/svg+xml" }] }),
        );
        assert!(project_mutates(&linked_calls).is_empty());
        assert!(project_mutates(&primary_calls).is_empty());
        crate::environments::set_sender_for_test(environment_id, None);
    }

    #[gpui::test]
    fn welcome_row_opens_the_selected_environment_and_deselects_nothing(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, _calls, ref mut cx) = panel(cx);
        set_search(&panel, cx, ScopeSearch::default());
        draw(cx);

        assert!(cx.debug_bounds("projects-open-welcome").is_some());
        let events = listen(&panel, cx);
        click(cx, "projects-open-welcome");
        let event = events.try_recv().expect("OpenWelcome event");
        assert_eq!(
            event,
            ProjectsEvent::OpenWelcome {
                environment: "primary".to_owned(),
                label: "Primary".to_owned(),
            }
        );
        set_search(
            &panel,
            cx,
            ScopeSearch {
                project: Some("repo".into()),
                ..Default::default()
            },
        );
        draw(cx);
        assert!(cx.debug_bounds("projects-open-welcome").is_some());
    }

    #[gpui::test]
    fn choose_file_shows_a_search_failure(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) =
            workspace_panel(cx, &["orchestration:operate", "filesystem:read"]);
        resize(cx);
        draw(cx);
        let _ = take_calls(&calls);
        click(cx, "project-file-choose");
        let (search, _) = expect_any_call(&calls, Call::SearchEntries);
        fail(&panel, cx, search);
        draw(cx);
        assert!(cx.debug_bounds("project-file-picker-status").is_some());
        assert!(cx.debug_bounds("project-file-entry-0").is_none());
        assert!(project_mutates(&calls).is_empty());
    }

    fn project_model_catalog(default: &str, other: &str) -> Catalog {
        let mut models = vec![
            json!({"slug": default, "name": default, "isDefault": true}),
            json!({"slug": other, "name": other}),
        ];
        for model in &mut models {
            if model["slug"] == "shared" {
                model["capabilities"] = json!({"optionDescriptors": [
                    {"id": "reasoningEffort", "label": "Reasoning", "type": "select",
                     "promptInjectedValues": ["ultrathink"],
                     "options": [
                         {"id": "low", "label": "Low"}, {"id": "high", "label": "High", "isDefault": true},
                         {"id": "ultrathink", "label": "Ultrathink"}
                     ]},
                    {"id": "fastMode", "label": "Fast mode", "type": "boolean", "currentValue": false}
                ]});
            }
        }
        Catalog::decode(json!({
            "settings": {},
            "providers": [{"instanceId": "codex", "driver": "codex", "status": "ready",
                           "enabled": true, "installed": true, "models": models}]
        }))
        .unwrap()
    }

    #[gpui::test]
    fn project_model_traits_preserve_other_options_and_reset_to_the_inherited_model(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::super::model_chips::{ChipHost, Slot};

        let (panel, calls, ref mut cx) =
            workspace_panel(cx, &["orchestration:read", "settings:write"]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config = SourceControlConfig::from_settings(&json!({
                    "defaultModelSelection": {"instanceId": "codex", "model": "attached"},
                    "projectSettingsOverrides": {
                        TARGET_ID: {"defaultAutoPull": true, "defaultModelSelection": {"instanceId": "codex", "model": "shared",
                            "options": {"fastMode": true, "reasoningEffort": "high"}}}
                    }
                }));
                panel.chips.set_catalog(Some(project_model_catalog("shared", "attached")));
                cx.notify();
            });
        });
        draw(cx);
        click(cx, "settings-model-pill-0");
        click(cx, "model-row-0");
        assert!(!has_call(&calls, Call::UpdateSettings));
        click(cx, "settings-traits-pill-0");
        assert!(cx.debug_bounds("settings-traits-item-0-2").is_none());
        assert!(cx.debug_bounds("settings-traits-item-1-0").is_some());
        click(cx, "settings-traits-item-0-0");
        let (saved, payload) = expect_any_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["projectSettingsOverrides"][TARGET_ID]["defaultModelSelection"],
            json!({
                "instanceId": "codex", "model": "shared",
                "options": [{"id": "fastMode", "value": true}, {"id": "reasoningEffort", "value": "low"}]
            })
        );
        answer(&panel, cx, saved, json!({}));
        draw(cx);
        click(cx, "project-default-model-reset");
        let (reset, payload) = expect_any_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["projectSettingsOverrides"][TARGET_ID],
            json!({"defaultAutoPull": true})
        );
        assert!(payload["patch"].get("defaultModelSelection").is_none());
        answer(&panel, cx, reset, json!({}));
        draw(cx);
        assert!(cx.debug_bounds("project-default-model-reset").is_none());
        assert!(cx.debug_bounds("settings-traits-pill-0").is_none());
        assert_eq!(
            cx.update(|_, cx| {
                let panel = panel.read(cx);
                panel
                    .chip_selection(Slot::Default, &panel.chip_ctx(cx))
                    .unwrap()
                    .model
            }),
            "attached"
        );
        click(cx, "settings-model-pill-0");
        click(cx, "model-row-1");
        let (_, payload) = expect_any_call(&calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["projectSettingsOverrides"][TARGET_ID]["defaultModelSelection"],
            json!({"instanceId": "codex", "model": "attached"})
        );
    }

    #[gpui::test]
    fn shared_project_models_gate_each_checkout_and_linked_model_edits_use_its_owner(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::super::model_chips::{ChipHost, Slot};

        let environment_id = "linked-project-model";
        let (panel, calls, linked_calls, ref mut cx) = linked_panel(
            cx,
            environment_id,
            "repo",
            grants(&["orchestration:read", "settings:write"]),
            true,
        );
        resize(cx);
        draw(cx);
        let (config, _) = expect_any_call(&linked_calls, Call::GetConfig);
        answer(&panel, cx, config, json!({"settings": {}}));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .chips
                    .set_catalog(Some(project_model_catalog("shared", "attached")));
                panel.set_linked_catalog(
                    environment_id,
                    Some(&project_model_catalog("linked", "shared")),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "settings-model-pill-0");
        click(cx, "model-row-1");
        let (saved, payload) = expect_any_call(&linked_calls, Call::UpdateSettings);
        for id in [LINKED_TARGET_ID, LINKED_OTHER_ID] {
            assert_eq!(
                payload["patch"]["projectSettingsOverrides"][id]["defaultModelSelection"],
                json!({"instanceId": "codex", "model": "shared"})
            );
        }
        assert!(!has_call(&calls, Call::UpdateSettings));
        answer(&panel, cx, saved, json!({}));
        draw(cx);
        click(cx, "settings-traits-pill-0");
        click(cx, "settings-traits-item-1-0");
        let (traits, payload) = expect_any_call(&linked_calls, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["projectSettingsOverrides"][LINKED_TARGET_ID]["defaultModelSelection"]
                ["options"],
            json!([{"id": "fastMode", "value": true}])
        );
        assert!(!has_call(&calls, Call::UpdateSettings));
        answer(&panel, cx, traits, json!({}));
        draw(cx);
        click(cx, "project-default-model-reset");
        let (reset, _) = expect_any_call(&linked_calls, Call::UpdateSettings);
        answer(&panel, cx, reset, json!({}));

        set_search(
            &panel,
            cx,
            ScopeSearch {
                project: Some("repo".to_owned()),
                ..ScopeSearch::default()
            },
        );
        draw(cx);
        let label = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let panel = panel.read(cx);
                panel.chip_label(Slot::Default, &panel.chip_ctx(cx), cx)
            })
        };
        assert_eq!(label(cx).as_deref(), Some("Automatic (mixed)"));
        assert!(cx.debug_bounds("settings-traits-pill-0").is_none());
        let disabled = cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.chip_instances(Slot::Default, &panel.chip_ctx(cx), cx)[0].models[1]
                .disabled_reason
                .clone()
        });
        assert_eq!(
            disabled.as_deref(),
            Some(
                "This model is unavailable on Linked. Select that environment to choose its model separately."
            )
        );
        click(cx, "settings-model-pill-0");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        click(cx, "model-row-1");
        assert!(!has_call(&calls, Call::UpdateSettings));
        assert!(!has_call(&linked_calls, Call::UpdateSettings));
        click(cx, "model-row-0");
        let (primary, primary_payload) = expect_any_call(&calls, Call::UpdateSettings);
        let (linked, linked_payload) = expect_any_call(&linked_calls, Call::UpdateSettings);
        for (payload, ids) in [
            (primary_payload, [TARGET_ID, OTHER_ID]),
            (linked_payload, [LINKED_TARGET_ID, LINKED_OTHER_ID]),
        ] {
            for id in ids {
                assert_eq!(
                    payload["patch"]["projectSettingsOverrides"][id]["defaultModelSelection"],
                    json!({"instanceId": "codex", "model": "shared"})
                );
            }
        }
        answer(&panel, cx, primary, json!({}));
        fail(&panel, cx, linked);
        draw(cx);
        assert_eq!(label(cx).as_deref(), Some("Mixed"));
        assert!(cx.debug_bounds("settings-traits-pill-0").is_none());

        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(
                    environment_id,
                    grants(&["orchestration:read"]),
                    cx,
                );
            });
        });
        draw(cx);
        click(cx, "settings-model-pill-0");
        assert!(cx.debug_bounds("model-row-0").is_none());
        assert!(cx.debug_bounds("project-default-model-reset").is_none());
        assert!(!has_call(&calls, Call::UpdateSettings));
        assert!(!has_call(&linked_calls, Call::UpdateSettings));
        crate::environments::set_sender_for_test(environment_id, None);
    }
}
