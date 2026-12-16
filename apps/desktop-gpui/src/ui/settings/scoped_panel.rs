//! The Threads and Worktrees tabs. Both edit server settings that `settings_source_control::Field`
//! resolves per scope (a project's override over the environment's value), so one panel type
//! owns the scope, the optimistic writes and the controls, and each tab draws its own rows.
//! Server-settings writes are optimistic and put back when the call fails.

use super::components::{
    HoverHandler, KeyHandler, Menu, PickHandler, SelectTrigger, Toggle, group,
    reset_button_labeled, section, select_menu_with_disabled_rows, switch, switch_with_focus,
};
use super::model_chips::{ChipCtx, ChipHost, Chips, Slot};
use super::scope_inheritance::{Marker, marker_row_with};
use super::scope_pickers::ScopeBar;
use super::secret_field::sm_field;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_labs::{Scope, resolve};
use crate::settings_source_control::{self as sc, Field, SourceControlConfig};
use crate::settings_voice::{Grants, VoiceSettings};
use crate::status::CallEvent;
use crate::voice_audio::{self, CaptureHandle, PlaybackHandle, VoiceAudio};
use gpui::{FocusHandle, KeyDownEvent, Subscription};
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

mod browser;
mod snooze;
mod threads;
mod voice;
mod worktrees;

/// `max-w-2xl`.
const TEXT_AREA_MAX: f32 = 672.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Threads,
    Worktrees,
    Voice,
    Browser,
}

/// The select of a row, with its menu.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Permissions,
    Workspace,
    Streaming,
    Submodules,
    BranchMode,
    KeepWhen,
    CleanupMode,
    Shortcut,
    Destination,
    Prompt,
    Acceleration,
    UnloadTimeout,
    SpeechSort,
    Language,
    ReadAloudProvider,
    ReadAloudModel,
    ReadAloudVoice,
    ReadAloudSpeed,
    CloudModel,
    LinkTarget,
    SearchEngine,
    Viewport,
    Zoom,
    Appearance,
    FrameRate,
}

impl Pick {
    const ALL: [Self; 25] = [
        Self::Permissions,
        Self::Workspace,
        Self::Streaming,
        Self::Submodules,
        Self::BranchMode,
        Self::KeepWhen,
        Self::CleanupMode,
        Self::Shortcut,
        Self::Destination,
        Self::Prompt,
        Self::Acceleration,
        Self::UnloadTimeout,
        Self::SpeechSort,
        Self::Language,
        Self::ReadAloudProvider,
        Self::ReadAloudModel,
        Self::ReadAloudVoice,
        Self::ReadAloudSpeed,
        Self::CloudModel,
        Self::LinkTarget,
        Self::SearchEngine,
        Self::Viewport,
        Self::Zoom,
        Self::Appearance,
        Self::FrameRate,
    ];

    /// The `selected` of a select whose setting is unset: no menu row, and the trigger says why.
    const UNSET: usize = usize::MAX;

    fn index(self) -> usize {
        Self::ALL.iter().position(|pick| *pick == self).unwrap_or(0)
    }

    /// The trigger's id and the popover's id.
    fn ids(self) -> (&'static str, &'static str) {
        match self {
            Self::Permissions => (
                "settings-default-permissions",
                "settings-default-permissions-select",
            ),
            Self::Workspace => (
                "settings-default-workspace",
                "settings-default-workspace-select",
            ),
            Self::Streaming => (
                "settings-response-streaming",
                "settings-response-streaming-select",
            ),
            Self::Submodules => (
                "settings-worktree-submodules",
                "settings-worktree-submodules-select",
            ),
            Self::BranchMode => (
                "settings-worktree-branch-naming",
                "settings-worktree-branch-naming-select",
            ),
            Self::KeepWhen => (
                "settings-worktree-keep-when",
                "settings-worktree-keep-when-select",
            ),
            Self::CleanupMode => (
                "settings-worktree-cleanup-mode",
                "settings-worktree-cleanup-mode-select",
            ),
            Self::Shortcut => (
                "settings-dictation-shortcut",
                "settings-dictation-shortcut-select",
            ),
            Self::Destination => (
                "settings-transcribe-with",
                "settings-transcribe-with-select",
            ),
            Self::Prompt => (
                "settings-cleanup-instructions",
                "settings-cleanup-instructions-select",
            ),
            Self::Acceleration => (
                "settings-speech-hardware",
                "settings-speech-hardware-select",
            ),
            Self::UnloadTimeout => (
                "settings-speech-unload-timeout",
                "settings-speech-unload-timeout-select",
            ),
            Self::SpeechSort => (
                "settings-speech-model-sort",
                "settings-speech-model-sort-select",
            ),
            Self::Language => (
                "settings-speech-language",
                "settings-speech-language-select",
            ),
            Self::ReadAloudProvider => (
                "settings-read-aloud-provider",
                "settings-read-aloud-provider-select",
            ),
            Self::ReadAloudModel => (
                "settings-read-aloud-model",
                "settings-read-aloud-model-select",
            ),
            Self::ReadAloudVoice => (
                "settings-read-aloud-voice",
                "settings-read-aloud-voice-select",
            ),
            Self::ReadAloudSpeed => (
                "settings-read-aloud-speed",
                "settings-read-aloud-speed-select",
            ),
            Self::CloudModel => (
                "settings-openrouter-model",
                "settings-openrouter-model-select",
            ),
            Self::LinkTarget => (
                "settings-browser-link-target",
                "settings-browser-link-target-select",
            ),
            Self::SearchEngine => (
                "settings-browser-search-engine",
                "settings-browser-search-engine-select",
            ),
            Self::Viewport => (
                "settings-browser-default-viewport",
                "settings-browser-default-viewport-select",
            ),
            Self::Zoom => (
                "settings-browser-default-zoom",
                "settings-browser-default-zoom-select",
            ),
            Self::Appearance => (
                "settings-browser-default-appearance",
                "settings-browser-default-appearance-select",
            ),
            Self::FrameRate => (
                "settings-browser-recording-frame-rate",
                "settings-browser-recording-frame-rate-select",
            ),
        }
    }

    fn labels(self) -> Vec<&'static str> {
        match self {
            Self::Permissions => crate::settings_threads::RUNTIME_MODES
                .iter()
                .map(|mode| mode.label)
                .collect(),
            Self::Workspace => crate::settings_threads::WORKSPACES
                .iter()
                .map(|mode| sc::env_mode_label(mode))
                .collect(),
            Self::Streaming => crate::settings_threads::STREAMING_MODES
                .iter()
                .map(|(_, label, _)| *label)
                .collect(),
            Self::Submodules => Self::labels_of(&crate::settings_worktrees::SUBMODULES),
            Self::BranchMode => Self::labels_of(&crate::settings_worktrees::BRANCH_MODES),
            Self::KeepWhen => Self::labels_of(&crate::settings_worktrees::KEEP_WHEN),
            Self::CleanupMode => Self::labels_of(&crate::settings_worktrees::CLEANUP_MODES),
            _ => Vec::new(),
        }
    }

    /// Whether the select writes a device setting of the Browser tab.
    fn is_browser(self) -> bool {
        matches!(
            self,
            Self::LinkTarget
                | Self::SearchEngine
                | Self::Viewport
                | Self::Zoom
                | Self::Appearance
                | Self::FrameRate
        )
    }

    fn labels_of(options: &[(&'static str, &'static str)]) -> Vec<&'static str> {
        options.iter().map(|(_, label)| *label).collect()
    }

    /// The setting a menu row writes, which also decides whether the control is inert.
    fn field(self, in_project: bool) -> Field {
        match self {
            Self::Permissions => Field::RuntimeMode,
            Self::Workspace => Field::ThreadEnvMode,
            Self::Streaming => Field::Streaming,
            Self::Submodules => Field::Submodules,
            Self::BranchMode => Field::BranchMode,
            Self::KeepWhen if in_project => Field::WorktreeCleanup,
            Self::KeepWhen => Field::StorageCleanup,
            Self::CleanupMode => Field::WorktreeCleanup,
            // The voice picks write device settings, never a server field.
            _ => Field::SpeechWords,
        }
    }

    /// What a menu row writes; `None` removes the setting.
    fn value(self, index: usize) -> Option<Value> {
        Some(match self {
            Self::Permissions => json!(crate::settings_threads::RUNTIME_MODES[index].value),
            Self::Workspace => json!(crate::settings_threads::WORKSPACES[index]),
            Self::Streaming => json!(crate::settings_threads::STREAMING_MODES[index].0),
            Self::Submodules => json!(crate::settings_worktrees::SUBMODULES[index].0),
            Self::BranchMode => json!(crate::settings_worktrees::BRANCH_MODES[index].0),
            Self::KeepWhen => json!(crate::settings_worktrees::KEEP_WHEN[index].0),
            Self::CleanupMode => match crate::settings_worktrees::CLEANUP_MODES[index].0 {
                "off" => json!({"mode": "off"}),
                "custom" => json!({"mode": "custom", "rules": {}}),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn selected(self, value: &Value) -> usize {
        let text = value.as_str().unwrap_or_default();
        match self {
            Self::Permissions => crate::settings_threads::runtime_mode_index(text),
            Self::Workspace if value.is_null() => Self::UNSET,
            Self::Workspace => crate::settings_threads::workspace_index(text),
            Self::Streaming => crate::settings_threads::streaming_index(text),
            Self::Submodules => crate::settings_worktrees::submodules_index(value),
            Self::BranchMode => crate::settings_worktrees::branch_mode_index(value),
            Self::KeepWhen => crate::settings_worktrees::keep_when_index(text),
            Self::CleanupMode => crate::settings_worktrees::cleanup_mode_index(value),
            _ => 0,
        }
    }
}

/// A retention field of the cleanup rules.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    AfterDays,
    SettledDays,
}

impl Rule {
    fn wire(self) -> &'static str {
        match self {
            Self::AfterDays => "worktreeAfterDays",
            Self::SettledDays => "worktreeSettledAfterDays",
        }
    }

    fn switch_id(self) -> &'static str {
        match self {
            Self::AfterDays => "settings-worktree-cleanup-after-days",
            Self::SettledDays => "settings-worktree-cleanup-settled-days",
        }
    }

    fn minimum(self) -> u32 {
        match self {
            Self::AfterDays => 1,
            Self::SettledDays => 0,
        }
    }
}

/// A rule switched on from Off. Its age is an unsaved draft until Enter or a true row blur
/// commits it, because saving an age can start a cleanup sweep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Enabling {
    Draft,
    Edited,
}

#[derive(Clone, Copy, Default)]
struct Retention {
    enabling: Option<Enabling>,
}

/// A device text field of the Browser tab.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cell {
    CustomUrl,
    Width,
    Height,
}

/// What a single line field holds: a setting, one of the cleanup rules, or a Browser field.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Field(Field),
    Rule(Rule),
    Browser(Cell),
}

impl From<Field> for Key {
    fn from(field: Field) -> Self {
        Self::Field(field)
    }
}

impl From<Rule> for Key {
    fn from(rule: Rule) -> Self {
        Self::Rule(rule)
    }
}

/// The ids a row needs: the row, its inheritance marker and its control.
#[derive(Clone, Copy)]
struct Ids {
    row: &'static str,
    marker: &'static str,
}

macro_rules! ids {
    ($row:literal) => {
        Ids {
            row: $row,
            marker: concat!("settings-", $row, "-marker"),
        }
    };
}
use ids;

/// What the scope bar says about the environment the tab inspects.
struct Ctx {
    in_project: bool,
    project: Option<String>,
    members: Vec<String>,
    label: String,
    machine: crate::projects::MachineKind,
    connected: bool,
    /// The environment whose values the Worktrees rows show.
    worktree_target: Option<String>,
    /// The selected machines disagree on `worktreesDirectory`.
    worktree_directory_mixed: bool,
    /// The environment whose values the Threads rows show.
    thread_target: Option<String>,
}

/// One environment's decoded `server.getConfig` for scoped settings tabs.
#[derive(Clone, Debug, Default)]
struct WorktreeEnvironmentSettings {
    config: SourceControlConfig,
    capabilities: crate::settings_worktrees::Capabilities,
    config_loaded: bool,
    capabilities_known: bool,
    thread_auto_settlement_scope: bool,
    managed_policy: Option<crate::providers::ManagedPolicy>,
}

/// A scoped write in flight; the settings to restore when it fails.
#[derive(Clone, Debug)]
struct PendingWorktreeWrite {
    environment: String,
    previous: SourceControlConfig,
}

/// Which dictionary an editor changes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dictionary {
    Mine,
    Shared,
}

impl Dictionary {
    const ALL: [Self; 2] = [Self::Mine, Self::Shared];

    fn index(self) -> usize {
        match self {
            Self::Mine => 0,
            Self::Shared => 1,
        }
    }
}

/// A dictionary's add field and its alias field, with the word being given an alias.
struct Editor {
    draft: Entity<InputState>,
    alias: Entity<InputState>,
    alias_for: Option<usize>,
}

/// A single line field of the tab and the setting it commits to.
struct Line {
    key: Key,
    input: Entity<InputState>,
    /// The user's uncommitted edit. Focus moves before GPUI dispatches the blur, so render's
    /// `sync_lines` would otherwise put the setting back before the blur can commit this.
    draft: Option<String>,
    retention: Retention,
    switch_focus: Option<FocusHandle>,
}

pub struct ScopedPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    wide: bool,
    page: Page,
    config: SourceControlConfig,
    /// Defaults shown when a Worktrees scope has no loaded environment config.
    empty_config: SourceControlConfig,
    projects: crate::settings_devices::ProjectIds,
    linked_worktree_projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
    /// Settings writes in flight, with the config to fall back to.
    pending: HashMap<u64, SourceControlConfig>,
    next_token: u64,
    menu: Option<(Pick, usize)>,
    triggers: [FocusHandle; Pick::ALL.len()],
    advanced_open: bool,
    cleanup_open: bool,
    lines: Vec<Line>,
    areas: Vec<(Field, Entity<TextareaState>)>,
    voice: VoiceSettings,
    grants: Grants,
    voice_catalog: crate::settings_voice::Catalog,
    voice_pending: HashMap<u64, crate::settings_voice::Pending>,
    /// The environment whose status and catalog are in flight.
    voice_loading: Option<String>,
    voice_busy: bool,
    voice_download: Option<String>,
    voice_notice: Option<String>,
    voice_active: bool,
    voice_memory_poll: Option<gpui::Task<()>>,
    voice_memory_unavailable: bool,
    voice_search: Entity<InputState>,
    voice_link_path: Entity<InputState>,
    voice_sort: crate::settings_voice::ModelSort,
    voice_downloaded_only: bool,
    voice_languages: Vec<String>,
    voice_languages_open: bool,
    voice_languages_initialized: bool,
    voice_search_clear: bool,
    voice_link_clear: bool,
    voice_progress_generation: u64,
    voice_progress_wait: bool,
    voice_audio: Box<dyn VoiceAudio>,
    voice_devices: Vec<crate::settings_voice::InputDevice>,
    voice_device_poll: Option<gpui::Task<()>>,
    voice_capture: Option<Box<dyn CaptureHandle>>,
    voice_capture_events: Option<async_channel::Receiver<voice_audio::CaptureEvent>>,
    voice_capture_pump: Option<gpui::Task<()>>,
    voice_capture_buffer: Vec<f32>,
    voice_mic_test: voice::MicTest,
    voice_mic_error: Option<String>,
    voice_mic_level: f32,
    voice_mic_elapsed: std::time::Duration,
    voice_mic_timer: Option<gpui::Task<()>>,
    voice_recording: Option<voice_audio::Recording>,
    voice_playback: Option<Box<dyn PlaybackHandle>>,
    voice_playback_events: Option<async_channel::Receiver<voice_audio::PlaybackEvent>>,
    voice_playback_pump: Option<gpui::Task<()>>,
    voice_playback_timer: Option<gpui::Task<()>>,
    voice_playback_position: f32,
    voice_playback_playing: bool,
    voice_apple_locales: Vec<String>,
    voice_apple_probe: Option<gpui::Task<()>>,
    voice_apple_probed: bool,
    voice_cloud_keys: Option<(String, crate::settings_voice::CloudKeys)>,
    voice_linked_cloud: std::collections::HashSet<String>,
    voice_cloud_models: Vec<crate::settings_voice::CloudModel>,
    voice_cloud_model_open: bool,
    voice_cloud_error: Option<String>,
    voice_key_dialog: Option<voice::VoiceKeyDialog>,
    voice_oauth_effects: Box<dyn voice::VoiceOAuthEffects>,
    voice_synthesis_catalog: crate::settings_voice::SynthesisCatalog,
    voice_synthesis_loading: bool,
    voice_read_aloud_voice: Entity<InputState>,
    voice_preview: Option<voice::VoicePreview>,
    voice_preview_error: Option<String>,
    voice_session: Option<crate::voice_input::TranscriptionSession>,
    voice_session_transport: Option<crate::voice_input::EnvironmentTransport>,
    voice_session_events: Option<async_channel::Sender<crate::voice_input::TransportEvent>>,
    voice_session_pump: Option<gpui::Task<()>>,
    voice_session_token: Option<u64>,
    editors: [Editor; 2],
    instructions: Entity<TextareaState>,
    correction: Entity<InputState>,
    chips: Chips,
    snooze: snooze::Snooze,
    browser: browser::State,
    /// Per-environment settings and capabilities for the Worktrees and Threads tabs.
    worktree_environments: HashMap<String, WorktreeEnvironmentSettings>,
    /// `GetConfig` requests in flight, by token and environment.
    worktree_config_requests: HashMap<u64, String>,
    /// Environments whose config read failed, keyed by the permission it failed under.
    worktree_config_failed: HashMap<String, PermissionState>,
    /// Worktrees writes in flight; the attached environment's writes use `pending`.
    worktree_pending: HashMap<u64, PendingWorktreeWrite>,
    _subscriptions: Vec<Subscription>,
}

impl ScopedPanel {
    fn build(
        page: Page,
        token_base: u64,
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
        voice_audio: Box<dyn VoiceAudio>,
    ) -> Self {
        let mut subscriptions = vec![cx.observe(&scope, |this, _, cx| {
            this.sync_worktree_environments(cx);
            cx.notify();
        })];
        let mut lines = Vec::new();
        let mut areas = Vec::new();
        for (key, placeholder) in Self::line_fields(page) {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(*placeholder));
            let switch_focus =
                matches!(key, Key::Rule(_)).then(|| cx.focus_handle().tab_stop(true));
            if let (Key::Rule(rule), Some(handle)) = (*key, switch_focus.clone()) {
                subscriptions.push(
                    cx.on_focus_out(&handle, window, move |this, _, window, cx| {
                        this.retention_row_blur(rule, window, cx)
                    }),
                );
            }
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let value = this
                            .lines
                            .iter()
                            .find(|line| line.key == *key)
                            .map(|line| line.input.read(cx).value().to_string());
                        if let Some(line) = this.lines.iter_mut().find(|line| line.key == *key) {
                            line.draft = value;
                            if line.retention.enabling == Some(Enabling::Draft) {
                                line.retention.enabling = Some(Enabling::Edited);
                            }
                        }
                    }
                    InputEvent::Blur => match key {
                        Key::Rule(rule) => this.retention_row_blur(*rule, window, cx),
                        _ => this.commit_line(*key, window, cx),
                    },
                    InputEvent::PressEnter { .. } => {
                        this.commit_line(*key, window, cx);
                    }
                    InputEvent::Focus => {}
                },
            ));
            if matches!(key, Key::Field(Field::WorktreesDir)) {
                // `resolvePastedPath` normalizes a pasted path the way the web does: the
                // draft is the last value seen, so a paste replaces it rather than typing
                // next to it.
                let cell = Rc::new(RefCell::new(String::new()));
                let captured = input.clone();
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |this, _, event: &InputEvent, window, cx| match event {
                        InputEvent::Focus => {
                            cell.borrow_mut()
                                .clone_from(&captured.read(cx).value().to_string());
                        }
                        InputEvent::Change => {
                            let typed = captured.read(cx).value().to_string();
                            let previous = cell.borrow().clone();
                            let resolved =
                                crate::clone_flow::resolve_pasted_path(&previous, &typed);
                            if resolved != typed {
                                captured.update(cx, |state, cx| {
                                    state.set_value(resolved.clone(), window, cx)
                                });
                            }
                            cell.borrow_mut().clone_from(&resolved);
                            if let Some(line) = this
                                .lines
                                .iter_mut()
                                .find(|line| line.key == Key::Field(Field::WorktreesDir))
                            {
                                line.draft = Some(resolved);
                            }
                        }
                        _ => {}
                    },
                ));
            }
            lines.push(Line {
                key: *key,
                input,
                draft: None,
                retention: Retention::default(),
                switch_focus,
            });
        }
        for (field, placeholder) in Self::area_fields(page) {
            let area = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder(*placeholder)
                    .auto_grow(4, 4)
            });
            subscriptions.push(cx.subscribe_in(
                &area,
                window,
                move |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Blur) {
                        this.commit_area(*field, cx);
                    }
                },
            ));
            areas.push((*field, area));
        }
        let editors = Dictionary::ALL.map(|which| {
            let draft = cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr("Add words, separated by commas"))
            });
            let alias = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Misspelling")));
            subscriptions.push(cx.subscribe_in(
                &draft,
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.add_words(which, window, cx);
                    }
                },
            ));
            subscriptions.push(cx.subscribe_in(
                &alias,
                window,
                move |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.add_alias(which, window, cx),
                    InputEvent::Blur => this.cancel_alias(which, cx),
                    _ => {}
                },
            ));
            Editor {
                draft,
                alias,
                alias_for: None,
            }
        });
        let instructions = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 8));
        subscriptions.push(cx.subscribe_in(
            &instructions,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.change_instructions(cx);
                }
            },
        ));
        let correction = cx.new(|cx| InputState::new(window, cx).placeholder("sorry"));
        let voice_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search models")));
        let voice_link_path = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(
                "Already downloaded elsewhere? Paste the model file or folder path",
            ))
        });
        let read_aloud_voice =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Default voice")));
        if page == Page::Voice {
            subscriptions.push(cx.subscribe_in(
                &voice_search,
                window,
                |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ));
            subscriptions.push(cx.subscribe_in(
                &voice_link_path,
                window,
                |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit_voice_link(cx);
                    } else if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ));
            subscriptions.push(cx.subscribe_in(
                &read_aloud_voice,
                window,
                |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let voice = this.voice_read_aloud_voice.read(cx).value().to_string();
                        this.update_read_aloud(|settings| settings.voice = voice, cx);
                    }
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &correction,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    this.commit_correction(cx);
                }
            },
        ));
        let (chips, _) = Chips::new(window, cx);
        Self {
            actions,
            scope,
            wide: true,
            page,
            config: SourceControlConfig::default(),
            empty_config: SourceControlConfig::default(),
            projects: crate::settings_devices::ProjectIds::new(),
            linked_worktree_projects: crate::settings_scheduled_tasks::ProjectsByEnvironment::new(),
            pending: HashMap::new(),
            next_token: token_base,
            menu: None,
            triggers: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            advanced_open: false,
            cleanup_open: false,
            lines,
            areas,
            voice: VoiceSettings::load(),
            grants: Grants::load(),
            voice_catalog: crate::settings_voice::Catalog::default(),
            voice_pending: HashMap::new(),
            voice_loading: None,
            voice_busy: false,
            voice_download: None,
            voice_notice: None,
            voice_active: false,
            voice_memory_poll: None,
            voice_memory_unavailable: false,
            voice_search,
            voice_link_path,
            voice_sort: crate::settings_voice::ModelSort::Recommended,
            voice_downloaded_only: false,
            voice_languages: Vec::new(),
            voice_languages_open: false,
            voice_languages_initialized: false,
            voice_search_clear: false,
            voice_link_clear: false,
            voice_progress_generation: 0,
            voice_progress_wait: false,
            voice_audio,
            voice_devices: Vec::new(),
            voice_device_poll: None,
            voice_capture: None,
            voice_capture_events: None,
            voice_capture_pump: None,
            voice_capture_buffer: Vec::new(),
            voice_mic_test: voice::MicTest::Idle,
            voice_mic_error: None,
            voice_mic_level: 0.,
            voice_mic_elapsed: std::time::Duration::ZERO,
            voice_mic_timer: None,
            voice_recording: None,
            voice_playback: None,
            voice_playback_events: None,
            voice_playback_pump: None,
            voice_playback_timer: None,
            voice_playback_position: 0.,
            voice_playback_playing: false,
            voice_apple_locales: Vec::new(),
            voice_apple_probe: None,
            voice_apple_probed: false,
            voice_cloud_keys: None,
            voice_linked_cloud: std::collections::HashSet::new(),
            voice_cloud_models: Vec::new(),
            voice_cloud_model_open: false,
            voice_cloud_error: None,
            voice_key_dialog: None,
            voice_oauth_effects: Box::new(voice::GpuiVoiceOAuthEffects),
            voice_synthesis_catalog: crate::settings_voice::SynthesisCatalog::default(),
            voice_synthesis_loading: false,
            voice_read_aloud_voice: read_aloud_voice,
            voice_preview: None,
            voice_preview_error: None,
            voice_session: None,
            voice_session_transport: None,
            voice_session_events: None,
            voice_session_pump: None,
            voice_session_token: None,
            editors,
            instructions,
            correction,
            chips,
            snooze: snooze::Snooze::default(),
            browser: browser::State::new(),
            worktree_environments: HashMap::new(),
            worktree_config_requests: HashMap::new(),
            worktree_config_failed: HashMap::new(),
            worktree_pending: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn new(
        page: Page,
        token_base: u64,
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        #[cfg(test)]
        let audio = voice_audio::detached();
        #[cfg(not(test))]
        let audio = voice_audio::system();
        Self::build(page, token_base, actions, scope, window, cx, audio)
    }

    #[cfg(test)]
    pub fn new_with_voice_audio(
        page: Page,
        token_base: u64,
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
        audio: Box<dyn VoiceAudio>,
    ) -> Self {
        Self::build(page, token_base, actions, scope, window, cx, audio)
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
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
        if self.pending.is_empty() && self.config != config {
            self.config = config;
            changed = true;
        }
        if matches!(self.page, Page::Worktrees | Page::Threads) {
            self.sync_worktree_environments(cx);
        }
        if changed {
            cx.notify();
        }
    }

    pub fn set_worktree_projects(
        &mut self,
        mut projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        projects.remove("primary");
        if self.linked_worktree_projects != projects {
            self.linked_worktree_projects = projects;
            cx.notify();
        }
    }

    fn checkout_ids(&self, environment: &str, project: Option<&str>) -> &[String] {
        let Some(project) = project else {
            return &[];
        };
        let projects = if environment == "primary" {
            Some(&self.projects)
        } else {
            self.linked_worktree_projects.get(environment)
        };
        projects
            .and_then(|projects| projects.get(project))
            .map_or(&[], Vec::as_slice)
    }

    /// Closes menus and folds, as the settings page opens.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        let _ = self.chips.close();
        let _ = self.snooze.close();
        self.advanced_open = false;
        self.cleanup_open = false;
        if self.page == Page::Browser {
            self.reload_browser();
        }
        if self.page == Page::Voice {
            self.voice = VoiceSettings::load();
            self.grants = Grants::load();
            self.discard_all_openrouter_requests();
            self.voice_key_dialog = None;
            self.cancel_native_transcription();
            self.cancel_mic_test(cx);
            self.stop_voice_preview();
            self.voice_preview_error = None;
            self.voice_devices.clear();
            self.refresh_voice_devices(cx);
            self.voice_apple_probe = None;
            self.voice_apple_probed = false;
            self.reset_voice_models();
            for editor in &mut self.editors {
                editor.alias_for = None;
            }
        }
        if matches!(self.page, Page::Worktrees | Page::Threads) {
            self.worktree_config_failed.clear();
            self.sync_worktree_environments(cx);
        }
        cx.notify();
    }

    /// Closes an open menu; returns whether there was one, so Escape stops there.
    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.voice_key_dialog.take().is_some() {
            self.discard_all_openrouter_requests();
            cx.notify();
            return true;
        }
        if let Some(editor) = self.editors.iter_mut().find(|e| e.alias_for.is_some()) {
            editor.alias_for = None;
            cx.notify();
            return true;
        }
        if self.close_browser_menus() || self.chips.close() || self.snooze.close() {
            cx.notify();
            return true;
        }
        let Some((pick, _)) = self.menu.take() else {
            return false;
        };
        window.focus(&self.triggers[pick.index()], cx);
        cx.notify();
        true
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if self.voice_session_token == Some(token) {
            if let Some(transport) = &self.voice_session_transport {
                transport.on_call(event);
            }
            return;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if self.settle_voice(token, &event, cx) {
            return;
        }
        if let Some(environment) = self.worktree_config_requests.remove(&token) {
            match event {
                CallEvent::Done(config) => match crate::providers::Catalog::decode(config) {
                    Ok(catalog) => {
                        self.worktree_config_failed.remove(&environment);
                        self.worktree_environments.insert(
                            environment,
                            WorktreeEnvironmentSettings::from_catalog(&catalog),
                        );
                    }
                    Err(_) => {
                        self.worktree_config_failed.insert(
                            environment.clone(),
                            self.scope
                                .read(cx)
                                .data()
                                .environments
                                .iter()
                                .find(|candidate| candidate.id == environment)
                                .map(|candidate| candidate.permission.clone())
                                .unwrap_or_default(),
                        );
                    }
                },
                CallEvent::Failed(_) => {
                    let permission = self
                        .scope
                        .read(cx)
                        .data()
                        .environments
                        .iter()
                        .find(|candidate| candidate.id == environment)
                        .map(|candidate| candidate.permission.clone())
                        .unwrap_or_default();
                    self.worktree_config_failed
                        .insert(environment.clone(), permission);
                }
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if let Some(pending) = self.worktree_pending.remove(&token) {
            match event {
                CallEvent::Done(settings) => {
                    if let Some(environment) =
                        self.worktree_environments.get_mut(&pending.environment)
                    {
                        environment.config = SourceControlConfig::from_settings(&settings);
                        if pending.environment == "primary" {
                            self.config = environment.config.clone();
                        }
                    }
                }
                CallEvent::Failed(_) => {
                    if let Some(environment) =
                        self.worktree_environments.get_mut(&pending.environment)
                    {
                        environment.config = pending.previous;
                        if pending.environment == "primary" {
                            self.config = environment.config.clone();
                        }
                    }
                }
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if self.browser_settled(token, &event) {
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
        let Some(previous) = self.pending.remove(&token) else {
            return;
        };
        if matches!(event, CallEvent::Failed(_)) {
            self.config = previous;
        }
        cx.notify();
    }

    fn ctx(&self, cx: &App) -> Ctx {
        let scope = self.scope.read(cx);
        let (search, data) = (scope.search(), scope.data());
        let resolved = resolve(search, data);
        let selected = match &resolved {
            Scope::Environment(id) => data.environments.iter().find(|e| &e.id == id),
            _ => None,
        };
        let connected = match &resolved {
            Scope::Environment(id) => data
                .environments
                .iter()
                .find(|e| &e.id == id)
                .is_some_and(|e| e.connected),
            _ => data.environments.iter().any(|e| e.connected),
        };
        let worktree_target = (self.page == Page::Worktrees)
            .then(|| self.worktree_representative(cx))
            .flatten();
        let thread_target = (self.page == Page::Threads)
            .then(|| self.thread_target(cx))
            .flatten();
        let scoped_target = worktree_target.as_ref().or(thread_target.as_ref());
        let worktree_directory_mixed =
            (self.page == Page::Worktrees) && self.worktree_directory_mixed(cx);
        let environment = selected
            .or_else(|| scoped_target.and_then(|id| data.environments.iter().find(|e| &e.id == id)))
            .or_else(|| data.environments.iter().find(|e| e.connected && e.writable))
            .or_else(|| data.environments.iter().find(|e| e.connected))
            .or(data.environments.first());
        Ctx {
            in_project: matches!(resolved, Scope::Project(_)),
            project: search.project.clone(),
            members: self
                .checkout_ids(
                    scoped_target.map_or("primary", String::as_str),
                    search.project.as_deref(),
                )
                .to_vec(),
            label: environment.map_or_else(|| "Environment".to_owned(), |e| e.label.clone()),
            machine: environment.map_or(crate::projects::MachineKind::Desktop, |e| e.machine),
            connected,
            worktree_target,
            worktree_directory_mixed,
            thread_target,
        }
    }

    pub fn set_catalog(
        &mut self,
        catalog: Option<crate::providers::Catalog>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.chips.set_catalog(catalog);
        if matches!(self.page, Page::Worktrees | Page::Threads) {
            self.sync_worktree_environments(cx);
        }
        if changed {
            cx.notify();
        }
    }

    /// A linked environment's full `server.getConfig`, already decoded by the environment
    /// follower. This is the same lane `GetConfig` fills for a scope that has no follower.
    pub fn set_environment_catalog(
        &mut self,
        environment: String,
        catalog: Option<&crate::providers::Catalog>,
        cx: &mut Context<Self>,
    ) {
        self.worktree_config_requests
            .retain(|_, pending| pending != &environment);
        self.worktree_config_failed.remove(&environment);
        match catalog {
            Some(catalog) => {
                let mut settings = WorktreeEnvironmentSettings::from_catalog(catalog);
                if self
                    .worktree_pending
                    .values()
                    .any(|pending| pending.environment == environment)
                    && let Some(current) = self.worktree_environments.get(&environment)
                {
                    settings.config = current.config.clone();
                }
                self.worktree_environments.insert(environment, settings);
            }
            None => {
                self.worktree_environments.remove(&environment);
            }
        }
        if matches!(self.page, Page::Worktrees | Page::Threads) {
            self.sync_worktree_environments(cx);
        }
        cx.notify();
    }

    pub fn set_text_targets(
        &mut self,
        targets: Vec<crate::providers::PickerInstance>,
        cx: &mut Context<Self>,
    ) {
        if self.chips.set_text_targets(targets) {
            cx.notify();
        }
    }

    /// Why a control is inert, or `None` when its write reaches the environment.
    fn gate(&self, field: Field, cx: &App) -> Option<String> {
        let scope = self.scope.read(cx);
        if self.page == Page::Worktrees {
            let data = self.writable_scope_data(cx);
            if let Err(why) = sc::reach(field, scope.search(), &data) {
                return Some(why);
            }
            return self.worktree_write_targets(cx).err();
        }
        if self.page == Page::Threads {
            let data = self.writable_scope_data(cx);
            if let Err(why) = sc::reach(field, scope.search(), &data) {
                return Some(why);
            }
            return self.worktree_write_targets(cx).err();
        }
        sc::reach(field, scope.search(), scope.data()).err()
    }

    fn value(&self, field: Field, ctx: &Ctx) -> Value {
        self.environment_config(ctx)
            .effective(field, &ctx.members, ctx.in_project)
    }

    /// Worktrees and Threads read their representative environment; other tabs only have the
    /// attached environment's config.
    fn environment_config(&self, ctx: &Ctx) -> &SourceControlConfig {
        if self.page == Page::Worktrees || self.page == Page::Threads {
            let target = if self.page == Page::Worktrees {
                ctx.worktree_target.as_ref()
            } else {
                ctx.thread_target.as_ref()
            };
            if let Some(environment) = target
                && let Some(settings) = self.worktree_environments.get(environment)
                && settings.config_loaded
            {
                return &settings.config;
            }
            return &self.empty_config;
        }
        &self.config
    }

    fn text(&self, field: Field, ctx: &Ctx) -> String {
        if self.page == Page::Worktrees
            && field == Field::WorktreesDir
            && ctx.worktree_directory_mixed
        {
            return String::new();
        }
        self.value(field, ctx)
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// A project scope writes the entry of every project of the group; anywhere else the
    /// environment's value is written (`None` removes an override, or restores the default).
    fn write(&mut self, changes: Vec<(Field, Option<Value>)>, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Worktrees | Page::Threads) {
            return self.write_worktree(changes, None, cx);
        }
        let ctx = self.ctx(cx);
        if changes
            .iter()
            .any(|(field, _)| self.gate(*field, cx).is_some())
            || (ctx.in_project && ctx.members.is_empty())
        {
            return;
        }
        for (field, _) in &changes {
            if let Some(line) = self
                .lines
                .iter_mut()
                .find(|line| line.key == Key::Field(*field))
            {
                line.draft = None;
            }
        }
        let members = ctx.in_project.then_some(ctx.members.as_slice());
        let patch = self.config.patch(&changes, members);
        let previous = self.config.clone();
        self.config.apply(&changes, members);
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload: patch,
        };
        if self.actions.try_send(action).is_ok() {
            self.pending.insert(token, previous);
        } else {
            self.config = previous;
        }
        cx.notify();
    }

    /// Saves a single line field when it lost focus or Enter was pressed and it differs from the
    /// setting. A number that does not parse is dropped, and the field shows the setting again.
    fn commit_line(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Key::Rule(rule) = key {
            return self.commit_retention(rule, false, window, cx);
        }
        let Some(text) = self
            .lines
            .iter_mut()
            .find(|line| line.key == key)
            .map(|line| {
                line.draft
                    .take()
                    .map(|draft| draft.trim().to_owned())
                    .unwrap_or_else(|| line.input.read(cx).value().trim().to_owned())
            })
        else {
            return;
        };
        let ctx = self.ctx(cx);
        match key {
            Key::Browser(cell) => self.commit_cell(cell, &text, window, cx),
            Key::Field(field) => {
                let change = match field {
                    Field::SettleDays => match crate::settings_threads::parse_settle_days(&text) {
                        Some(days) if self.value(field, &ctx).as_u64() != Some(u64::from(days)) => {
                            Some(json!(days))
                        }
                        _ => None,
                    },
                    _ => (text != self.text(field, &ctx)).then(|| json!(text)),
                };
                match change {
                    Some(value) => self.write(vec![(field, Some(value))], cx),
                    None => self.sync_lines(&ctx, window, cx),
                }
            }
            Key::Rule(_) => unreachable!("rules commit through commit_retention"),
        }
    }

    /// The cleanup rules the scope shows: a project's policy over the machine's rules.
    fn rules(&self, ctx: &Ctx) -> serde_json::Map<String, Value> {
        let storage = self
            .environment_config(ctx)
            .environment_value(Field::StorageCleanup);
        let policy = if ctx.in_project {
            self.value(Field::WorktreeCleanup, ctx)
        } else {
            Value::Null
        };
        crate::settings_worktrees::resolve_rules(&storage, &policy)
    }

    /// Saves one cleanup rule: a project's custom policy, or the machine's `storageCleanup`
    /// (written whole, so the artifact and log retention it also holds is carried along).
    fn write_rules(&mut self, key: &'static str, value: Value, ctx: &Ctx, cx: &mut Context<Self>) {
        if self.page == Page::Worktrees {
            return self.write_worktree(Vec::new(), Some((key, value)), cx);
        }
        if ctx.in_project {
            let mut rules = self.rules(ctx);
            rules.insert(key.to_owned(), value);
            let policy = json!({"mode": "custom", "rules": rules});
            return self.write(vec![(Field::WorktreeCleanup, Some(policy))], cx);
        }
        let mut storage = self.config.environment_value(Field::StorageCleanup);
        let mut merged = crate::settings_worktrees::default_storage_cleanup();
        for (name, value) in storage.as_object_mut().into_iter().flatten() {
            merged[name.as_str()] = value.clone();
        }
        merged[key] = value;
        self.write(vec![(Field::StorageCleanup, Some(merged))], cx);
    }

    fn line_state(&self, key: Key) -> Option<&Line> {
        self.lines.iter().find(|line| line.key == key)
    }

    fn line_state_mut(&mut self, key: Key) -> Option<&mut Line> {
        self.lines.iter_mut().find(|line| line.key == key)
    }

    /// Focus left the rule's input. It only commits once focus leaves the whole row, so moving
    /// to the switch holds the draft instead of saving an age the user is about to switch off.
    fn retention_row_blur(&mut self, rule: Rule, window: &mut Window, cx: &mut Context<Self>) {
        let inside = self.line_state(Key::Rule(rule)).is_some_and(|line| {
            window.focused(cx).is_some_and(|focused| {
                focused == line.input.read(cx).focus_handle(cx)
                    || line.switch_focus.as_ref() == Some(&focused)
            })
        });
        if !inside {
            self.commit_retention(rule, true, window, cx);
        }
    }

    /// Saves a rule's draft. A row blur discards an untouched switch-on draft; every other
    /// commit validates and clamps the age before it reaches `write_rules`.
    fn commit_retention(
        &mut self,
        rule: Rule,
        from_row_blur: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.ctx(cx);
        let saved = self.rules(&ctx)[rule.wire()].as_u64();
        let (text, enabling) = {
            let Some(line) = self.line_state_mut(Key::Rule(rule)) else {
                return;
            };
            let enabling = line.retention.enabling;
            let Some(text) = line.draft.take() else {
                return;
            };
            (text, enabling)
        };
        let Some(days) = crate::settings_worktrees::clamp_days(&text, rule.minimum()) else {
            let revert = saved.map(|days| days.to_string()).unwrap_or_default();
            if let Some(line) = self.line_state_mut(Key::Rule(rule)) {
                if from_row_blur {
                    line.retention.enabling = None;
                }
                line.input
                    .update(cx, |state, cx| state.set_value(revert, window, cx));
            }
            self.sync_lines(&ctx, window, cx);
            cx.notify();
            return;
        };
        if enabling == Some(Enabling::Draft) && from_row_blur {
            if let Some(line) = self.line_state_mut(Key::Rule(rule)) {
                line.retention.enabling = None;
                line.input
                    .update(cx, |state, cx| state.set_value("", window, cx));
            }
            self.sync_lines(&ctx, window, cx);
            cx.notify();
            return;
        }
        if saved == Some(u64::from(days)) && enabling.is_none() {
            if let Some(line) = self.line_state_mut(Key::Rule(rule)) {
                line.input.update(cx, |state, cx| {
                    state.set_value(days.to_string(), window, cx)
                });
            }
            self.sync_lines(&ctx, window, cx);
            return;
        }
        if let Some(line) = self.line_state_mut(Key::Rule(rule)) {
            line.retention.enabling = None;
            line.draft = None;
            line.input.update(cx, |state, cx| {
                state.set_value(days.to_string(), window, cx)
            });
        }
        self.write_rules(rule.wire(), json!(days), &ctx, cx);
        self.sync_lines(&ctx, window, cx);
    }

    /// The switch. Turning it on only opens the draft; turning it off discards the draft first
    /// so no age write can race the null write.
    fn toggle_retention(&mut self, rule: Rule, window: &mut Window, cx: &mut Context<Self>) {
        let ctx = self.ctx(cx);
        let saved = self.rules(&ctx)[rule.wire()].as_u64();
        let enabling = self
            .line_state(Key::Rule(rule))
            .and_then(|line| line.retention.enabling);
        if saved.is_some() || enabling.is_some() {
            let Some(line) = self.line_state_mut(Key::Rule(rule)) else {
                return;
            };
            line.retention.enabling = None;
            line.draft = None;
            if saved.is_some() {
                self.write_rules(rule.wire(), Value::Null, &ctx, cx);
            }
            let switch_focus = self
                .line_state(Key::Rule(rule))
                .and_then(|line| line.switch_focus.clone());
            if let Some(handle) = switch_focus {
                window.focus(&handle, cx);
            }
            self.sync_lines(&ctx, window, cx);
        } else {
            let Some(line) = self.line_state_mut(Key::Rule(rule)) else {
                return;
            };
            line.retention.enabling = Some(Enabling::Draft);
            line.draft = Some(crate::settings_worktrees::RETENTION_DEFAULT_DAYS.to_string());
            line.input.update(cx, |state, cx| {
                state.set_value(
                    crate::settings_worktrees::RETENTION_DEFAULT_DAYS.to_string(),
                    window,
                    cx,
                )
            });
            let focus = line.input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    fn step_retention(
        &mut self,
        rule: Rule,
        delta: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.ctx(cx);
        let saved = self.rules(&ctx)[rule.wire()].as_u64();
        let minimum = rule.minimum();
        let (current, enabling) = {
            let Some(line) = self.line_state(Key::Rule(rule)) else {
                return;
            };
            let current = line
                .draft
                .as_deref()
                .and_then(|text| crate::settings_worktrees::clamp_days(text, minimum))
                .or_else(|| saved.and_then(|days| u32::try_from(days).ok()))
                .unwrap_or(crate::settings_worktrees::RETENTION_DEFAULT_DAYS);
            (current, line.retention.enabling)
        };
        let next = (i64::from(current) + i64::from(delta)).clamp(
            i64::from(minimum),
            i64::from(crate::settings_worktrees::RETENTION_MAX_DAYS),
        ) as u32;
        let Some(line) = self.line_state_mut(Key::Rule(rule)) else {
            return;
        };
        line.draft = Some(next.to_string());
        line.input.update(cx, |state, cx| {
            state.set_value(next.to_string(), window, cx)
        });
        if enabling.is_some() {
            line.retention.enabling = Some(Enabling::Edited);
            cx.notify();
        } else {
            self.commit_retention(rule, false, window, cx);
        }
    }

    fn retention_key(
        &mut self,
        rule: Rule,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handled = match event.keystroke.key.as_str() {
            "escape" => self.escape_retention(rule, window, cx),
            "up" | "down" => {
                let focused = self
                    .line_state(Key::Rule(rule))
                    .is_some_and(|line| line.input.read(cx).focus_handle(cx).is_focused(window));
                if focused {
                    self.step_retention(
                        rule,
                        if event.keystroke.key.as_str() == "up" {
                            1
                        } else {
                            -1
                        },
                        window,
                        cx,
                    );
                }
                focused
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    /// Escape discards an unsaved draft and returns the input to the saved age. It only stops
    /// the event while there is something to revert, so an untouched rule still closes Settings.
    fn escape_retention(
        &mut self,
        rule: Rule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(line) = self.line_state(Key::Rule(rule)) else {
            return false;
        };
        if line.retention.enabling.is_none() && line.draft.is_none() {
            return false;
        }
        let ctx = self.ctx(cx);
        let saved = self.rules(&ctx)[rule.wire()].as_u64();
        let Some(line) = self.line_state_mut(Key::Rule(rule)) else {
            return false;
        };
        line.retention.enabling = None;
        line.draft = None;
        line.input.update(cx, |state, cx| {
            state.set_value(
                saved.map(|days| days.to_string()).unwrap_or_default(),
                window,
                cx,
            )
        });
        let focus = if saved.is_some() {
            line.input.read(cx).focus_handle(cx)
        } else {
            line.switch_focus
                .clone()
                .unwrap_or_else(|| line.input.read(cx).focus_handle(cx))
        };
        window.focus(&focus, cx);
        self.sync_lines(&ctx, window, cx);
        true
    }

    /// Saves a text area's trimmed content when it lost focus and differs from the setting.
    fn commit_area(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some((_, area)) = self.areas.iter().find(|(f, _)| *f == field) else {
            return;
        };
        let value = area.read(cx).value().trim().to_owned();
        let ctx = self.ctx(cx);
        if value != self.text(field, &ctx) {
            self.write(vec![(field, Some(json!(value)))], cx);
        }
    }

    /// The text a single line field shows for its setting.
    fn line_text(&self, key: Key, ctx: &Ctx) -> String {
        match key {
            Key::Rule(rule) => self.rules(ctx)[rule.wire()]
                .as_u64()
                .map(|days| days.to_string())
                .unwrap_or_default(),
            Key::Browser(cell) => self.cell_text(cell),
            Key::Field(Field::SettleDays) => self
                .value(Field::SettleDays, ctx)
                .as_u64()
                .map(|days| days.to_string())
                .unwrap_or_default(),
            Key::Field(field) => self.text(field, ctx),
        }
    }

    /// Puts the setting's text into the unfocused fields, as the web's `key` remount does.
    fn sync_lines(&mut self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) {
        for index in 0..self.lines.len() {
            if self.lines[index].draft.is_some() {
                continue;
            }
            let key = self.lines[index].key;
            let input = self.lines[index].input.clone();
            let want = self.line_text(key, ctx);
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            if key == Key::Field(Field::WorktreesDir) {
                let placeholder = if ctx.worktree_directory_mixed {
                    "Mixed"
                } else {
                    "Default"
                };
                input.update(cx, |state, cx| {
                    state.set_placeholder(placeholder, window, cx)
                });
            }
            if !focused && input.read(cx).value().as_ref() != want.as_str() {
                input.update(cx, |state, cx| state.set_value(want, window, cx));
            }
        }
        for (field, area) in &self.areas {
            let want = self.text(*field, ctx);
            let focused = area.read(cx).focus_handle(cx).is_focused(window);
            if !focused && area.read(cx).value().as_ref() != want.as_str() {
                area.update(cx, |state, cx| state.set_value(want, window, cx));
            }
        }
    }

    fn open_menu(&mut self, pick: Pick, selected: usize, cx: &mut Context<Self>) {
        let selected = if selected < self.menu_labels(pick, cx).len() {
            selected
        } else {
            0
        };
        self.menu = Some((pick, selected));
        cx.notify();
    }

    fn pick(&mut self, pick: Pick, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_disabled(pick, cx).get(index) == Some(&true) {
            return;
        }
        let ctx = self.ctx(cx);
        match pick {
            Pick::Shortcut
            | Pick::Destination
            | Pick::Prompt
            | Pick::Acceleration
            | Pick::UnloadTimeout
            | Pick::SpeechSort
            | Pick::Language
            | Pick::ReadAloudProvider
            | Pick::ReadAloudModel
            | Pick::ReadAloudVoice
            | Pick::ReadAloudSpeed
            | Pick::CloudModel => self.pick_voice(pick, index, window, cx),
            _ if pick.is_browser() => self.pick_browser(pick, index, &ctx, cx),
            Pick::KeepWhen => {
                if let Some(value) = pick.value(index) {
                    self.write_rules("worktreeKeepWhen", value, &ctx, cx);
                }
            }
            // A project's entry stores whole rules, so Custom starts from the ones in effect, as
            // the web completes its `rules: {}` from `resolveWorktreeCleanup`.
            Pick::CleanupMode if pick.value(index).is_some_and(|v| v["mode"] == "custom") => self
                .write(
                    vec![(
                        Field::WorktreeCleanup,
                        Some(json!({"mode": "custom", "rules": {}})),
                    )],
                    cx,
                ),
            _ => self.write(vec![(pick.field(ctx.in_project), pick.value(index))], cx),
        }
        self.close_menu(window, cx);
    }

    fn menu_disabled(&self, pick: Pick, cx: &App) -> Vec<bool> {
        if pick == Pick::Permissions {
            self.permission_denials(cx)
                .into_iter()
                .map(|denial| denial.is_some())
                .collect()
        } else if pick == Pick::Language {
            self.language_row_disabled()
        } else {
            Vec::new()
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pick, highlighted)) = self.menu else {
            return;
        };
        let count = self.menu_labels(pick, cx).len().max(1);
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

    fn marker(&self, ids: Ids, field: Field, ctx: &Ctx) -> Marker {
        let config = self.environment_config(ctx);
        let project = config.project_override(field, &ctx.members);
        let (state, summary) = sc::inheritance(
            field,
            ctx.in_project,
            project.is_some(),
            config.environment_set(field),
            &ctx.label,
        );
        Marker {
            id: ids.marker,
            state,
            summary,
            layers: sc::layers(field, &ctx.label, ctx.in_project, project.as_ref(), config),
            machine: ctx.machine,
            environment: ctx.label.clone(),
            groups: Vec::new(),
        }
    }

    /// Whether any of the fields holds a value of its own in the scope.
    fn dirty(&self, fields: &[Field], ctx: &Ctx) -> bool {
        if self.page == Page::Worktrees
            && ctx.worktree_directory_mixed
            && fields.contains(&Field::WorktreesDir)
        {
            return true;
        }
        let config = self.environment_config(ctx);
        fields.iter().any(|field| {
            if ctx.in_project {
                field.project_scoped() && config.project_override(*field, &ctx.members).is_some()
            } else {
                config.environment_set(*field)
            }
        })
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
        if !self.dirty(fields, ctx) || self.gate(fields[0], cx).is_some() {
            return None;
        }
        let changes: Vec<(Field, Option<Value>)> =
            fields.iter().map(|field| (*field, None)).collect();
        Some(self.reset_with(id, tooltip, changes, window, cx))
    }

    /// A reset button that writes exactly `changes`.
    fn reset_with(
        &self,
        id: &'static str,
        tooltip: &'static str,
        changes: Vec<(Field, Option<Value>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        reset_button_labeled(
            id,
            tooltip,
            move |_, _, cx| {
                let changes = changes.clone();
                view.update(cx, |this, cx| this.write(changes, cx))
            },
            window,
            cx,
        )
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
        #[cfg(test)]
        let control = div()
            .w(px(30.))
            .h(px(18.))
            .debug_selector(|| id.to_owned())
            .child(control)
            .into_any_element();
        control
    }

    /// A switch whose on state writes `on` and whose off state writes `off`.
    #[allow(clippy::too_many_arguments)]
    fn toggle(
        &self,
        id: &'static str,
        field: Field,
        checked: bool,
        on: Value,
        off: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let why = self.gate(field, cx);
        let view = cx.entity();
        let toggle: Toggle = if why.is_some() {
            Rc::new(|_, _| {})
        } else {
            Rc::new(move |_, cx| {
                let next = if checked { off.clone() } else { on.clone() };
                view.update(cx, |this, cx| this.write(vec![(field, Some(next))], cx))
            })
        };
        let control = Self::inert(id, why, switch(id, checked, toggle, window, cx));
        #[cfg(test)]
        let control = div()
            .w(px(30.))
            .h(px(18.))
            .debug_selector(|| id.to_owned())
            .child(control)
            .into_any_element();
        control
    }

    #[allow(clippy::too_many_arguments)]
    fn setting(
        &self,
        ids: Ids,
        title: impl Into<SharedString>,
        description: impl IntoElement,
        field: Field,
        reset: Option<AnyElement>,
        control: AnyElement,
        preview: Option<AnyElement>,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = title.into();
        let title = crate::localization::settings_text(title.as_ref());
        marker_row_with(
            ids.row,
            title,
            description,
            Some(self.marker(ids, field, ctx)),
            reset,
            control,
            preview,
            self.wide,
            window,
            cx,
        )
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn setting_with_status(
        &self,
        ids: Ids,
        title: impl Into<SharedString>,
        description: impl IntoElement,
        status: Option<SharedString>,
        field: Field,
        reset: Option<AnyElement>,
        control: AnyElement,
        preview: Option<AnyElement>,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = title.into();
        let title = crate::localization::settings_text(title.as_ref());
        super::scope_inheritance::marker_row_with_status(
            ids.row,
            title,
            description,
            Some(self.marker(ids, field, ctx)),
            reset,
            control,
            preview,
            status,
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
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, popover) = pick.ids();
        let labels = self.menu_labels(pick, cx);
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
        // The web's trigger reads "Mixed" for a value it cannot name, "Unavailable" offline.
        let unset = if self.ctx(cx).connected {
            "Mixed"
        } else {
            "Unavailable"
        };
        let mut trigger = SelectTrigger::new(
            id,
            self.trigger_label(pick, selected, &labels, unset),
            width,
            self.triggers[pick.index()].clone(),
            on_key,
        )
        .debug_id(id);
        if let Some(icon) = self.trigger_icon(pick, selected) {
            trigger = trigger.leading(
                div()
                    .mr(px(2.))
                    .flex_shrink_0()
                    .child(Icon::new(icon).size(px(if pick == Pick::Permissions {
                        14.
                    } else {
                        16.
                    })))
                    .into_any_element(),
            );
        }
        let (icons, headings) = (self.menu_icons(pick, cx), self.menu_headings(pick, cx));
        let descriptions = self.menu_descriptions(pick, cx);
        let disabled = self.menu_disabled(pick, cx);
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
                select_menu_with_disabled_rows(
                    &Menu {
                        icons: icons.clone(),
                        headings: headings.clone(),
                        descriptions: descriptions.clone(),
                        id,
                        labels: labels.iter().map(|l| l.to_string().into()).collect(),
                        selected,
                        highlighted,
                        // `min-w-64` on the permissions items.
                        width: if pick == Pick::Permissions {
                            width.max(256.)
                        } else {
                            width
                        },
                        on_pick: on_pick.clone(),
                        on_hover: on_hover.clone(),
                    },
                    &disabled,
                    cx,
                )
            })
            .into_any_element()
    }

    /// `Input size="sm"` of a single line field, `w-full sm:w-56`.
    fn line(
        &self,
        key: impl Into<Key>,
        width: f32,
        disabled: bool,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let key = key.into();
        let Some(line) = self.lines.iter().find(|line| line.key == key) else {
            return div().into_any_element();
        };
        let frame = sm_field(&line.input, false, false, disabled, window, cx);
        let frame = div().w(px(width)).child(frame);
        #[cfg(test)]
        let frame = frame.debug_selector(|| match key {
            Key::Field(Field::WorktreesDir) => "settings-worktrees-dir-input".to_owned(),
            Key::Field(Field::BranchPrefix) => "settings-branch-prefix-input".to_owned(),
            Key::Rule(Rule::AfterDays) => "settings-worktree-after-days-input".to_owned(),
            Key::Rule(Rule::SettledDays) => "settings-worktree-settled-days-input".to_owned(),
            _ => String::new(),
        });
        frame.into_any_element()
    }

    /// `Textarea` (textarea.tsx) under a setting: `mt-3 max-w-2xl pb-3.5`.
    fn text_area(
        &self,
        field: Field,
        label: &'static str,
        disabled: bool,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let Some((_, input)) = self.areas.iter().find(|(f, _)| *f == field) else {
            return div().into_any_element();
        };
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
                            .aria_label(label),
                    ),
            )
            .into_any_element()
    }

    /// The row's value where the web has a picker this port does not: the model's name.
    fn label_control(text: impl Into<SharedString>, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        div()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(text.into())
            .into_any_element()
    }

    fn line_fields(page: Page) -> &'static [(Key, &'static str)] {
        match page {
            Page::Threads => &[
                (Key::Field(Field::BaseDirectory), "~/"),
                (Key::Field(Field::SettleDays), ""),
            ],
            Page::Voice => &[],
            Page::Browser => &[
                (
                    Key::Browser(Cell::CustomUrl),
                    "https://example.com/search?q=%s",
                ),
                (Key::Browser(Cell::Width), ""),
                (Key::Browser(Cell::Height), ""),
            ],
            Page::Worktrees => &[
                (Key::Field(Field::WorktreesDir), "Default"),
                (Key::Field(Field::BranchPrefix), "No prefix"),
                (Key::Rule(Rule::AfterDays), ""),
                (Key::Rule(Rule::SettledDays), ""),
            ],
        }
    }

    fn area_fields(page: Page) -> &'static [(Field, &'static str)] {
        match page {
            Page::Threads => &[(
                Field::TitleInstructions,
                "Keep titles to a few words. Lead with the main subject.",
            )],
            Page::Voice | Page::Browser => &[],
            Page::Worktrees => &[(
                Field::BranchInstructions,
                "Use julius/ followed by the issue ID and a short description.",
            )],
        }
    }
}

impl Render for ScopedPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ctx = self.ctx(cx);
        self.sync_lines(&ctx, window, cx);
        let page = v_flex()
            .w_full()
            .gap_8()
            .on_key_down(cx.listener(|this, event, window, cx| this.key_down(event, window, cx)));
        match self.page {
            Page::Threads => page.children(self.threads(&ctx, window, cx)),
            Page::Worktrees => page.children(self.worktrees(&ctx, window, cx)),
            Page::Voice => {
                sync_placeholder(&self.voice_search, "Search models", window, cx);
                sync_placeholder(
                    &self.voice_link_path,
                    "Already downloaded elsewhere? Paste the model file or folder path",
                    window,
                    cx,
                );
                sync_placeholder(&self.voice_read_aloud_voice, "Default voice", window, cx);
                for editor in &self.editors {
                    sync_placeholder(&editor.draft, "Add words, separated by commas", window, cx);
                    sync_placeholder(&editor.alias, "Misspelling", window, cx);
                }
                self.sync_voice(window, cx);
                page.children(self.voice(&ctx, window, cx))
            }
            Page::Browser => {
                self.sync_names(window, cx);
                page.children(self.browser(&ctx, window, cx))
            }
        }
    }
}

impl ChipHost for ScopedPanel {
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
            environment: None,
        }
    }

    fn chip_config(&self) -> &SourceControlConfig {
        &self.config
    }

    fn chip_write(&mut self, changes: Vec<(Field, Option<Value>)>, cx: &mut Context<Self>) {
        self.write(changes, cx);
    }

    fn chip_call(&mut self, payload: Value, _cx: &App) -> Option<u64> {
        let token = self.next_token;
        self.next_token += 1;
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

    fn chip_choice(&self, slot: Slot, ctx: &ChipCtx) -> Option<crate::providers::Pick> {
        if slot != Slot::Cleanup {
            return None;
        }
        let value = self.chip_value(Field::SpeechCleanupModel, ctx);
        if !value.is_null() {
            return crate::providers::Pick::from_setting(&value);
        }
        let text = self.config.text_generation(&ctx.members, ctx.in_project)?;
        crate::providers::Pick::from_setting(&text)
    }
}
