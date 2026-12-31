use crate::assets::{
    STAGE_DEV, STAGE_DEV_BUTTON, STAGE_NIGHTLY, STAGE_NIGHTLY_BUTTON, chip_icon, provider_icon,
};
use crate::attachments::{self, Upload};
use crate::branch_picker::{self, BranchPicker};
use crate::connection::{Action, ActionSender, Call, command_id, new_project_id};
use crate::details::{self, VcsStatus};
use crate::details_card::{DetailsCard, OpenDiff, OpenPublish, Props};
use crate::history::History;
use crate::localization::{format as localized, key_or_text, text as tr};
use crate::minimap;
use crate::model_picker;
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::projects::{self, EnvironmentProjects, MachineKind, NewProject, ProjectEntry};
use crate::providers::{self, Catalog, Mark, Pick, Trigger};
use crate::send::{self, Primary};
use crate::settings::{NavigationEntries, NavigationEntry};
use crate::settings_appearance::{self, EnvironmentIdentification, Stage, StageArtwork};
use crate::settings_projects::{self, Script};
use crate::settings_source_control::SourceControlConfig;
use crate::sidebar_row_layout::{
    self, Form as RowForm, ItemId as RowItem, Line as RowLine, Token as RowToken,
};
use crate::slow_requests;
use crate::status::{
    CallEvent, LastError, PrBadge, PrState, Section, ShellView, Status, ThreadGroup, ThreadRow,
    TopStatus,
};
use crate::strip::{
    self, Branch, Defaults, EnvMode, HOST_SHORTCUT, PERMISSIONS_SHORTCUT, RuntimeMode,
    WORKSPACE_SHORTCUT,
};
use crate::terminal::{self, Event as TerminalEvent, Target};
use crate::terminal_state::{self, Placement, Terminals};
use crate::terminal_view::TerminalView;
use crate::thread::{Entry, Kind};
use crate::thread_card::{self, ChainKind, PrLine};
use crate::thread_groups::{self, Item as ThreadListItem};
use crate::thread_notifications::{
    self, CoordinatorOutput, DesktopNotification, NotificationActivation,
    NotificationActivationSender, NotificationDelivery, NotificationPermission,
    NotificationSettingsSnapshot, NotificationTone, SharedThreadNotificationPlatform,
    ThreadNotificationCoordinator,
};
use crate::toast::{Action as ToastAction, Kind as ToastKind, Toast, ToastHost, ToastId};
use crate::ui::project_icon::project_icon;
use crate::ui::settings::confirm_dialog::{ConfirmSpec, confirm_dialog};
use crate::ui::thread_pane::{ThreadPane, ThreadPaneEvent};
use crate::workspace::{self, Choice, Draft};
use gpui::{
    Anchor, Animation, AnimationExt as _, AnyElement, App, Bounds, Context, DragMoveEvent, Entity,
    Focusable as _, FollowMode, FontWeight, Hsla, IntoElement, Keystroke, ListAlignment,
    ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement,
    PathPromptOptions, Pixels, Render, RenderOnce, SharedString, Styled, Window, actions, canvas,
    div, ease_in_out, img, list, prelude::*, px, rgb,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Selectable, Sizable, TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    input::{
        InlineToken, InlineTokenContext, Input, InputEvent, InputState, Textarea, TextareaState,
    },
    kbd::Kbd,
    menu::{ContextMenuExt, PopupMenu},
    popover::Popover,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit_assets::IconName as Icons;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

/// The terminal sidebar's `w-36`.
const TERMINAL_SIDEBAR_WIDTH: f32 = 144.;
/// The drag handle on the terminal drawer's top edge.
const TERMINAL_HANDLE_HEIGHT: f32 = 8.;
mod add_to_machine;
pub(crate) mod blurred_text;
mod composer_menu;
mod floating_preview;
mod group_menu;
mod html_artifact;
mod html_source;
mod issues_page;
mod keymap;
mod model_popover;
mod popout;
mod preview_input;
mod project_icon;
mod project_source;
mod pull_request_panel;
mod pull_requests_page;
mod right_panel;
mod run_on_menu;
mod settings;
mod thread_pane;
mod usage_dialog;
mod welcome_view;
mod workspace_menu;

pub use add_to_machine::bindings as add_to_machine_bindings;
pub use keymap::apply_defaults as apply_default_keybindings;
pub use project_source::bindings as project_source_bindings;
pub use settings::bindings as settings_bindings;
pub use usage_dialog::bindings as usage_bindings;
pub use welcome_view::bindings as welcome_bindings;

/// The web's `THREAD_SIDEBAR_DEFAULT_WIDTH`.
const SIDEBAR_DEFAULT_WIDTH: f32 = 256.;
/// The web's `THREAD_SIDEBAR_MIN_WIDTH`, `13 * 16`.
const SIDEBAR_MIN_WIDTH: f32 = 208.;
/// The web's `THREAD_MAIN_CONTENT_MIN_WIDTH`, `40 * 16`.
const MAIN_CONTENT_MIN_WIDTH: f32 = 640.;
/// The web's `--chat-content-max-width` (`index.css:131`), `46rem`: the heading, composer and
/// transcript column.
const CHAT_CONTENT_WIDTH: f32 = 736.;
/// The rail's hit area, the web's `w-4`, centered on the sidebar's right edge.
const SIDEBAR_RAIL_WIDTH: f32 = 16.;
/// The web's `--workspace-topbar-height` on macOS desktop.
const TOPBAR_HEIGHT: f32 = 52.;

fn unix_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as i64)
}

/// Clears the traffic lights, like `--workspace-controls-left` from `titlebar-area-x`.
const TITLEBAR_CONTENT_LEFT: f32 = 84.;
/// `SidebarStageBackdrop`'s `h-20`.
const STAGE_BACKDROP_HEIGHT: f32 = 80.;

fn stage_artwork() -> Option<StageArtwork> {
    settings_appearance::runtime()
        .environment_identification
        .artwork(Stage::current())
}

fn stage_asset(artwork: StageArtwork) -> &'static str {
    match artwork {
        StageArtwork::Dev => STAGE_DEV,
        StageArtwork::Nightly => STAGE_NIGHTLY,
    }
}

fn stage_button_asset(artwork: StageArtwork) -> &'static str {
    match artwork {
        StageArtwork::Dev => STAGE_DEV_BUTTON,
        StageArtwork::Nightly => STAGE_NIGHTLY_BUTTON,
    }
}

actions!(
    t3,
    [
        ToggleSidebar,
        ToggleDictation,
        DismissSidebar,
        OpenPermissions,
        OpenWorkspace,
        UsePreviousWorktree,
        GoBack,
        GoForward,
        ToggleDetails,
        ToggleTerminal,
        SplitTerminal,
        SplitTerminalVertical,
        NewTerminal,
        CloseTerminal,
        ToggleRightPanel,
        OpenFavoriteEditor,
        NewThread,
        NewScratchThread,
        OpenUsage,
        OpenSettings
    ]
);

/// The web's `SIDEBAR_MOBILE_QUERY`, `(max-width: 767px)`.
const SIDEBAR_BREAKPOINT: f32 = 767.;
/// The left sheet's `w-[calc(100%-(--spacing(12)))] max-w-md`.
const SIDEBAR_OVERLAY_GAP: f32 = 48.;
const SIDEBAR_OVERLAY_MAX: f32 = 448.;
/// The sheet's `duration-200` and its `-translate-x-8` entrance.
const SHEET_MS: u64 = 200;
const SHEET_SLIDE: f32 = 32.;
/// Key context while the overlay is open, so Escape only dismisses it then.
pub const OVERLAY_CONTEXT: &str = "SidebarOverlay";

#[derive(Clone)]
struct SidebarResize;

/// The drag payload of the terminal drawer's top edge.
#[derive(Clone)]
struct TerminalResizeDrag;

impl Render for TerminalResizeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

impl Render for SidebarResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

/// The web's sidebar bounds: at least the brand row (`resolveThreadSidebarMinimumWidth`), and
/// the window leaves the content its minimum.
fn clamp_sidebar_width(width: f32, brand_width: f32, window_width: f32) -> f32 {
    let min = SIDEBAR_MIN_WIDTH.max(brand_width.ceil());
    let max = min.max(window_width - MAIN_CONTENT_MIN_WIDTH);
    width.clamp(min, max)
}

fn is_narrow(width: f32) -> bool {
    width <= SIDEBAR_BREAKPOINT
}

fn narrow_window(window: &Window) -> bool {
    is_narrow(f32::from(window.viewport_size().width))
}

fn overlay_width(window_width: f32) -> f32 {
    (window_width - SIDEBAR_OVERLAY_GAP).min(SIDEBAR_OVERLAY_MAX)
}

/// The web's `toggleSidebar`: narrow viewports flip the overlay, wide ones the persistent state.
fn toggled(narrow: bool, open: bool, overlay_open: bool) -> (bool, bool) {
    if narrow {
        (open, !overlay_open)
    } else {
        (!open, overlay_open)
    }
}
/// Where the window is: the project in the picker and the thread open in the main area, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Route {
    project: Option<String>,
    thread: Option<String>,
}

/// The open thread's transcript as last published by the connection.
struct Transcript {
    id: String,
    result: Result<Vec<Entry>, String>,
}

/// A thread opened from a linked environment. It is read through that environment's own
/// connection and never borrows the attached environment's shell, even when the ids match.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LinkedThread {
    environment: String,
    thread_id: String,
    transcript: Option<Result<Vec<Entry>, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TranscriptSurface {
    Attached,
    Linked,
    SidePanel,
}

const NO_PROJECT: &str = "No project";
const HEADLINE_SCRATCH: &str = "What should we work on?";
const PROJECT_HEADING_SLOT: &str = "__T3_PROJECT_SLOT__";

fn draft_heading_parts() -> (String, String) {
    let template = localized("90f531e74be9f1ea", &[("project", PROJECT_HEADING_SLOT)])
        .unwrap_or_else(|| format!("What should we build in {PROJECT_HEADING_SLOT}?"));
    template
        .split_once(PROJECT_HEADING_SLOT)
        .map_or((template.clone(), String::new()), |(before, after)| {
            (before.to_owned(), after.to_owned())
        })
}
/// The web's `ComboboxPopup` cap, `max-h-[min(var(--available-height),23rem)]`.
const PICKER_MAX_HEIGHT: f32 = 368.;
/// `ComboboxSearchInput`: `pt-2.5`, a 26px input, `pb-1.5` and its 1px border.
const PICKER_SEARCH_HEIGHT: f32 = 43.;
/// The popover's 4px offset from the trigger plus the positioner's 4px viewport margin.
const PICKER_GAP: f32 = 8.;

#[derive(Clone, Debug, PartialEq, Eq)]
struct NotificationDeliveryFence {
    generation: u64,
    environment_id: String,
    settings: NotificationSettingsSnapshot,
}

#[derive(Default)]
struct NotificationBadge {
    requested: AtomicUsize,
    updates: Mutex<()>,
}

struct NotificationPermissionResult {
    fence: NotificationDeliveryFence,
    events: Vec<thread_notifications::ObservedNotification>,
    permission: Result<NotificationPermission, String>,
}

struct NotificationDeliveryResult {
    fence: NotificationDeliveryFence,
    notification: DesktopNotification,
    result: Result<(), String>,
}

enum NotificationDeliveryEvent {
    Permission(NotificationPermissionResult),
    Delivered(NotificationDeliveryResult),
}

pub struct MainView {
    status: Status,
    search: Entity<InputState>,
    project_search: Entity<InputState>,
    composer: Entity<TextareaState>,
    settled_shown: usize,
    /// Working, Snoozed and Settled shelves; the web starts all of them collapsed.
    shelves: [bool; 3],
    /// Collapsed Thread groups by their web-compatible section keys.
    collapsed_groups: HashSet<String>,
    /// The group a group-heading New thread action picked for the draft.
    draft_group: Option<ThreadGroup>,
    /// Add/Rename/Ungroup dialog for the attached sidebar's Thread groups.
    group_dialog: Option<group_menu::Dialog>,
    /// The one group-wide write currently settling; its per-thread calls are fenced by
    /// `group_calls` and never optimistically rewrite the shell.
    group_operation: Option<group_menu::Operation>,
    group_calls: HashMap<u64, group_menu::Call>,
    sidebar_open: bool,
    sidebar_overlay_open: bool,
    /// The docked sidebar's width as dragged, before fitting the window.
    sidebar_width: f32,
    /// The docked width at the last render, for the cards' branch truncation.
    rendered_sidebar_width: Cell<f32>,
    /// The topbar brand row's natural width at the last paint, the web's `SidebarBrandWidthProbe`.
    brand_width: Rc<Cell<f32>>,
    /// The floating composer's height at the last paint; the transcript's last row reserves it.
    composer_height: Rc<Cell<f32>>,
    reserved_composer_height: Cell<f32>,
    /// Hover styles cannot change layout, so the send button's hover growth is view state.
    send_hovered: bool,
    dictation: crate::dictation::Dictation,
    dictation_task: Option<gpui::Task<()>>,
    dictation_next_token: u64,
    dictation_pending_status: Option<(u64, crate::settings_voice::Destination)>,
    dictation_destination: Option<crate::settings_voice::Destination>,
    dictation_error: Option<String>,
    permissions_open: bool,
    workspace_open: bool,
    host_open: bool,
    host_highlight: usize,
    /// The row the Workspace menu's keys and pointer have lit.
    workspace_highlight: usize,
    /// Routes the menu's keys while it is open.
    workspace_keys: Option<gpui::Subscription>,
    /// The worktree a draft was pointed at by Previous worktree, by project id.
    draft_worktrees: HashMap<String, workspace::Seed>,
    /// The workspace mode the user picked for a draft, by project id.
    env_modes: HashMap<String, EnvMode>,
    /// The ref a new worktree will start from, by project id.
    draft_bases: HashMap<String, Branch>,
    branch_picker: Entity<BranchPicker>,
    model_open: bool,
    model_search: Entity<InputState>,
    /// The model picked in each composer (an open thread or a project's draft), by details key.
    model_picks: HashMap<String, Pick>,
    model_ui: model_picker::State,
    /// Routes the picker's keys while it is open; they never reach the search input otherwise.
    model_keys: Option<gpui::Subscription>,
    selected_thread: Option<String>,
    transcript: Option<Transcript>,
    thread_details: Option<(String, crate::thread::ThreadDetails)>,
    transcript_list: ListState,
    html_source: Option<html_source::Preview>,
    html_artifacts: HashMap<(html_artifact::Target, TranscriptSurface), html_artifact::Preview>,
    chat_width: settings_appearance::ChatWidth,
    html_preview_width: settings_appearance::HtmlPreviewWidth,
    /// A linked environment's thread, open in this window without changing the attached
    /// environment's selection or route.
    linked_thread: Option<LinkedThread>,
    linked_transcript_list: ListState,
    /// A linked environment's thread open in the selected thread's right panel.
    panel_linked_thread: Option<LinkedThread>,
    panel_linked_transcript_list: ListState,
    minimap_items: Vec<minimap::Item>,
    /// The hovered tick and its card text, parsed once when the hover lands on it.
    minimap_hover: Option<(usize, minimap::Preview)>,
    /// Local view state until the draft's mode is sent to the server.
    runtime_mode: Option<RuntimeMode>,
    permissions: Entity<PermissionsPanel>,
    selected_project: Option<String>,
    history: History<Route>,
    picker_open: bool,
    /// The sidebar's project scope as group keys, empty for all projects; in memory only.
    project_scope: Vec<String>,
    scope_open: bool,
    scope_search: Entity<InputState>,
    /// The project the server was asked to create, opened once the shell lists it.
    adding_project: Option<String>,
    /// Last painted trigger bounds, so the popup can shrink to fit below it as on the web.
    picker_trigger: Rc<Cell<Bounds<Pixels>>>,
    picker_order: Option<Vec<String>>,
    /// The other saved environments, by id.
    environments: Vec<EnvironmentProjects>,
    /// Effective session permissions by the server's environment id, never by
    /// the scope bar's synthetic `primary` id.
    session_permissions: HashMap<String, PermissionState>,
    session_permission_generations: HashMap<String, u64>,
    primary_environment_id: Option<String>,
    providers: Option<Catalog>,
    /// Provider catalogs published by linked environments, for usage and capability rows.
    linked_providers: HashMap<String, Catalog>,
    keybindings: crate::keybindings::Keybindings,
    /// The branch per workspace root; `None` for a root that is not a repository.
    branches: HashMap<String, Option<Branch>>,
    /// Roots whose branch was asked for on this connection.
    branches_requested: HashSet<String>,
    /// Threads (and drafts, by project) whose details card the user closed; it starts open.
    details_closed: HashSet<String>,
    /// The version control status per directory the card watched, `None` where it failed.
    vcs: HashMap<String, Option<VcsStatus>>,
    /// The directory the connection was last asked to watch.
    vcs_watching: Option<String>,
    /// Linked-environment VCS state, keyed by environment and directory.
    linked_vcs: HashMap<(String, String), Option<VcsStatus>>,
    linked_vcs_watching: Option<(String, String)>,
    linked_branches: HashMap<(String, String), Option<Branch>>,
    linked_branches_requested: HashSet<(String, String)>,
    linked_thread_details: HashMap<(String, String), crate::thread::ThreadDetails>,
    /// Threads whose right panel is open, in memory like the web's `rightPanelStore` state.
    right_panel_open: HashSet<crate::preview::Thread>,
    previews: crate::preview::State,
    browser_views: floating_preview::BrowserViews,
    device_views: floating_preview::DeviceViews,
    /// Routes keystrokes to the focused server browser preview before app keybindings.
    _preview_keys: Option<gpui::Subscription>,
    preview_sheet: bool,
    /// The docked panel's width as dragged, before fitting the window.
    right_panel_width: f32,
    /// The working-tree diff per directory the panel loaded.
    diffs: HashMap<String, right_panel::Load>,
    /// Directories whose diff was asked for on this connection.
    diffs_requested: HashSet<String>,
    diff_list: Entity<right_panel::DiffList>,
    /// The pull request tabs opened per thread, and the surface each panel shows.
    pull_request_tabs: HashMap<crate::preview::Thread, Vec<right_panel::PullRequestTab>>,
    right_panel_active: HashMap<crate::preview::Thread, right_panel::Active>,
    /// Attached side threads open in the right panel, keyed by the thread that hosts them.
    right_panel_thread_tabs: HashMap<crate::preview::Thread, Vec<String>>,
    panel_panes: HashMap<String, Entity<ThreadPane>>,
    /// Attached panel subscriptions, shared when a pane is referenced more than once.
    watched_threads: HashMap<String, usize>,
    pull_request_panel: Entity<pull_request_panel::PullRequestPanel>,
    /// The pull requests page, in place of the thread area while open.
    pull_requests_open: bool,
    pull_requests_page: Entity<pull_requests_page::PullRequestsPage>,
    /// The issues page, in place of the thread area while open.
    issues_open: bool,
    issues_page: Entity<issues_page::IssuesPage>,
    /// `environment.capabilities.issues` by server environment id, from each environment's
    /// provider catalog. `primary` is keyed by the id `Status::Connected` reports.
    issue_capabilities: HashMap<String, bool>,
    /// The terminal (scope and id) a close confirmation asks about.
    close_confirm: Option<(TerminalScope, String)>,
    /// Threads (and drafts, by project) whose terminal drawer is open; it starts closed.
    terminal_open: HashSet<TerminalScope>,
    /// The drawer's height per thread, as dragged.
    terminal_heights: HashMap<TerminalScope, f32>,
    /// The terminals of each thread with a drawer, in groups.
    terminals: HashMap<TerminalScope, Terminals>,
    /// One surface per attached terminal, by scope and terminal id.
    terminal_views: HashMap<(TerminalScope, String), Entity<TerminalView>>,
    /// The terminals the connection was last asked to attach.
    terminal_attached: Vec<ScopedTarget>,
    /// Running terminal counts by environment and thread, from the metadata streams.
    terminal_running: HashMap<String, std::collections::BTreeMap<String, usize>>,
    /// A manual project action waiting on the terminal it opened. The key is the thread and
    /// terminal captured at launch, so a later selection change cannot retarget the write.
    pending_project_actions: HashMap<(TerminalScope, String), PendingProjectAction>,
    /// The source-control settings each linked environment resolved, for validating its project
    /// actions against that environment's own overrides.
    linked_project_settings: HashMap<String, SourceControlConfig>,
    card: Entity<DetailsCard>,
    toasts: Entity<ToastHost>,
    usage: Entity<usage_dialog::UsageDialog>,
    add_to_machine: Entity<add_to_machine::AddToMachine>,
    settings: Entity<settings::SettingsDialog>,
    welcome: Entity<welcome_view::WelcomeView>,
    project_source: Entity<project_source::ProjectSource>,
    /// Optional sidebar links hidden by this device's General settings.
    navigation_entries: NavigationEntries,
    /// The slow requests toast; kept after the user dismisses it, like the web coordinator.
    slow_toast: Option<ToastId>,
    notification_mode: crate::settings::NotificationMode,
    in_app_notifications: bool,
    notification_platform: SharedThreadNotificationPlatform,
    notification_coordinator: ThreadNotificationCoordinator,
    /// The latest linked-environment shell activity, observed once read permission is known.
    linked_notification_activities:
        HashMap<String, Vec<thread_notifications::ThreadNotificationActivity>>,
    notification_wake_at_ms: Option<i64>,
    notification_wake_generation: u64,
    notification_delivery_generation: Arc<AtomicU64>,
    notification_pending: HashMap<String, DesktopNotification>,
    notification_badge: Arc<NotificationBadge>,
    notification_activation_tx: NotificationActivationSender,
    notification_delivery_tx: async_channel::Sender<NotificationDeliveryEvent>,
    _notification_activation: gpui::Subscription,
    notification_window: gpui::AnyWindowHandle,
    /// Threads shown in their own windows. They are views of this same entity.
    popouts: Vec<popout::Popout>,
    popout_windows_enabled: bool,
    _window_closed: gpui::Subscription,
    /// The main area's width at the last render, for fitting the details card.
    main_width: Cell<f32>,
    /// The transcript lane's available width, after the details card and row padding.
    main_lane: f32,
    /// Additional insets for normal messages when HTML can use a wider lane beside the card.
    main_chat_insets: (f32, f32),
    /// The right panel transcript lane's available width at the last render.
    panel_lane: f32,
    /// The send on its way to the server, which keeps the composer's text until it answers.
    sending: Option<Sending>,
    /// Set when a send succeeded; the next render empties the composer, which needs a window.
    clear_composer: bool,
    /// The files attached to the composer, in the order they were picked.
    attachments: Vec<attachments::Item>,
    /// The mint and upload calls in flight, by token.
    attachment_calls: HashMap<u64, AttachmentCall>,
    attachment_token: u64,
    /// Set when Send found failed uploads: they retry, and the send resumes once all settle.
    resume_send: bool,
    actions: ActionSender,
}

/// An attachment's call in flight: first the server mints the upload URL, then the file posts to it.
struct AttachmentCall {
    item: String,
    minted: Option<String>,
}

/// A project action launched by hand, held until its command is typed and, when it should close
/// on success, until that terminal's shell exits.
struct PendingProjectAction {
    owner: TerminalOwner,
    target: Target,
    project_id: String,
    environment_id: String,
    input: String,
    close_on_success: bool,
    written: bool,
}

/// Which connection owns a terminal. The attached environment and each linked environment can
/// use the same thread and terminal ids, so the owner is part of every terminal key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum TerminalOwner {
    Attached,
    Linked(String),
}

/// One terminal namespace: a thread (or draft) on the connection that owns it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TerminalScope {
    owner: TerminalOwner,
    id: String,
}

/// A terminal target together with the connection that must attach it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ScopedTarget {
    owner: TerminalOwner,
    target: Target,
}

/// What the top bar can offer for the project action under the current thread.
enum ProjectActionOffer {
    Hidden,
    Ready {
        script_id: String,
        name: String,
        close_on_success: bool,
    },
    Disabled(&'static str),
    Unavailable(&'static str),
    OutOfScope(&'static str),
}

/// What a successful send changes in the window.
struct Sending {
    /// The thread a draft became.
    opens: Option<String>,
    /// The draft's details key, whose model pick the new thread inherits.
    from_key: Option<String>,
    /// The project whose draft this send consumes.
    draft_project: Option<String>,
    /// The attachments the message carries, which leave the composer with it.
    attachments: Vec<String>,
}

/// Send and stop calls, above the branch picker's range.
const SEND_TOKEN: u64 = 1 << 41;
const STOP_TOKEN: u64 = SEND_TOKEN + 1;
const FAVORITE_TOKEN: u64 = SEND_TOKEN + 2;
const DELETE_ATTACHMENT_TOKEN: u64 = SEND_TOKEN + 3;
const VISIT_THREAD_TOKEN: u64 = SEND_TOKEN + 4;
/// Attachment mint and upload calls, one token each, above the send calls.
const ATTACH_TOKEN: u64 = 1 << 42;

fn visit_thread_action(thread_id: &str, visited_at_ms: Option<i64>) -> Action {
    Action::Call {
        token: VISIT_THREAD_TOKEN,
        call: Call::DispatchCommand,
        payload: serde_json::json!({
            "type": "thread.visit",
            "commandId": command_id(),
            "threadId": thread_id,
            "visitedAt": crate::connection_diagnosis::iso(
                visited_at_ms
                    .and_then(|at| u64::try_from(at).ok())
                    .unwrap_or_else(crate::auth::now_ms),
            ),
            "opened": true,
        }),
    }
}

impl MainView {
    pub fn new(
        status: Status,
        actions: ActionSender,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_notification_platform(
            status,
            actions,
            thread_notifications::platform(),
            window,
            cx,
        )
    }

    pub fn new_with_notification_platform(
        status: Status,
        actions: ActionSender,
        notification_platform: SharedThreadNotificationPlatform,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::favicon::init(actions.clone(), cx);
        crate::localization::set_language(crate::settings::DeviceSettings::load().language);
        let project_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search projects...")));
        cx.subscribe(&project_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let scope_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search projects...")));
        cx.subscribe(&scope_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr("Ask anything. @ files, $ skills, / commands"))
                // The web's `min-h-[2lh]` and `max-h-52`.
                .auto_grow(2, 9)
                // Enter sends; Shift+Enter inserts a newline.
                .submit_on_enter(true)
        });
        // The send button enables with content.
        cx.subscribe(&composer, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { shift: false, .. } => this.submit(cx),
            _ => {}
        })
        .detach();
        let view = cx.weak_entity();
        let permissions = cx.new(|_| PermissionsPanel {
            view,
            selected: RuntimeMode::FullAccess,
            preview: None,
        });
        let model_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search models...")));
        cx.subscribe(&model_search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.model_ui.highlight = 0;
                this.model_ui.focus = model_picker::Focus::List;
                cx.notify();
            }
        })
        .detach();
        let branch_picker = cx.new(|cx| BranchPicker::new(actions.clone(), window, cx));
        cx.subscribe(
            &branch_picker,
            |this, _, event: &branch_picker::Event, cx| this.on_branch_event(event, cx),
        )
        .detach();
        let add_to_machine =
            cx.new(|cx| add_to_machine::AddToMachine::new(actions.clone(), window, cx));
        cx.subscribe(
            &add_to_machine,
            |this, _, notice: &add_to_machine::Notice, cx| {
                let kind = if notice.error {
                    ToastKind::Error
                } else {
                    ToastKind::Info
                };
                let toast = Toast::new(notice.title.clone()).kind(kind);
                let toast = match &notice.description {
                    Some(description) => toast.description(description.clone()),
                    None => toast,
                };
                this.toasts.update(cx, |toasts, cx| {
                    toasts.add(toast, cx);
                });
            },
        )
        .detach();
        let settings = cx.new(|cx| {
            settings::SettingsDialog::new_with_notification_platform(
                actions.clone(),
                notification_platform.clone(),
                window,
                cx,
            )
        });
        cx.subscribe(&settings, |this, _, notice: &add_to_machine::Notice, cx| {
            this.toast_notice(notice, cx)
        })
        .detach();
        let welcome = cx.new(|cx| welcome_view::WelcomeView::new(actions.clone(), cx));
        cx.subscribe_in(
            &settings,
            window,
            |this, _, event: &settings::SettingsEvent, window, cx| match event {
                settings::SettingsEvent::OpenThread {
                    environment,
                    thread_id,
                } => this.open_thread_target(environment, thread_id, window, cx),
                settings::SettingsEvent::NotificationsChanged { mode, in_app } => {
                    this.set_notification_preferences(*mode, *in_app, cx)
                }
                settings::SettingsEvent::LanguageChanged(language) => {
                    crate::localization::set_language(*language);
                    this.refresh_localized_placeholders(window, cx);
                    cx.notify();
                }
                settings::SettingsEvent::NotificationPermissionChanged => {
                    this.invalidate_notification_delivery();
                }
                settings::SettingsEvent::AppearanceChanged => {
                    this.apply_appearance_widths(cx);
                }
                settings::SettingsEvent::NavigationEntriesChanged(entries) => {
                    this.set_navigation_entries(*entries, cx)
                }
                settings::SettingsEvent::OpenWelcome { environment, label } => {
                    this.open_welcome(environment, label, window, cx)
                }
                settings::SettingsEvent::PopoutWindowsChanged(enabled) => {
                    this.popout_windows_enabled = *enabled;
                    cx.notify();
                }
            },
        )
        .detach();
        let card = cx.new(|cx| DetailsCard::new(actions.clone(), window, cx));
        cx.subscribe(&card, |this, _, _: &OpenDiff, cx| this.open_diff(cx))
            .detach();
        cx.subscribe(
            &card,
            |this, _, event: &crate::details_card::ServerPreviewOpened, cx| {
                this.show_linked_server_preview(event, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &card,
            window,
            |this, _, event: &crate::details_card::OpenThread, window, cx| {
                if this.primary_environment_id.as_deref() == Some(event.environment.as_str()) {
                    this.open_thread(Some(event.thread_id.clone()), cx);
                } else {
                    this.open_thread_target(&event.environment, &event.thread_id, window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &card,
            window,
            |this, _, event: &crate::details_card::OpenRelated, window, cx| {
                this.open_side_thread_target(
                    &event.environment,
                    &event.thread_id,
                    &event.title,
                    crate::settings::SideThreadOpenIntent::Primary,
                    window,
                    cx,
                );
            },
        )
        .detach();
        cx.subscribe_in(
            &card,
            window,
            |this, _, script: &crate::details_card::RunProjectScript, window, cx| {
                this.launch_project_action(&script.0, window, cx);
            },
        )
        .detach();
        let project_source =
            cx.new(|cx| project_source::ProjectSource::new(actions.clone(), window, cx));
        cx.subscribe_in(&card, window, |this, _, OpenPublish(cwd), window, cx| {
            this.refresh_project_sources(cx);
            this.project_source.update(cx, |dialog, cx| {
                dialog.open_publish(cwd.clone(), window, cx)
            });
        })
        .detach();
        cx.subscribe(
            &project_source,
            |this, _, event: &project_source::Outcome, cx| match event {
                project_source::Outcome::AddFolder(path) => this.create_project(path, cx),
                project_source::Outcome::Added {
                    primary: true,
                    project,
                    ..
                } => {
                    this.adding_project = Some(project.clone());
                    this.open_added_project(cx);
                }
                project_source::Outcome::Added {
                    primary: false,
                    label,
                    ..
                } => {
                    this.toast_notice(
                        &add_to_machine::Notice {
                            title: format!("Project added on {label}"),
                            description: None,
                            error: false,
                        },
                        cx,
                    );
                }
                project_source::Outcome::Published => {
                    this.card.update(cx, |card, _| card.refresh_status())
                }
            },
        )
        .detach();
        let pull_request_panel = cx.new({
            let actions = actions.clone();
            move |_| pull_request_panel::PullRequestPanel::new(actions)
        });
        let device_settings = crate::settings::DeviceSettings::load();
        let notification_settings = NotificationSettingsSnapshot {
            mode: device_settings.notification_mode,
            in_app: device_settings.in_app_notifications,
        };
        let (notification_activation_tx, notification_activation_rx) =
            async_channel::unbounded::<NotificationActivation>();
        let (notification_delivery_tx, notification_delivery_rx) =
            async_channel::unbounded::<NotificationDeliveryEvent>();
        cx.spawn(async move |this, cx| {
            while let Ok(activation) = notification_activation_rx.recv().await {
                if this
                    .update(cx, |this, cx| this.activate_notification(activation, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = notification_delivery_rx.recv().await {
                if this
                    .update(cx, |this, cx| match event {
                        NotificationDeliveryEvent::Permission(result) => {
                            this.apply_notification_permission(result, cx)
                        }
                        NotificationDeliveryEvent::Delivered(result) => {
                            this.apply_notification_delivery(result, cx)
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let notification_activation = cx.observe_window_activation(window, |this, window, cx| {
            this.invalidate_notification_delivery();
            if window.is_window_active() {
                this.clear_pending_notifications(cx);
            }
        });
        let window_closed = {
            let this = cx.entity();
            cx.on_window_closed(move |cx, id| {
                this.update(cx, |this, cx| this.on_popout_window_closed(id, cx));
            })
        };
        let preview_keys = {
            let view = cx.weak_entity();
            Some(cx.intercept_keystrokes(move |event, window, cx| {
                let handled = view
                    .update(cx, |this, _| {
                        this.preview_key_intercept(&event.keystroke, window)
                    })
                    .unwrap_or(false);
                if handled {
                    cx.stop_propagation();
                }
            }))
        };
        #[cfg(test)]
        let dictation_audio = crate::voice_audio::detached();
        #[cfg(not(test))]
        let dictation_audio = crate::voice_audio::system();
        Self {
            status,
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search")),
            project_search,
            composer,
            settled_shown: SETTLED_TAIL_INITIAL_COUNT,
            shelves: [false; 3],
            collapsed_groups: HashSet::new(),
            draft_group: None,
            group_dialog: None,
            group_operation: None,
            group_calls: HashMap::new(),
            sidebar_open: true,
            sidebar_overlay_open: false,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            rendered_sidebar_width: Cell::new(SIDEBAR_DEFAULT_WIDTH),
            brand_width: Rc::new(Cell::new(0.)),
            composer_height: Rc::new(Cell::new(0.)),
            reserved_composer_height: Cell::new(0.),
            send_hovered: false,
            dictation: crate::dictation::Dictation::new(dictation_audio),
            dictation_task: None,
            dictation_next_token: crate::dictation::TOKEN_BASE,
            dictation_pending_status: None,
            dictation_destination: None,
            dictation_error: None,
            permissions_open: false,
            workspace_open: false,
            host_open: false,
            host_highlight: 0,
            workspace_highlight: 0,
            workspace_keys: None,
            draft_worktrees: HashMap::new(),
            env_modes: HashMap::new(),
            draft_bases: HashMap::new(),
            branch_picker,
            model_open: false,
            model_search,
            model_picks: HashMap::new(),
            model_ui: model_picker::State::default(),
            model_keys: None,
            selected_thread: None,
            transcript: None,
            thread_details: None,
            html_source: None,
            html_artifacts: HashMap::new(),
            chat_width: settings_appearance::runtime().chat_width,
            html_preview_width: settings_appearance::runtime().html_preview_width,
            // Overdraw keeps a screenful of rows measured beyond each edge.
            transcript_list: ListState::new(0, ListAlignment::Top, px(600.)),
            linked_thread: None,
            linked_transcript_list: ListState::new(0, ListAlignment::Top, px(600.)),
            panel_linked_thread: None,
            panel_linked_transcript_list: ListState::new(0, ListAlignment::Top, px(600.)),
            minimap_items: Vec::new(),
            minimap_hover: None,
            runtime_mode: None,
            permissions,
            selected_project: None,
            history: History::default(),
            picker_open: false,
            project_scope: Vec::new(),
            scope_open: false,
            scope_search,
            adding_project: None,
            picker_trigger: Rc::default(),
            picker_order: None,
            environments: Vec::new(),
            session_permissions: HashMap::new(),
            session_permission_generations: HashMap::new(),
            primary_environment_id: None,
            providers: None,
            linked_providers: HashMap::new(),
            keybindings: Default::default(),
            branches: HashMap::new(),
            branches_requested: HashSet::new(),
            details_closed: HashSet::new(),
            vcs: HashMap::new(),
            vcs_watching: None,
            linked_vcs: HashMap::new(),
            linked_vcs_watching: None,
            linked_branches: HashMap::new(),
            linked_branches_requested: HashSet::new(),
            linked_thread_details: HashMap::new(),
            right_panel_open: HashSet::new(),
            previews: crate::preview::State::default(),
            browser_views: floating_preview::BrowserViews::default(),
            device_views: floating_preview::DeviceViews::default(),
            _preview_keys: preview_keys,
            preview_sheet: right_panel::is_sheet(f32::from(window.viewport_size().width)),
            right_panel_width: right_panel::DEFAULT_WIDTH,
            diffs: HashMap::new(),
            diffs_requested: HashSet::new(),
            diff_list: cx.new(|_| right_panel::DiffList::new()),
            pull_request_tabs: HashMap::new(),
            right_panel_active: HashMap::new(),
            right_panel_thread_tabs: HashMap::new(),
            panel_panes: HashMap::new(),
            watched_threads: HashMap::new(),
            pull_request_panel: pull_request_panel.clone(),
            pull_requests_open: false,
            pull_requests_page: cx.new({
                let actions = actions.clone();
                move |_| pull_requests_page::PullRequestsPage::new(actions, pull_request_panel)
            }),
            issues_open: false,
            issues_page: cx.new(|_| issues_page::IssuesPage::new()),
            issue_capabilities: HashMap::new(),
            close_confirm: None,
            terminal_open: HashSet::new(),
            terminal_heights: HashMap::new(),
            terminals: HashMap::new(),
            terminal_views: HashMap::new(),
            terminal_attached: Vec::new(),
            terminal_running: HashMap::new(),
            pending_project_actions: HashMap::new(),
            linked_project_settings: HashMap::new(),
            card,
            toasts: cx.new(|cx| ToastHost::new(TOPBAR_HEIGHT, window, cx)),
            usage: cx.new(|cx| usage_dialog::UsageDialog::new(actions.clone(), cx)),
            add_to_machine,
            settings,
            welcome,
            project_source,
            navigation_entries: device_settings.navigation_entries,
            slow_toast: None,
            notification_mode: notification_settings.mode,
            in_app_notifications: notification_settings.in_app,
            notification_platform,
            notification_coordinator: ThreadNotificationCoordinator::new(notification_settings),
            linked_notification_activities: HashMap::new(),
            notification_wake_at_ms: None,
            notification_wake_generation: 0,
            notification_delivery_generation: Arc::default(),
            notification_pending: HashMap::new(),
            notification_badge: Arc::default(),
            notification_activation_tx,
            notification_delivery_tx,
            _notification_activation: notification_activation,
            notification_window: window.window_handle(),
            popouts: Vec::new(),
            popout_windows_enabled: crate::settings_labs::LabsSettings::load()
                .thread_popout_windows,
            _window_closed: window_closed,
            main_width: Cell::new(0.),
            main_lane: CHAT_CONTENT_WIDTH,
            main_chat_insets: (0., 0.),
            panel_lane: CHAT_CONTENT_WIDTH,
            sending: None,
            clear_composer: false,
            attachments: Vec::new(),
            attachment_calls: HashMap::new(),
            attachment_token: ATTACH_TOKEN,
            resume_send: false,
            actions,
        }
    }

    /// `SlowRpcRequestToastCoordinator`: one toast for the list, shown, updated and closed with it.
    fn sync_slow_toast(
        &mut self,
        label: &str,
        requests: &[slow_requests::SlowRequest],
        cx: &mut Context<Self>,
    ) {
        let toast = slow_requests::toast(label, requests);
        self.toasts.update(cx, |toasts, cx| {
            match (requests.is_empty(), self.slow_toast) {
                (true, id) => {
                    if let Some(id) = id {
                        toasts.dismiss(id, cx);
                    }
                    self.slow_toast = None;
                }
                (false, None) => self.slow_toast = Some(toasts.add(toast, cx)),
                (false, Some(id)) => toasts.update(id, toast, cx),
            }
        });
    }

    /// Hands the Labs tab the scope bar's choices and the attached environment's flags.
    /// Every open is a fresh load: a new dialog on General, then the data the app pushes.
    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.read(cx).is_open() {
            return;
        }
        self.cancel_dictation();
        let actions = self.actions.clone();
        let notification_platform = self.notification_platform.clone();
        self.settings = cx.new(|cx| {
            settings::SettingsDialog::new_with_notification_platform(
                actions,
                notification_platform,
                window,
                cx,
            )
        });
        cx.subscribe(
            &self.settings,
            |this, _, notice: &add_to_machine::Notice, cx| this.toast_notice(notice, cx),
        )
        .detach();
        cx.subscribe_in(
            &self.settings,
            window,
            |this, _, event: &settings::SettingsEvent, window, cx| match event {
                settings::SettingsEvent::OpenThread {
                    environment,
                    thread_id,
                } => this.open_thread_target(environment, thread_id, window, cx),
                settings::SettingsEvent::NotificationsChanged { mode, in_app } => {
                    this.set_notification_preferences(*mode, *in_app, cx)
                }
                settings::SettingsEvent::LanguageChanged(language) => {
                    crate::localization::set_language(*language);
                    this.refresh_localized_placeholders(window, cx);
                    cx.notify();
                }
                settings::SettingsEvent::NotificationPermissionChanged => {
                    this.invalidate_notification_delivery();
                }
                settings::SettingsEvent::AppearanceChanged => {
                    this.apply_appearance_widths(cx);
                }
                settings::SettingsEvent::NavigationEntriesChanged(entries) => {
                    this.set_navigation_entries(*entries, cx)
                }
                settings::SettingsEvent::OpenWelcome { environment, label } => {
                    this.open_welcome(environment, label, window, cx)
                }
                settings::SettingsEvent::PopoutWindowsChanged(enabled) => {
                    this.popout_windows_enabled = *enabled;
                    cx.notify();
                }
            },
        )
        .detach();
        self.sync_labs(cx);
        self.settings.update(cx, |settings, cx| {
            for (environment, config) in &self.linked_project_settings {
                settings.set_voice_cloud_capability(
                    environment,
                    config.cloud_voice_transcription(),
                    cx,
                );
            }
        });
        self.settings
            .update(cx, |settings, cx| settings.open(window, cx));
        cx.notify();
    }

    fn set_navigation_entries(&mut self, entries: NavigationEntries, cx: &mut Context<Self>) {
        if self.navigation_entries == entries {
            return;
        }
        self.navigation_entries = entries;
        cx.notify();
    }

    /// The environments the Issues page can read. A target names its own connection: an issue is
    /// always opened through the environment that owns the project the row came from.
    fn issue_targets(&self) -> Vec<issues_page::Target> {
        use issues_page::Access;
        let access = |permission: Option<&PermissionState>| match permission {
            Some(state) if state.grants(ScopeRequirement::OrchestrationRead) => Access::Ready,
            Some(_) => Access::Denied,
            None => Access::Unknown,
        };
        let mut targets = Vec::new();
        if let Status::Connected {
            environment_id,
            label,
            ..
        } = &self.status
            && self
                .issue_capabilities
                .get(environment_id)
                .copied()
                .unwrap_or(false)
        {
            targets.push(issues_page::Target {
                environment: environment_id.clone(),
                label: if label.is_empty() {
                    "Primary".to_owned()
                } else {
                    label.clone()
                },
                access: access(self.session_permissions.get(environment_id)),
                sender: Some(self.actions.clone()),
            });
        }
        for other in &self.environments {
            if !self
                .issue_capabilities
                .get(&other.id)
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            let sender = other
                .connected
                .then(|| crate::environments::sender(&other.id))
                .flatten();
            let access = if !other.connected || sender.is_none() {
                Access::Offline
            } else {
                access(self.session_permissions.get(&other.id))
            };
            targets.push(issues_page::Target {
                environment: other.id.clone(),
                label: other.label.clone(),
                access,
                sender,
            });
        }
        targets
    }

    fn issues_supported_somewhere(&self) -> bool {
        self.issue_capabilities.values().any(|supported| *supported)
    }

    fn open_issues(&mut self, cx: &mut Context<Self>) {
        let targets = self.issue_targets();
        self.issues_page
            .update(cx, |page, cx| page.open(targets, cx));
    }

    fn refresh_issues_access(&mut self, cx: &mut Context<Self>) {
        let targets = self.issue_targets();
        self.issues_page
            .update(cx, |page, cx| page.set_targets(targets, cx));
    }

    fn refresh_localized_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project_search.update(cx, |state, cx| {
            state.set_placeholder(tr("Search projects..."), window, cx)
        });
        self.scope_search.update(cx, |state, cx| {
            state.set_placeholder(tr("Search projects..."), window, cx)
        });
        self.composer.update(cx, |state, cx| {
            state.set_placeholder(
                tr("Ask anything. @ files, $ skills, / commands"),
                window,
                cx,
            )
        });
        self.model_search.update(cx, |state, cx| {
            state.set_placeholder(tr("Search models..."), window, cx)
        });
        self.card.update(cx, |card, cx| {
            card.refresh_localized_placeholders(window, cx)
        });
    }

    fn set_notification_preferences(
        &mut self,
        mode: crate::settings::NotificationMode,
        in_app: bool,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_notification_delivery();
        self.notification_mode = mode;
        self.in_app_notifications = in_app;
        self.notification_coordinator
            .set_settings(NotificationSettingsSnapshot { mode, in_app });
        if !mode.has_desktop_notifications() {
            self.clear_pending_notifications(cx);
        }
        self.sync_notifications_from_status(cx);
    }

    fn invalidate_notification_delivery(&self) {
        self.notification_delivery_generation
            .fetch_add(1, Ordering::Relaxed);
    }

    fn sync_notifications_from_status(&mut self, cx: &mut Context<Self>) {
        let connected = match &self.status {
            Status::Connected {
                environment_id,
                shell: Some(shell),
                ..
            } => Some((
                environment_id.clone(),
                shell.notification_activities.clone(),
            )),
            _ => None,
        };
        if let Some((environment_id, activities)) = connected {
            let output =
                self.notification_coordinator
                    .observe(&environment_id, &activities, unix_now_ms());
            self.apply_notification_output(output, cx);
        } else if let Some(environment_id) = self.primary_environment_id.clone() {
            self.notification_coordinator
                .disconnect_environment(&environment_id);
            self.clear_notifications_for_environment(&environment_id, cx);
            self.schedule_notification_wake(None, cx);
        } else {
            self.invalidate_notification_delivery();
            self.notification_coordinator.disconnect();
            self.clear_pending_notifications(cx);
            self.schedule_notification_wake(None, cx);
        }
        let eligible: HashSet<String> = self
            .notification_pending
            .values()
            .map(|notification| notification.environment_id.clone())
            .filter(|environment| self.notification_environment_eligible(environment))
            .collect();
        let pending = self.notification_pending.len();
        self.notification_pending
            .retain(|_, notification| eligible.contains(&notification.environment_id));
        if self.notification_pending.len() != pending {
            self.sync_notification_badge(cx);
        }
    }

    fn linked_environment_notification_eligible(&self, environment: &str) -> bool {
        self.environments
            .iter()
            .any(|candidate| candidate.id == environment && candidate.connected)
            && self
                .session_permissions
                .get(environment)
                .is_some_and(|state| state.grants(ScopeRequirement::OrchestrationRead))
    }

    fn notification_environment_eligible(&self, environment: &str) -> bool {
        if self.primary_environment_id.as_deref() == Some(environment) {
            return matches!(
                &self.status,
                Status::Connected { environment_id, shell: Some(_), .. }
                    if environment_id == environment
            );
        }
        self.linked_environment_notification_eligible(environment)
    }

    fn sync_linked_notifications(&mut self, environment: &str, cx: &mut Context<Self>) {
        if !self.linked_environment_notification_eligible(environment) {
            return;
        }
        let Some(activities) = self
            .linked_notification_activities
            .get(environment)
            .cloned()
        else {
            return;
        };
        let output = self
            .notification_coordinator
            .observe(environment, &activities, unix_now_ms());
        self.apply_notification_output(output, cx);
    }

    fn clear_notifications_for_environment(&mut self, environment: &str, cx: &mut Context<Self>) {
        self.invalidate_notification_delivery();
        let pending = self.notification_pending.len();
        self.notification_pending
            .retain(|_, notification| notification.environment_id != environment);
        if self.notification_pending.len() != pending {
            self.sync_notification_badge(cx);
        }
    }

    fn notification_app_active(&self, cx: &mut Context<Self>) -> bool {
        cx.active_window()
            .and_then(|window| {
                window
                    .update(cx, |_, window, _| window.is_window_active())
                    .ok()
            })
            .unwrap_or(false)
    }

    fn apply_notification_output(&mut self, output: CoordinatorOutput, cx: &mut Context<Self>) {
        if !output.events.is_empty() {
            let settings = NotificationSettingsSnapshot {
                mode: self.notification_mode,
                in_app: self.in_app_notifications,
            };
            let app_active = self.notification_app_active(cx);
            let sound_supported = settings.mode.has_notification_sound()
                && self.notification_platform.sound_supported();
            let (active_environment, active_thread) = self.active_notification_thread();
            let active_environment = active_environment.map(str::to_owned);
            let active_thread = active_thread.map(str::to_owned);
            let mut played_sounds = HashSet::new();
            for event in &output.events {
                for delivery in thread_notifications::plan_delivery_for_environment(
                    event,
                    settings,
                    app_active,
                    active_environment.as_deref(),
                    active_thread.as_deref(),
                    false,
                    NotificationPermission::NotDetermined,
                    sound_supported,
                ) {
                    if let NotificationDelivery::Sound(kind) = &delivery
                        && !played_sounds.insert(*kind)
                    {
                        continue;
                    }
                    self.deliver_notification(delivery, cx);
                }
            }
            if !app_active && settings.mode.has_desktop_notifications() {
                let mut by_environment: Vec<(
                    String,
                    Vec<thread_notifications::ObservedNotification>,
                )> = Vec::new();
                for event in output.events {
                    match by_environment
                        .iter_mut()
                        .find(|(environment, _)| *environment == event.environment_id)
                    {
                        Some((_, events)) => events.push(event),
                        None => by_environment.push((event.environment_id.clone(), vec![event])),
                    }
                }
                for (environment_id, events) in by_environment {
                    self.schedule_notification_permission(environment_id, events, settings, cx);
                }
            }
        }
        self.schedule_notification_wake(output.wake_at_ms, cx);
    }

    fn active_notification_thread(&self) -> (Option<&str>, Option<&str>) {
        if let Some(linked) = &self.linked_thread {
            return (
                Some(linked.environment.as_str()),
                Some(linked.thread_id.as_str()),
            );
        }
        match &self.status {
            Status::Connected { environment_id, .. } => (
                Some(environment_id.as_str()),
                self.selected_thread.as_deref(),
            ),
            _ => (None, None),
        }
    }

    fn schedule_notification_permission(
        &mut self,
        environment_id: String,
        events: Vec<thread_notifications::ObservedNotification>,
        settings: NotificationSettingsSnapshot,
        cx: &mut Context<Self>,
    ) {
        if !self.notification_environment_eligible(&environment_id) {
            return;
        }
        let fence = NotificationDeliveryFence {
            generation: self
                .notification_delivery_generation
                .load(Ordering::Relaxed),
            environment_id,
            settings,
        };
        let platform = self.notification_platform.clone();
        let events_tx = self.notification_delivery_tx.clone();
        cx.background_executor()
            .spawn(async move {
                let permission = match platform.capability() {
                    Ok(()) => match platform.permission() {
                        Ok(NotificationPermission::Granted) => platform.permission(),
                        other => other,
                    },
                    Err(error) => Err(error),
                };
                let _ = events_tx
                    .send(NotificationDeliveryEvent::Permission(
                        NotificationPermissionResult {
                            fence,
                            events,
                            permission,
                        },
                    ))
                    .await;
            })
            .detach();
    }

    fn notification_fence_is_current(
        &self,
        fence: &NotificationDeliveryFence,
        cx: &mut Context<Self>,
    ) -> bool {
        self.notification_delivery_generation
            .load(Ordering::Relaxed)
            == fence.generation
            && self.notification_environment_eligible(&fence.environment_id)
            && NotificationSettingsSnapshot {
                mode: self.notification_mode,
                in_app: self.in_app_notifications,
            } == fence.settings
            && !self.notification_app_active(cx)
    }

    fn apply_notification_permission(
        &mut self,
        result: NotificationPermissionResult,
        cx: &mut Context<Self>,
    ) {
        let NotificationPermissionResult {
            fence,
            events,
            permission,
        } = result;
        if !self.notification_fence_is_current(&fence, cx) {
            return;
        }
        let permission = match permission {
            Ok(permission) => permission,
            Err(error) => {
                eprintln!("[notifications] could not read permission: {error}");
                return;
            }
        };
        if permission != NotificationPermission::Granted {
            return;
        }
        let (active_environment, active_thread) = self.active_notification_thread();
        let active_environment = active_environment.map(str::to_owned);
        let active_thread = active_thread.map(str::to_owned);
        for event in &events {
            for delivery in thread_notifications::plan_delivery_for_environment(
                event,
                fence.settings,
                false,
                active_environment.as_deref(),
                active_thread.as_deref(),
                true,
                permission,
                false,
            ) {
                if let NotificationDelivery::Desktop(notification) = delivery {
                    self.deliver_desktop_notification(notification, fence.clone(), cx);
                }
            }
        }
    }

    fn deliver_desktop_notification(
        &mut self,
        notification: DesktopNotification,
        fence: NotificationDeliveryFence,
        cx: &mut Context<Self>,
    ) {
        let platform = self.notification_platform.clone();
        let activation = self.notification_activation_tx.clone();
        let delivery_tx = self.notification_delivery_tx.clone();
        let generation = self.notification_delivery_generation.clone();
        let delivered = notification.clone();
        cx.background_executor()
            .spawn(async move {
                if generation.load(Ordering::Relaxed) != fence.generation {
                    return;
                }
                let result = platform.deliver(&notification, activation);
                let _ = delivery_tx
                    .send(NotificationDeliveryEvent::Delivered(
                        NotificationDeliveryResult {
                            fence,
                            notification: delivered,
                            result,
                        },
                    ))
                    .await;
            })
            .detach();
    }

    fn apply_notification_delivery(
        &mut self,
        delivery: NotificationDeliveryResult,
        cx: &mut Context<Self>,
    ) {
        let NotificationDeliveryResult {
            fence,
            notification,
            result,
        } = delivery;
        if !self.notification_fence_is_current(&fence, cx) {
            return;
        }
        if let Err(error) = result {
            eprintln!("[notifications] could not deliver: {error}");
            return;
        }
        self.notification_pending
            .insert(notification.id.clone(), notification);
        self.sync_notification_badge(cx);
    }

    fn sync_notification_badge(&mut self, cx: &mut Context<Self>) {
        let count = self.notification_pending.len();
        if self
            .notification_badge
            .requested
            .swap(count, Ordering::Relaxed)
            == count
        {
            return;
        }
        if !self.notification_platform.badge_supported() {
            return;
        }
        let badge = self.notification_badge.clone();
        let platform = self.notification_platform.clone();
        cx.background_executor()
            .spawn(async move {
                let Ok(_update) = badge.updates.lock() else {
                    return;
                };
                if badge.requested.load(Ordering::Relaxed) != count {
                    return;
                }
                if let Err(error) = platform.set_badge(count) {
                    eprintln!("[notifications] could not set the dock badge: {error}");
                }
            })
            .detach();
    }

    fn clear_pending_notifications(&mut self, cx: &mut Context<Self>) {
        self.notification_pending.clear();
        self.sync_notification_badge(cx);
    }

    fn notification_route_environment<'a>(&'a self, environment: &'a str) -> &'a str {
        if self.primary_environment_id.as_deref() == Some(environment) {
            "primary"
        } else {
            environment
        }
    }

    fn open_notification_target(
        &mut self,
        environment: &str,
        thread_id: &str,
        cx: &mut Context<Self>,
    ) {
        let environment = environment.to_owned();
        let thread_id = thread_id.to_owned();
        let window = self.notification_window;
        let view = cx.entity();
        cx.spawn(async move |_, cx| {
            cx.update(|cx| {
                cx.activate(true);
                window
                    .update(cx, |_, window, cx| {
                        window.activate_window();
                        view.update(cx, |this, cx| {
                            this.open_thread_target_with_intent(
                                &environment,
                                &thread_id,
                                crate::settings::SideThreadOpenIntent::Main,
                                window,
                                cx,
                            )
                        });
                    })
                    .ok();
            });
        })
        .detach();
    }

    fn activate_notification(
        &mut self,
        activation: NotificationActivation,
        cx: &mut Context<Self>,
    ) {
        self.notification_pending
            .remove(&activation.notification_id);
        self.sync_notification_badge(cx);
        let environment = self
            .notification_route_environment(&activation.environment_id)
            .to_owned();
        self.open_notification_target(&environment, &activation.thread_id, cx);
    }

    fn deliver_notification(&mut self, delivery: NotificationDelivery, cx: &mut Context<Self>) {
        match delivery {
            NotificationDelivery::Sound(kind) => {
                let _ = self.notification_platform.play_sound(kind);
            }
            NotificationDelivery::Toast(notification) => {
                let kind = match notification.tone {
                    NotificationTone::Success => ToastKind::Success,
                    NotificationTone::Warning => ToastKind::Warning,
                    NotificationTone::Error => ToastKind::Error,
                };
                let view = cx.entity();
                let environment_id = notification.environment_id;
                let thread_id = notification.thread_id;
                let toast = Toast::new(notification.title)
                    .kind(kind)
                    .description(notification.body)
                    .hide_copy()
                    .action(ToastAction::new(tr("Open thread"), move |_, cx| {
                        let environment_id = environment_id.clone();
                        let thread_id = thread_id.clone();
                        view.update(cx, |this, cx| {
                            let environment = this
                                .notification_route_environment(&environment_id)
                                .to_owned();
                            this.open_notification_target(&environment, &thread_id, cx);
                        });
                    }));
                self.toasts.update(cx, |toasts, cx| {
                    toasts.add(toast, cx);
                });
            }
            NotificationDelivery::Desktop(_) => {}
        }
    }

    fn schedule_notification_wake(&mut self, wake_at_ms: Option<i64>, cx: &mut Context<Self>) {
        if self.notification_wake_at_ms == wake_at_ms {
            return;
        }
        self.notification_wake_at_ms = wake_at_ms;
        self.notification_wake_generation = self.notification_wake_generation.wrapping_add(1);
        let Some(wake_at_ms) = wake_at_ms else {
            return;
        };
        let generation = self.notification_wake_generation;
        let wait = wake_at_ms.saturating_sub(unix_now_ms()).max(0) as u64;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(wait))
                .await;
            this.update(cx, |this, cx| {
                if this.notification_wake_generation != generation {
                    return;
                }
                this.notification_wake_at_ms = None;
                let output = this.notification_coordinator.poll(unix_now_ms());
                this.apply_notification_output(output, cx);
            })
            .ok();
        })
        .detach();
    }

    fn toast_notice(&mut self, notice: &add_to_machine::Notice, cx: &mut Context<Self>) {
        let kind = if notice.error {
            ToastKind::Error
        } else {
            ToastKind::Info
        };
        let toast = Toast::new(notice.title.clone()).kind(kind);
        let toast = match &notice.description {
            Some(description) => toast.description(description.clone()),
            None => toast,
        };
        self.toasts.update(cx, |toasts, cx| {
            toasts.add(toast, cx);
        });
    }

    fn archive_visibility(&self) -> crate::settings_archive::EnvironmentVisibility {
        crate::settings_archive::EnvironmentVisibility {
            primary_server_id: self.primary_environment_id.clone(),
            hidden_tags: self
                .providers
                .as_ref()
                .and_then(|catalog| catalog.hidden_thread_tags()),
            live_threads: match &self.status {
                Status::Connected {
                    shell: Some(shell), ..
                } => shell.archive_threads.clone(),
                _ => Default::default(),
            },
        }
    }

    fn sync_archive_visibility(&mut self, cx: &mut Context<Self>) {
        let visibility = self.archive_visibility();
        self.settings.update(cx, |settings, cx| {
            settings.set_archive_visibility("primary".to_owned(), visibility, cx);
        });
    }

    fn sync_labs(&mut self, cx: &mut Context<Self>) {
        self.popout_windows_enabled =
            crate::settings_labs::LabsSettings::load().thread_popout_windows;
        let (label, machine, environment_id, entries) = match &self.status {
            Status::Connected {
                label,
                machine,
                environment_id,
                shell,
                ..
            } => (
                label.clone(),
                *machine,
                environment_id.clone(),
                shell
                    .as_ref()
                    .map(|s| s.project_entries.clone())
                    .unwrap_or_default(),
            ),
            _ => {
                if !matches!(self.status, Status::Starting | Status::Connecting) {
                    self.settings
                        .update(cx, |settings, cx| settings.mark_scope_ready(cx));
                }
                self.sync_sandbox_thread_titles(cx);
                return;
            }
        };
        let label = self
            .providers
            .as_ref()
            .and_then(Catalog::environment_label)
            .map(str::to_owned)
            .unwrap_or(label);
        let machine = self
            .providers
            .as_ref()
            .and_then(Catalog::environment_icon)
            .unwrap_or(machine);
        let mut data = crate::settings_labs::scope_data(
            &environment_id,
            &label,
            machine,
            &crate::config::primary_url(),
            &entries,
            &self.environments,
            &self.session_permissions,
        );
        let (archived, thread_projects) = match &self.status {
            Status::Connected {
                shell: Some(shell), ..
            } => (
                shell.archived_entries.clone(),
                shell
                    .rows
                    .iter()
                    .map(|row| row.project_id.clone())
                    .collect(),
            ),
            _ => (Vec::new(), Vec::new()),
        };
        crate::settings_labs::add_archived(&mut data, &archived);
        let (live, can_organize, environment) = (entries.clone(), self.can_pin(), label.clone());
        let keybindings = self.keybindings.clone();
        let keybinding_editors = self
            .providers
            .as_ref()
            .map(|catalog| catalog.available_editors().to_vec())
            .unwrap_or_default();
        let logs_directory = self
            .providers
            .as_ref()
            .and_then(|catalog| catalog.logs_directory_path().map(str::to_owned));
        let last_editor = self.card.read(cx).last_editor().map(str::to_owned);
        let flags = self.providers.as_ref().map(|c| c.labs_flags());
        let devices = self.providers.as_ref().map(|c| {
            (
                c.devices().clone(),
                crate::settings_devices::project_ids(&entries),
                c.source_control().secret_sources().to_vec(),
            )
        });
        let source_control = self.providers.as_ref().map(|c| c.source_control().clone());
        let projects_config = source_control.clone().unwrap_or_default();
        let projects_catalog = self.providers.clone();
        let threads_catalog = self.providers.clone();
        let issue_tracker_accounts = self
            .providers
            .as_ref()
            .is_some_and(|catalog| catalog.issue_tracker_accounts());
        let issue_tracker_managed = self
            .providers
            .as_ref()
            .and_then(|catalog| catalog.managed_issue_trackers_message());
        let mut environment_projects = HashMap::new();
        environment_projects.insert(
            "primary".to_owned(),
            live.iter()
                .chain(archived.iter())
                .cloned()
                .collect::<Vec<_>>(),
        );
        for other in &self.environments {
            environment_projects.insert(other.id.clone(), other.projects.clone());
        }
        let secrets = self.providers.as_ref().map(|c| c.secrets().clone());
        let server_browser = self.providers.as_ref().is_some_and(|c| c.server_browser());
        let provider_tab = self.providers.as_ref().map(|c| {
            (
                c.secrets().clone(),
                c.instance_rows(),
                c.source_control().secret_sources().to_vec(),
                (c.text_picker(), c.favorites()),
            )
        });
        let project_ids = crate::settings_devices::project_ids(&entries);
        let mut task_projects = crate::settings_scheduled_tasks::ProjectsByEnvironment::new();
        task_projects.insert("primary".to_owned(), project_ids.clone());
        for other in &self.environments {
            task_projects.insert(
                other.id.clone(),
                crate::settings_devices::project_ids(&other.projects),
            );
        }
        let mut archive_projects = task_projects.clone();
        if let Some(primary) = archive_projects.get_mut("primary") {
            for (key, ids) in crate::settings_devices::project_ids(&archived) {
                primary.entry(key).or_default().extend(ids);
            }
        }
        let editor_data = self.scheduled_task_editor_data(&entries);
        let managed_policy = self
            .providers
            .as_ref()
            .and_then(|catalog| catalog.managed_policy.clone());
        let tools = self
            .providers
            .as_ref()
            .map(|catalog| (catalog.tools().clone(), catalog.managed_policy.clone()));
        let maintenance = self
            .providers
            .as_ref()
            .map(|catalog| catalog.maintenance().clone());
        let primary_link_endpoints = self
            .providers
            .as_ref()
            .map(|catalog| {
                catalog
                    .direct_endpoints()
                    .iter()
                    .map(|endpoint| endpoint.http_base_url.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let archive_visibility = self.archive_visibility();
        self.settings.update(cx, |settings, cx| {
            settings.set_primary_environment_id(environment_id.clone(), cx);
            settings.set_primary_link_host(
                self.providers
                    .as_ref()
                    .is_some_and(Catalog::offers_peer_links),
                cx,
            );
            settings.set_primary_link_endpoints(primary_link_endpoints, cx);
            settings.set_labs_data(data, flags, cx);
            settings.set_archive_visibility("primary".to_owned(), archive_visibility, cx);
            if let Some((config, managed_policy)) = tools {
                settings.set_tools_data(Some(config), managed_policy, cx);
            }
            settings.set_about_policy(managed_policy, cx);
            settings.set_scheduled_tasks_projects(task_projects.clone(), cx);
            settings.set_linked_worktree_projects(task_projects.clone(), cx);
            settings.set_source_control_projects(task_projects.clone(), cx);
            settings.set_maintenance_data(maintenance, task_projects, cx);
            settings.set_archive_projects(archive_projects, cx);
            settings.set_scheduled_tasks_editor_data(editor_data, cx);
            if let Some((config, projects, sources)) = devices {
                settings.set_devices_data(config, projects, sources, cx);
            }
            if let Some(config) = source_control {
                settings.set_source_control_catalog(self.providers.clone(), cx);
                settings.set_threads_data(config.clone(), project_ids.clone(), cx);
                settings.set_threads_catalog(threads_catalog.clone(), cx);
                settings.set_worktrees_data(config.clone(), project_ids.clone(), cx);
                settings.set_worktrees_catalog(threads_catalog.clone(), cx);
                settings.set_voice_data(config.clone(), project_ids.clone(), cx);
                settings.set_voice_catalog(self.providers.clone(), cx);
                settings.set_browser_data(config.clone(), project_ids.clone(), server_browser, cx);
                settings.set_source_control_data(config, project_ids, cx);
                settings.set_issue_tracker_facts(
                    "primary".to_owned(),
                    issue_tracker_accounts,
                    issue_tracker_managed,
                    cx,
                );
            }
            if let Some(config) = secrets {
                settings.set_secrets_data(config, cx);
            }
            if let Some((config, instances, sources, pickers)) = provider_tab {
                settings.set_providers_data(config, instances, sources, pickers, cx);
            }
            settings.set_keybindings_data(keybindings.clone(), cx);
            settings.set_diagnostics_logs(
                "primary".to_owned(),
                logs_directory,
                keybinding_editors.clone(),
                last_editor.clone(),
                cx,
            );
            settings.set_keybindings_editors(keybinding_editors, last_editor, cx);
            settings.set_projects_data(
                settings::ProjectsData {
                    live,
                    archived,
                    can_organize,
                    environment,
                    environment_id,
                    machine,
                    thread_projects,
                    config: projects_config,
                    catalog: projects_catalog,
                    keybindings,
                    environment_projects,
                },
                cx,
            );
        });
        self.sync_sandbox_thread_titles(cx);
    }

    /// The quiet shell titles each environment already publishes, keyed by the settings
    /// scope's synthetic `primary` id for the attached environment.
    fn sync_sandbox_thread_titles(&mut self, cx: &mut Context<Self>) {
        let mut titles = HashMap::new();
        if let Some(primary) = self.status.shell_thread_titles() {
            titles.insert("primary".to_owned(), primary.clone());
        }
        for environment in &self.environments {
            titles.insert(environment.id.clone(), environment.thread_titles.clone());
        }
        self.settings.update(cx, |settings, cx| {
            settings.set_sandboxes_thread_titles(titles.clone(), cx);
            settings.set_scheduled_tasks_thread_titles(titles, cx);
        });
    }

    fn open_welcome(
        &mut self,
        environment: &str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = if label.is_empty() {
            match &self.status {
                Status::Connected { label, .. } => label.clone(),
                _ => "Primary".to_owned(),
            }
        } else {
            label.to_owned()
        };
        let access = self.welcome_access(environment);
        let capabilities = self.welcome_capabilities(environment);
        self.welcome.update(cx, |welcome, cx| {
            welcome.open(environment, &label, access, capabilities, window, cx)
        });
        cx.notify();
    }

    fn welcome_capabilities(&self, environment: &str) -> welcome_view::Capabilities {
        let server_id = if environment == "primary" {
            match &self.status {
                Status::Connected { environment_id, .. } => Some(environment_id.as_str()),
                _ => None,
            }
        } else {
            Some(environment)
        };
        let connected = if environment == "primary" {
            matches!(&self.status, Status::Connected { .. })
        } else {
            self.environments
                .iter()
                .any(|other| other.id == environment && other.connected)
        };
        let permission = server_id
            .and_then(|id| self.session_permissions.get(id))
            .cloned()
            .unwrap_or_default();
        let providers_manage = connected && permission.grants(ScopeRequirement::ProvidersManage);
        let pairing_write = crate::settings_access::can_write(&permission, connected);
        let pairing_scopes = if pairing_write {
            crate::settings_access::preset_scopes(
                crate::settings_access::STANDARD_CLIENT_SCOPES,
                &permission,
            )
        } else {
            Vec::new()
        };
        let environment_url = if environment == "primary" {
            crate::config::primary_url()
        } else {
            crate::environment_state::get(environment)
                .map(|state| state.url)
                .unwrap_or_default()
        };
        welcome_view::Capabilities {
            is_primary: environment == "primary",
            providers_manage,
            pairing_write,
            pairing_scopes,
            environment_url,
        }
    }

    fn welcome_access(&self, environment: &str) -> welcome_view::Access {
        use welcome_view::Access;
        let server_id = if environment == "primary" {
            match &self.status {
                Status::Connected { environment_id, .. } => environment_id.as_str(),
                _ => return Access::Unavailable,
            }
        } else if self
            .environments
            .iter()
            .any(|other| other.id == environment && other.connected)
        {
            environment
        } else {
            return Access::Unavailable;
        };
        match self.session_permissions.get(server_id) {
            Some(state) if state.grants(ScopeRequirement::OrchestrationRead) => {
                if state.grants(ScopeRequirement::OrchestrationOperate) {
                    Access::ReadWrite
                } else {
                    Access::ReadOnly
                }
            }
            _ => Access::NoRead,
        }
    }

    fn refresh_welcome_access(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.welcome.read(cx).target().map(str::to_owned) else {
            return;
        };
        let access = self.welcome_access(&environment);
        let capabilities = self.welcome_capabilities(&environment);
        self.welcome.update(cx, |welcome, cx| {
            welcome.set_access(access, cx);
            welcome.set_capabilities(capabilities, cx);
        });
    }

    /// Opens a thread on the environment that owns it. The attached environment uses its
    /// in-window route; a linked environment uses the connection this app already follows.
    fn open_thread_target(
        &mut self,
        environment: &str,
        thread_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_thread_target_with_intent(
            environment,
            thread_id,
            crate::settings::SideThreadOpenIntent::Primary,
            window,
            cx,
        );
    }

    fn open_thread_target_with_intent(
        &mut self,
        environment: &str,
        thread_id: &str,
        intent: crate::settings::SideThreadOpenIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if environment == "primary" {
            self.settings
                .update(cx, |settings, cx| settings.close(window, cx));
            self.open_thread(Some(thread_id.to_owned()), cx);
            return;
        }
        let Some(target) = self
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
        else {
            return;
        };
        if !target.connected {
            return;
        }
        // Opening is a read, and the row is only offered by surfaces that already require it.
        // Do not route around the owning environment's session permission.
        if !self
            .session_permissions
            .get(environment)
            .is_some_and(|state| state.grants(ScopeRequirement::OrchestrationRead))
        {
            return;
        }
        let preference = self.settings.read(cx).side_thread_open_target();
        let target = crate::settings::resolve_side_thread_open_target(
            preference,
            intent,
            self.side_panel_available(),
        );
        let same_target = |linked: &LinkedThread| {
            linked.environment == environment && linked.thread_id == thread_id
        };
        let already_open = match target {
            crate::settings::SideThreadOpenTarget::Panel => {
                self.panel_linked_thread.as_ref().is_some_and(same_target)
            }
            crate::settings::SideThreadOpenTarget::Main => {
                self.linked_thread.as_ref().is_some_and(same_target)
            }
        };
        let opened = match target {
            crate::settings::SideThreadOpenTarget::Panel => {
                self.open_linked_thread_in_panel(environment, thread_id, window, cx)
                    || self.open_linked_thread(environment, thread_id, window, cx)
            }
            crate::settings::SideThreadOpenTarget::Main => {
                self.open_linked_thread(environment, thread_id, window, cx)
            }
        };
        if opened {
            if !already_open && let Some(sender) = crate::environments::sender(environment) {
                let visited_at = self
                    .environments
                    .iter()
                    .find(|candidate| candidate.id == environment)
                    .and_then(|candidate| candidate.thread_scopes.get(thread_id))
                    .and_then(|scope| scope.updated_at_ms);
                let _ = sender.try_send(visit_thread_action(thread_id, visited_at));
            }
            return;
        }
        // The followed connection can be gone while its environment is still reachable in a
        // browser with its own session.
        let Some(url) = self
            .environments
            .iter()
            .find(|candidate| candidate.id == environment && candidate.connected)
            .map(|candidate| candidate.url.clone())
            .filter(|url| !url.is_empty())
            .and_then(|base| sandbox_thread_url(&base, environment, thread_id))
        else {
            return;
        };
        cx.open_url(url.as_str());
    }

    fn attached_side_thread_kind(&self, thread_id: &str) -> Option<crate::side_thread::Kind> {
        self.shell()?.side_threads.get(thread_id).copied()
    }

    fn attached_thread_accepts_messages(&self, thread_id: &str) -> bool {
        self.shell().is_some_and(|shell| {
            shell
                .side_threads
                .get(thread_id)
                .is_none_or(|kind| kind.accepts_messages())
        })
    }

    fn selected_thread_accepts_messages(&self) -> bool {
        self.selected_thread
            .as_deref()
            .is_none_or(|thread_id| self.attached_thread_accepts_messages(thread_id))
    }

    fn sync_side_thread_panes(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.shell() else {
            return;
        };
        let updates: Vec<_> = self
            .panel_panes
            .iter()
            .map(|(id, pane)| (pane.clone(), shell.side_threads.get(id).copied()))
            .collect();
        for (pane, kind) in updates {
            pane.update(cx, |pane, cx| pane.set_kind(kind, cx));
        }
    }

    /// Opens a subagent or side chat using the Chat setting. Linked targets keep their
    /// environment-scoped route; attached targets can use a secondary panel subscription.
    fn open_side_thread_target(
        &mut self,
        environment: &str,
        thread_id: &str,
        title: &str,
        intent: crate::settings::SideThreadOpenIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attached =
            environment == "primary" || self.primary_environment_id.as_deref() == Some(environment);
        if !attached {
            self.open_thread_target_with_intent(environment, thread_id, intent, window, cx);
            return;
        }
        let host = self
            .selected_thread
            .clone()
            .filter(|host| host != thread_id);
        let panel_host = host
            .as_ref()
            .and_then(|_| self.preview_thread())
            .filter(|target| target.id != thread_id);
        let target = crate::settings::resolve_side_thread_open_target(
            self.settings.read(cx).side_thread_open_target(),
            intent,
            panel_host.is_some() && self.side_panel_available(),
        );
        if target == crate::settings::SideThreadOpenTarget::Panel
            && let Some(host) = panel_host
        {
            self.open_attached_thread_in_panel(host, thread_id.to_owned(), title, window, cx);
            return;
        }
        self.open_thread(Some(thread_id.to_owned()), cx);
    }

    fn retain_thread(&mut self, thread_id: &str, cx: &mut Context<Self>) {
        let count = self
            .watched_threads
            .entry(thread_id.to_owned())
            .or_insert(0);
        *count += 1;
        if *count == 1 {
            let action = Action::WatchThread {
                thread_id: thread_id.to_owned(),
                watch: true,
            };
            if self.actions.try_send(action).is_err() {
                eprintln!("[ui] could not watch the thread");
            }
        }
        cx.notify();
    }

    fn release_thread(&mut self, thread_id: &str, cx: &mut Context<Self>) {
        let Some(count) = self.watched_threads.get_mut(thread_id) else {
            return;
        };
        *count = count.saturating_sub(1);
        if *count > 0 {
            return;
        }
        self.watched_threads.remove(thread_id);
        let action = Action::WatchThread {
            thread_id: thread_id.to_owned(),
            watch: false,
        };
        if self.actions.try_send(action).is_err() {
            eprintln!("[ui] could not stop watching the thread");
        }
        cx.notify();
    }

    fn apply_appearance_widths(&mut self, cx: &mut Context<Self>) {
        let runtime = settings_appearance::runtime();
        self.set_chat_width(runtime.chat_width, cx);
        self.set_html_preview_width(runtime.html_preview_width, cx);
    }

    fn set_chat_width(&mut self, width: settings_appearance::ChatWidth, cx: &mut Context<Self>) {
        if self.chat_width == width {
            return;
        }
        self.chat_width = width;
        for list in [
            &self.transcript_list,
            &self.linked_transcript_list,
            &self.panel_linked_transcript_list,
        ] {
            let count = list.item_count();
            if count > 0 {
                list.remeasure_items(0..count);
            }
        }
        for popout in &self.popouts {
            let count = popout.list.item_count();
            if count > 0 {
                popout.list.remeasure_items(0..count);
            }
        }
        for pane in self.panel_panes.values() {
            pane.update(cx, |pane, cx| pane.set_chat_width(width, cx));
        }
        cx.notify();
    }

    fn new_thread_pane(
        &mut self,
        thread_id: String,
        title: String,
        kind: Option<crate::side_thread::Kind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ThreadPane> {
        let pane = cx.new(|cx| {
            ThreadPane::new(
                thread_id.clone(),
                title,
                kind,
                self.actions.clone(),
                self.chat_width,
                window,
                cx,
            )
        });
        cx.subscribe(&pane, |this, _, event: &ThreadPaneEvent, cx| {
            let ThreadPaneEvent::OpenInMain(id) = event;
            this.close_thread_pane(id, cx);
            this.open_thread(Some(id.clone()), cx);
        })
        .detach();
        self.retain_thread(&thread_id, cx);
        pane
    }

    fn open_attached_thread_in_panel(
        &mut self,
        host: crate::preview::Thread,
        thread_id: String,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_panel_linked_thread();
        let kind = self.attached_side_thread_kind(&thread_id);
        let pane = match self.panel_panes.get(&thread_id) {
            Some(pane) => {
                pane.update(cx, |pane, cx| {
                    pane.set_title(title.to_owned(), cx);
                    pane.set_kind(kind, cx);
                });
                pane.clone()
            }
            None => {
                self.mark_thread_visited(&thread_id);
                self.new_thread_pane(thread_id.clone(), title.to_owned(), kind, window, cx)
            }
        };
        self.panel_panes.insert(thread_id.clone(), pane);
        let tabs = self
            .right_panel_thread_tabs
            .entry(host.clone())
            .or_default();
        if !tabs.contains(&thread_id) {
            tabs.push(thread_id.clone());
        }
        self.right_panel_active
            .insert(host.clone(), right_panel::Active::Thread(thread_id));
        self.right_panel_open.insert(host);
        self.sync_diff();
        cx.notify();
    }

    /// Removes a tab and releases its secondary subscription once nothing references the pane.
    fn release_thread_pane(&mut self, thread_id: &str, cx: &mut Context<Self>) {
        let still_open = self
            .right_panel_thread_tabs
            .values()
            .any(|tabs| tabs.iter().any(|id| id == thread_id));
        if still_open {
            return;
        }
        if self.panel_panes.remove(thread_id).is_some() {
            self.release_thread(thread_id, cx);
        }
    }

    fn close_thread_pane(&mut self, thread_id: &str, cx: &mut Context<Self>) {
        for tabs in self.right_panel_thread_tabs.values_mut() {
            tabs.retain(|id| id != thread_id);
        }
        self.release_thread_pane(thread_id, cx);
        cx.notify();
    }

    fn rewatch_threads(&mut self, cx: &mut Context<Self>) {
        for thread_id in self.watched_threads.keys() {
            let action = Action::WatchThread {
                thread_id: thread_id.clone(),
                watch: true,
            };
            if self.actions.try_send(action).is_err() {
                eprintln!("[ui] could not rewatch the thread");
            }
        }
        cx.notify();
    }

    fn side_panel_available(&self) -> bool {
        !self.pull_requests_open
            && !self.issues_open
            && self.linked_thread.is_none()
            && self.selected_thread.is_some()
            && self.shell().is_some()
            && self.preview_thread().is_some()
    }

    /// Shows a linked environment's thread in the native window. Returns false when that
    /// environment has no live action channel to select it on.
    fn open_linked_thread(
        &mut self,
        environment: &str,
        thread_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.linked_thread.as_ref().is_some_and(|linked| {
            linked.environment == environment && linked.thread_id == thread_id
        }) {
            self.settings
                .update(cx, |settings, cx| settings.close(window, cx));
            return true;
        }
        self.close_panel_linked_thread();
        let Some(sender) = crate::environments::sender(environment) else {
            return false;
        };
        if sender
            .try_send(Action::SelectThread(Some(thread_id.to_owned())))
            .is_err()
        {
            return false;
        }
        if self.linked_thread.as_ref().is_some_and(|linked| {
            linked.environment != environment || linked.thread_id != thread_id
        }) {
            self.close_linked_thread(cx);
        }
        self.settings
            .update(cx, |settings, cx| settings.close(window, cx));
        self.pull_requests_open = false;
        self.issues_open = false;
        self.clear_html_previews();
        self.cancel_dictation();
        self.linked_thread = Some(LinkedThread {
            environment: environment.to_owned(),
            thread_id: thread_id.to_owned(),
            transcript: None,
        });
        self.linked_transcript_list.reset(0);
        self.linked_transcript_list
            .set_follow_mode(FollowMode::Tail);
        self.sync_vcs();
        cx.notify();
        true
    }

    /// Opens a linked environment's thread in the selected thread's right panel. Returns false
    /// when there is no panel to host it or the environment has no live action channel.
    fn open_linked_thread_in_panel(
        &mut self,
        environment: &str,
        thread_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.side_panel_available() {
            return false;
        }
        if self.panel_linked_thread.as_ref().is_some_and(|linked| {
            linked.environment == environment && linked.thread_id == thread_id
        }) {
            self.settings
                .update(cx, |settings, cx| settings.close(window, cx));
            if let Some(key) = self.preview_thread() {
                self.right_panel_open.insert(key.clone());
                self.right_panel_active.insert(
                    key,
                    right_panel::Active::LinkedThread {
                        environment: environment.to_owned(),
                        thread_id: thread_id.to_owned(),
                    },
                );
            }
            cx.notify();
            return true;
        }
        let Some(sender) = crate::environments::sender(environment) else {
            return false;
        };
        self.close_panel_linked_thread();
        if sender
            .try_send(Action::SelectThread(Some(thread_id.to_owned())))
            .is_err()
        {
            return false;
        }
        self.settings
            .update(cx, |settings, cx| settings.close(window, cx));
        self.pull_requests_open = false;
        self.panel_linked_thread = Some(LinkedThread {
            environment: environment.to_owned(),
            thread_id: thread_id.to_owned(),
            transcript: None,
        });
        self.panel_linked_transcript_list.reset(0);
        self.panel_linked_transcript_list
            .set_follow_mode(FollowMode::Tail);
        if let Some(key) = self.preview_thread() {
            self.right_panel_open.insert(key.clone());
            self.right_panel_active.insert(
                key,
                right_panel::Active::LinkedThread {
                    environment: environment.to_owned(),
                    thread_id: thread_id.to_owned(),
                },
            );
        }
        cx.notify();
        true
    }

    fn linked_thread_title(&self, linked: &LinkedThread) -> String {
        self.environments
            .iter()
            .find(|candidate| candidate.id == linked.environment)
            .and_then(|environment| environment.thread_titles.get(&linked.thread_id))
            .map(|title| title.trim())
            .filter(|title| !title.is_empty())
            .unwrap_or("Open thread")
            .to_owned()
    }

    /// Closes the linked view, cancels an action still waiting for its terminal, and stops its
    /// subscription on the owning environment.
    fn close_linked_thread(&mut self, cx: &mut Context<Self>) {
        if let Some(linked) = self.linked_thread.take() {
            self.clear_html_previews();
            self.sync_vcs();
            let scope = TerminalScope {
                owner: TerminalOwner::Linked(linked.environment.clone()),
                id: linked.thread_id.clone(),
            };
            let cancelled = self
                .pending_project_actions
                .keys()
                .any(|(pending, _)| *pending == scope);
            self.pending_project_actions
                .retain(|(pending, _), _| *pending != scope);
            if cancelled {
                self.sync_terminal(cx);
            }
            if self
                .panel_linked_thread
                .as_ref()
                .is_some_and(|panel| panel.environment == linked.environment)
            {
                return;
            }
            if let Some(sender) = crate::environments::sender(&linked.environment) {
                let _ = sender.try_send(Action::SelectThread(None));
            }
        }
    }

    /// Closes the right panel's linked thread and stops its subscription unless the main linked
    /// view is using the same environment.
    fn close_panel_linked_thread(&mut self) {
        let Some(linked) = self.panel_linked_thread.take() else {
            return;
        };
        self.right_panel_active.retain(|_, active| {
            !matches!(
                active,
                right_panel::Active::LinkedThread { environment, thread_id }
                    if *environment == linked.environment && *thread_id == linked.thread_id
            )
        });
        self.reconcile_html_source();
        if self
            .linked_thread
            .as_ref()
            .is_some_and(|main| main.environment == linked.environment)
        {
            return;
        }
        if let Some(sender) = crate::environments::sender(&linked.environment) {
            let _ = sender.try_send(Action::SelectThread(None));
        }
    }

    pub fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        if let Status::TerminalMetadata {
            environment,
            running_by_thread,
        } = &status
        {
            if self
                .session_permissions
                .get(environment)
                .is_some_and(|permission| !permission.grants_named("terminal:read"))
            {
                return;
            }
            if self.terminal_running.get(environment) != Some(running_by_thread) {
                self.terminal_running
                    .insert(environment.clone(), running_by_thread.clone());
                cx.notify();
            }
            return;
        }
        if let Status::Preview {
            environment,
            update,
        } = status
        {
            if !self
                .session_permissions
                .get(&environment)
                .is_some_and(|permission| {
                    permission.denied_scope(ScopeRequirement::OrchestrationRead)
                })
            {
                self.update_previews(&environment, *update, cx);
            }
            return;
        }
        if let Status::ProjectFailed(message) = status {
            self.adding_project = None;
            self.error_toast("Failed to add project", message, cx);
            return;
        }
        if let Status::ProjectAdded(id) = status {
            self.adding_project = Some(id);
            return self.open_added_project(cx);
        }
        if let Status::SlowRequests { label, requests } = status {
            self.sync_slow_toast(&label, &requests, cx);
            return;
        }
        if let Status::Permissions {
            environment_id,
            generation,
            state,
        } = &status
        {
            let environment_id = environment_id.clone();
            let generation = *generation;
            let state = state.clone();
            let current = self
                .session_permission_generations
                .get(&environment_id)
                .copied();
            let accepted = match &state {
                PermissionState::Unknown => {
                    if current.is_none_or(|current| generation >= current) {
                        self.session_permission_generations
                            .insert(environment_id.clone(), generation);
                        self.session_permissions.remove(&environment_id);
                        true
                    } else {
                        false
                    }
                }
                PermissionState::Known(_) if current == Some(generation) => {
                    self.session_permissions
                        .insert(environment_id.clone(), state.clone());
                    true
                }
                // A response from a socket that has already been replaced.
                PermissionState::Known(_) => false,
            };
            if !accepted {
                return;
            }
            if !state.grants(ScopeRequirement::OrchestrationOperate) {
                self.cancel_dictation_on(&environment_id);
            }
            if !state.grants_named("terminal:read") {
                self.terminal_running.remove(&environment_id);
            }
            if state.denied_scope(ScopeRequirement::OrchestrationRead) {
                self.update_previews(&environment_id, crate::preview::Update::BrowserReset, cx);
                self.update_previews(&environment_id, crate::preview::Update::DeviceReset, cx);
            }
            let has_read = state.grants(ScopeRequirement::OrchestrationRead);
            let linked = self.primary_environment_id.as_deref() != Some(environment_id.as_str());
            if linked {
                if has_read {
                    self.sync_linked_notifications(&environment_id, cx);
                } else {
                    self.notification_coordinator
                        .disconnect_environment(&environment_id);
                    self.clear_notifications_for_environment(&environment_id, cx);
                }
            }
            if !has_read {
                self.clear_html_source_on(&environment_id);
                if self
                    .linked_thread
                    .as_ref()
                    .is_some_and(|linked| linked.environment == environment_id)
                {
                    self.close_linked_thread(cx);
                    cx.notify();
                }
                if self
                    .panel_linked_thread
                    .as_ref()
                    .is_some_and(|linked| linked.environment == environment_id)
                {
                    self.close_panel_linked_thread();
                    cx.notify();
                }
                if !self.popout_environment_is_primary(&environment_id) {
                    self.close_thread_popouts_for_environment(&environment_id, cx);
                }
            }
            crate::server_maintenance::set_maintain(
                &environment_id,
                state.grants(crate::permissions::ScopeRequirement::EnvironmentMaintain),
            );
            let scope_id =
                if self.primary_environment_id.as_deref() == Some(environment_id.as_str()) {
                    "primary".to_owned()
                } else {
                    environment_id
                };
            self.settings.update(cx, |settings, cx| {
                settings.set_environment_permission(&scope_id, state, cx)
            });
            if self.issues_open {
                self.refresh_issues_access(cx);
            }
            self.refresh_welcome_access(cx);
            self.refresh_project_sources(cx);
            self.sync_preview_input_gates();
            cx.notify();
            return;
        }
        if let Status::EnvironmentThemes {
            environment,
            themes,
        } = status
        {
            if self.primary_environment_id.as_deref() == Some(&environment) {
                self.settings.update(cx, |settings, cx| {
                    settings.set_environment_themes(themes, cx)
                });
            }
            return;
        }
        if let Status::EnvironmentProjectSettings {
            environment,
            config,
        } = status
        {
            if !config.cloud_voice_transcription()
                && matches!(&self.dictation_destination, Some(crate::settings_voice::Destination::Cloud { environment: owner, .. }) if owner == &environment)
            {
                self.cancel_dictation();
            }
            self.linked_project_settings
                .insert(environment.clone(), (*config).clone());
            self.project_source.update(cx, |dialog, cx| {
                dialog.set_config(&environment, false, &config, cx)
            });
            self.settings.update(cx, |settings, cx| {
                settings.set_linked_project_config(environment, *config, cx)
            });
            return;
        }
        if let Status::EnvironmentTools {
            environment,
            config,
        } = status
        {
            self.settings.update(cx, |settings, cx| {
                settings.set_environment_tools(environment, *config, cx)
            });
            return;
        }
        if let Status::EnvironmentProviders {
            environment,
            catalog,
        } = status
        {
            self.linked_providers
                .insert(environment.clone(), (*catalog).clone());
            cx.notify();
            self.issue_capabilities
                .insert(environment.clone(), catalog.issues_supported());
            self.welcome.update(cx, |welcome, cx| {
                welcome.set_provider_catalog(&environment, &catalog, cx)
            });
            self.settings.update(cx, |settings, cx| {
                settings.set_environment_provider_catalog(environment, *catalog, cx)
            });
            if self.issues_open {
                self.refresh_issues_access(cx);
            }
            return;
        }
        if let Status::ArchiveVisibility {
            environment,
            hidden_tags,
            live_threads,
        } = status
        {
            self.settings.update(cx, |settings, cx| {
                settings.set_archive_visibility(
                    environment,
                    crate::settings_archive::EnvironmentVisibility {
                        hidden_tags,
                        live_threads,
                        primary_server_id: None,
                    },
                    cx,
                );
            });
            return;
        }
        if let Status::Environment(other) = status {
            let environment_id = other.id.clone();
            if !other.connected {
                self.cancel_dictation_on(&environment_id);
                crate::favicon::reset(Some(&other.id), cx);
                self.terminal_running.remove(&environment_id);
                self.issue_capabilities.insert(other.id.clone(), false);
                if self.issues_open {
                    self.refresh_issues_access(cx);
                }
                self.linked_notification_activities.remove(&environment_id);
                self.notification_coordinator
                    .disconnect_environment(&environment_id);
                self.clear_notifications_for_environment(&environment_id, cx);
                self.session_permissions.remove(&environment_id);
                self.session_permission_generations.remove(&environment_id);
                self.linked_project_settings.remove(&environment_id);
                self.settings.update(cx, |settings, cx| {
                    settings.set_voice_cloud_capability(&environment_id, false, cx);
                });
                self.linked_providers.remove(&environment_id);
                self.linked_thread_details
                    .retain(|(environment, _), _| environment != &environment_id);
                self.linked_vcs
                    .retain(|(environment, _), _| environment != &environment_id);
                self.linked_branches
                    .retain(|(environment, _), _| environment != &environment_id);
                self.linked_branches_requested
                    .retain(|(environment, _)| environment != &environment_id);
                self.sync_preview_input_gates();
                if self
                    .linked_thread
                    .as_ref()
                    .is_some_and(|linked| linked.environment == environment_id)
                {
                    self.close_linked_thread(cx);
                }
                self.close_thread_popouts_for_environment(&environment_id, cx);
                let owner = TerminalOwner::Linked(other.id.clone());
                let cancelled = self
                    .pending_project_actions
                    .keys()
                    .any(|(scope, _)| scope.owner == owner);
                self.pending_project_actions
                    .retain(|(scope, _), _| scope.owner != owner);
                if cancelled {
                    self.sync_terminal(cx);
                }
                if self
                    .panel_linked_thread
                    .as_ref()
                    .is_some_and(|linked| linked.environment == environment_id)
                {
                    self.close_panel_linked_thread();
                }
                self.fail_group_environment(&environment_id, cx);
                self.settings.update(cx, |settings, cx| {
                    settings.set_environment_connected(&environment_id, false, cx);
                    settings.set_environment_permission(
                        &environment_id,
                        PermissionState::Unknown,
                        cx,
                    );
                    settings.archive_disconnected(&environment_id, cx);
                });
            } else {
                self.linked_notification_activities.insert(
                    environment_id.clone(),
                    other.notification_activities.clone(),
                );
            }
            match self.environments.iter_mut().find(|e| e.id == other.id) {
                Some(known) => *known = other,
                None => self.environments.push(other),
            }
            self.sync_linked_notifications(&environment_id, cx);
            self.refresh_welcome_access(cx);
            self.refresh_project_sources(cx);
            self.sync_labs(cx);
            self.sync_vcs();
            return cx.notify();
        }
        if let Status::Keybindings(keybindings) = status {
            keymap::apply(&keybindings, cx);
            self.keybindings = *keybindings;
            self.sync_labs(cx);
            return;
        }
        if let Status::Providers(catalog) = status {
            let issues = catalog.issues_supported();
            if let Status::Connected {
                environment_id,
                label,
                ..
            } = &self.status
            {
                crate::server_maintenance::upsert_descriptor(
                    environment_id,
                    catalog.environment_label().unwrap_or(label),
                    true,
                    catalog.server_maintenance().clone(),
                );
                self.issue_capabilities
                    .insert(environment_id.clone(), issues);
            }
            self.usage
                .update(cx, |usage, cx| usage.set_providers(&catalog, cx));
            self.welcome.update(cx, |welcome, cx| {
                welcome.set_provider_catalog("primary", &catalog, cx)
            });
            self.settings.update(cx, |settings, cx| {
                settings.set_device_approval("primary", &catalog, cx)
            });
            if let Status::Connected { environment_id, .. } = &self.status {
                self.project_source.update(cx, |dialog, cx| {
                    dialog.set_config(environment_id, true, catalog.source_control(), cx)
                });
            }
            self.providers = Some(*catalog);
            if self.issues_open {
                self.refresh_issues_access(cx);
            }
            self.sync_labs(cx);
            if !self.thread_group_menu_available()
                && (self.group_operation.is_some() || self.group_dialog.is_some())
            {
                self.reset_group_operations(cx);
            }
            return cx.notify();
        }
        if let Status::Thread {
            key,
            id,
            transcript,
        } = status
        {
            if key == 0 {
                self.set_transcript(id, transcript);
            } else if let Some(environment) = self.connected_environment_id().map(str::to_owned) {
                self.route_popout_transcript(&environment, key, id, transcript, cx);
            }
            return cx.notify();
        }
        if let Status::ThreadWatch { id, transcript } = status {
            if let Some(pane) = self.panel_panes.get(&id) {
                pane.update(cx, |pane, cx| pane.set_transcript(transcript, cx));
            }
            return;
        }
        if let Status::ThreadDetails { key, id, details } = status {
            if key != 0 {
                return cx.notify();
            }
            if self.selected_thread.as_deref() == Some(id.as_str()) {
                self.thread_details = Some((id, details));
                return cx.notify();
            }
            return;
        }
        if let Status::EnvironmentThread {
            key,
            environment,
            thread_id,
            transcript,
        } = status
        {
            if key == 0 {
                self.set_linked_transcript(&environment, &thread_id, transcript);
            } else {
                self.route_popout_transcript(&environment, key, thread_id, transcript, cx);
            }
            return cx.notify();
        }
        if let Status::EnvironmentThreadDetails {
            environment,
            thread_id,
            details,
        } = status
        {
            let current = self.linked_thread.as_ref().is_some_and(|linked| {
                linked.environment == environment && linked.thread_id == thread_id
            });
            self.linked_thread_details
                .insert((environment, thread_id), details);
            if current {
                return cx.notify();
            }
            return;
        }
        if let Status::Branch { root, branch } = status {
            self.branches.insert(root, branch);
            return cx.notify();
        }
        if let Status::EnvironmentBranch {
            environment,
            root,
            branch,
        } = status
        {
            let current = self
                .linked_thread
                .as_ref()
                .is_some_and(|linked| linked.environment == environment);
            self.linked_branches.insert((environment, root), branch);
            if current {
                return cx.notify();
            }
            return;
        }
        if let Status::Vcs { cwd, status } = status {
            self.vcs.insert(cwd, status);
            return cx.notify();
        }
        if let Status::EnvironmentVcs {
            environment,
            cwd,
            status,
        } = status
        {
            let current = self
                .linked_thread
                .as_ref()
                .is_some_and(|linked| linked.environment == environment);
            self.linked_vcs.insert((environment, cwd), status);
            if current {
                return cx.notify();
            }
            return;
        }
        if let Status::Terminal {
            thread_id,
            terminal_id,
            event,
        } = status
        {
            self.apply_terminal_event(TerminalOwner::Attached, thread_id, terminal_id, event, cx);
            return;
        }
        if let Status::EnvironmentTerminal {
            environment,
            thread_id,
            terminal_id,
            event,
        } = status
        {
            self.apply_terminal_event(
                TerminalOwner::Linked(environment),
                thread_id,
                terminal_id,
                event,
                cx,
            );
            return;
        }
        if let Status::Diff { cwd, diff } = status {
            self.set_diff(cwd, diff);
            return cx.notify();
        }
        if let Status::ArchiveChanged {
            environment,
            change,
        } = status
        {
            self.settings.update(cx, |settings, cx| {
                settings.archive_changed(environment.as_deref().unwrap_or("primary"), &change, cx);
            });
            return;
        }
        if let Status::AccessMutation { token, result } = status {
            if crate::settings_welcome::owns(token) {
                self.welcome.update(cx, |welcome, cx| {
                    welcome.on_access_mutation(token, result, cx)
                });
            } else if crate::settings_access::owns(token) {
                self.settings.update(cx, |settings, cx| {
                    settings.on_access_mutation(token, result, cx)
                });
            }
            return;
        }
        if let Status::PeerLinkCall { token, event } = status {
            if settings::owns_connections_call(token) {
                self.settings.update(cx, |settings, cx| {
                    settings.on_connections_link_call(token, event, cx)
                });
            }
            return;
        }
        if let Status::Call { token, event } = status {
            if floating_preview::owns(token) {
                self.desktop_preview_reply(token, event, cx);
                return;
            }
            if crate::ui::thread_pane::owns(token) {
                for pane in self.panel_panes.values() {
                    pane.update(cx, |pane, cx| pane.on_call(token, event.clone(), cx));
                }
                return;
            }
            if popout::owns(token) {
                self.on_popout_call(token, event, cx);
                return;
            }
            if crate::dictation::owns(token) {
                self.on_dictation_call(token, event, cx);
                return;
            }
            if token == VISIT_THREAD_TOKEN {
                return;
            }
            if group_menu::owns(token) {
                self.on_group_call(token, event, cx);
                return;
            }
            if token >= project_source::TOKEN_BASE {
                self.project_source
                    .update(cx, |dialog, cx| dialog.on_call(token, event, cx));
                return;
            }
            if crate::server_maintenance::owns(token) {
                let _ = crate::server_maintenance::on_call(token, event);
                return;
            }
            if crate::settings_tools::owns(token) {
                self.settings
                    .update(cx, |settings, cx| settings.on_tools_call(token, event, cx));
                return;
            }
            if crate::settings_sandboxes::owns(token) {
                self.settings.update(cx, |settings, cx| {
                    settings.on_sandboxes_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_archive::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_archive_call(token, event, cx)
                });
                return;
            }
            if token >= crate::favicon::TOKEN_BASE {
                crate::favicon::on_call(token, event, cx);
                return;
            }
            if token >= crate::settings_browser::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_browser_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_voice::TOKEN_BASE {
                self.settings
                    .update(cx, |settings, cx| settings.on_voice_call(token, event, cx));
                return;
            }
            if token >= crate::settings_worktrees::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_worktrees_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_threads::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_threads_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_scheduled_tasks::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_scheduled_tasks_call(token, event, cx)
                });
                return;
            }
            if token >= crate::keybinding_rules::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_keybindings_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_projects::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_projects_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_providers::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_providers_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_secrets::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_secrets_call(token, event, cx)
                });
                return;
            }
            if token >= pull_requests_page::TOKEN_BASE {
                self.pull_requests_page
                    .update(cx, |page, cx| page.on_call(token, event, cx));
                return;
            }
            if token >= pull_request_panel::TOKEN_BASE {
                self.pull_request_panel
                    .update(cx, |panel, cx| panel.on_call(token, event, cx));
                return;
            }
            if token >= add_to_machine::TOKEN_BASE {
                self.add_to_machine
                    .update(cx, |dialog, cx| dialog.on_call(token, event, cx));
                return;
            }
            if token >= crate::settings_source_control::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_source_control_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_devices::TOKEN_BASE {
                self.settings.update(cx, |settings, cx| {
                    settings.on_devices_call(token, event, cx)
                });
                return;
            }
            if token >= crate::settings_labs::TOKEN_BASE {
                self.settings
                    .update(cx, |settings, cx| settings.on_labs_call(token, event, cx));
                return;
            }
            if crate::settings_welcome::owns(token) {
                self.welcome
                    .update(cx, |welcome, cx| welcome.on_call(token, event, cx));
                return;
            }
            if token >= usage_dialog::TOKEN_BASE {
                self.usage
                    .update(cx, |usage, cx| usage.on_call(token, event, cx));
                return;
            }
            if token >= ATTACH_TOKEN {
                self.on_attachment_call(token, event, cx);
                return;
            }
            if token >= SEND_TOKEN {
                self.on_send_call(token, event, cx);
                return;
            }
            if token >= branch_picker::TOKEN_BASE {
                self.branch_picker
                    .update(cx, |picker, cx| picker.on_call(token, event, cx));
                return;
            }
            if crate::settings_telemetry_export::owns(token) {
                self.settings.update(cx, |settings, cx| {
                    settings.on_telemetry_export_call(token, event, cx)
                });
                return;
            }
            if crate::settings_access::owns(token) {
                self.settings
                    .update(cx, |settings, cx| settings.on_access_call(token, event, cx));
                return;
            }
            if settings::owns_connections_call(token) {
                self.settings.update(cx, |settings, cx| {
                    settings.on_connections_call(token, event, cx)
                });
                return;
            }
            if crate::settings_maintenance::owns(token) {
                self.settings.update(cx, |settings, cx| {
                    settings.on_maintenance_call(token, event, cx)
                });
                return;
            }
            if crate::settings_diagnostics::owns(token) {
                self.settings.update(cx, |settings, cx| {
                    settings.on_diagnostics_call(token, event, cx)
                });
                return;
            }
            if crate::settings_resource_monitor::owns(token) {
                self.settings.update(cx, |settings, cx| {
                    settings.on_resource_monitor_call(token, event, cx)
                });
                return;
            }
            if token >= issues_page::TOKEN_BASE {
                self.issues_page
                    .update(cx, |page, cx| page.on_call(token, event, cx));
                return;
            }
            self.card
                .update(cx, |card, cx| card.on_call(token, event, cx));
            return;
        }
        if matches!(status, Status::Connecting | Status::Failed(_)) {
            let popout_primary = self
                .connected_environment_id()
                .map(str::to_owned)
                .or_else(|| self.primary_environment_id.clone());
            for popout in &mut self.popouts {
                if popout_primary.as_deref() == Some(popout.environment.as_str())
                    && popout.send_token.take().is_some()
                {
                    popout.sending = false;
                    popout.error =
                        Some("The connection closed before the send was confirmed.".into());
                }
            }
            if let Some(environment_id) = self.primary_environment_id.clone() {
                self.cancel_dictation_on(&environment_id);
                crate::server_maintenance::set_connected(&environment_id, false);
                self.session_permissions.remove(&environment_id);
                self.terminal_running.remove(&environment_id);
                self.sync_preview_input_gates();
                self.clear_html_source_on(&environment_id);
                self.issue_capabilities.insert(environment_id, false);
                if self.issues_open {
                    self.refresh_issues_access(cx);
                }
            }
            self.settings.update(cx, |settings, cx| {
                settings.set_environment_connected("primary", false, cx);
                settings.set_primary_link_host(false, cx);
                settings.set_environment_permission("primary", PermissionState::Unknown, cx);
                settings.archive_disconnected("primary", cx);
                settings.set_about_policy(None, cx);
                settings.clear_labs_flags(cx);
                settings.clear_maintenance(cx);
            });
        }
        if matches!(status, Status::Connecting) {
            crate::favicon::reset(None, cx);
            self.branches_requested.clear();
            self.vcs.clear();
            self.diffs_requested.clear();
            self.settings
                .update(cx, |settings, cx| settings.reset_scheduled_tasks(cx));
            self.pull_request_panel
                .update(cx, |panel, cx| panel.reset(cx));
            if self.pull_requests_open {
                self.pull_requests_page
                    .update(cx, |page, cx| page.reset(cx));
            } else {
                self.pull_requests_page.update(cx, |page, _| page.forget());
            }
            if self.issues_open {
                self.issues_page.update(cx, |page, cx| page.reset(cx));
            } else {
                self.issues_page.update(cx, |page, _| page.forget());
            }
        }
        let access = match &status {
            Status::NotConnected => usage_dialog::Access::Unavailable,
            Status::Starting | Status::Connecting => usage_dialog::Access::Pending,
            Status::Failed(_) => usage_dialog::Access::Offline,
            _ => usage_dialog::Access::Ready,
        };
        let environment = match &status {
            Status::Connected { label, .. } => strip::environment_label(label),
            _ => String::new(),
        };
        self.usage.update(cx, |usage, cx| {
            usage.set_environment(environment);
            usage.set_access(access, cx);
        });
        let titles_changed = match (
            self.status.shell_thread_titles(),
            status.shell_thread_titles(),
        ) {
            (Some(previous), Some(next)) => !std::sync::Arc::ptr_eq(previous, next),
            (None, None) => false,
            _ => true,
        };
        let projects_changed = status.projects_changed(&self.status);
        let connected = matches!(status, Status::Connected { .. });
        let was_connected = matches!(self.status, Status::Connected { .. });
        let project_source_connection_changed = match (&self.status, &status) {
            (
                Status::Connected {
                    environment_id: previous_id,
                    label: previous_label,
                    ..
                },
                Status::Connected {
                    environment_id,
                    label,
                    ..
                },
            ) => previous_id != environment_id || previous_label != label,
            (previous, _) => matches!(previous, Status::Connected { .. }) != connected,
        };
        let archive_reconnected = matches!(status, Status::Connected { shell: Some(_), .. })
            && !matches!(self.status, Status::Connected { shell: Some(_), .. });
        if let Status::Connected { environment_id, .. } = &status {
            if self.primary_environment_id.as_deref() != Some(environment_id.as_str()) {
                if let Some(previous) = self.primary_environment_id.clone() {
                    self.clear_html_source_on(&previous);
                    self.transcript = None;
                    self.close_all_thread_popouts(cx);
                }
                self.reset_group_operations(cx);
                self.pending_project_actions.clear();
                self.draft_group = None;
                self.collapsed_groups.clear();
                self.thread_details = None;
                self.right_panel_thread_tabs.clear();
                self.panel_panes.clear();
                self.watched_threads.clear();
                self.settings.update(cx, |settings, cx| {
                    settings.set_environment_themes(Vec::new(), cx)
                });
                self.invalidate_notification_delivery();
                self.welcome
                    .update(cx, |welcome, cx| welcome.invalidate_primary(cx));
            }
            self.primary_environment_id = Some(environment_id.clone());
        } else {
            self.pending_project_actions.clear();
            self.thread_details = None;
            if self.group_operation.is_some() || self.group_dialog.is_some() {
                self.reset_group_operations(cx);
            }
        }
        self.status = status;
        self.sync_side_thread_panes(cx);
        self.reconcile_html_source();
        self.refresh_welcome_access(cx);
        if connected && !was_connected {
            self.rewatch_threads(cx);
        }
        if project_source_connection_changed {
            self.refresh_project_sources(cx);
        }
        self.sync_notifications_from_status(cx);
        if connected {
            self.sync_archive_visibility(cx);
        }
        if projects_changed {
            self.sync_labs(cx);
        } else if titles_changed {
            self.sync_sandbox_thread_titles(cx);
        }
        if archive_reconnected {
            self.settings
                .update(cx, |settings, cx| settings.archive_reconnected(cx));
        }
        // Thread activity reorders recency on every delta, so the default must not follow it.
        if self.selected_project.is_none() {
            self.selected_project = self
                .shell()
                .and_then(|shell| active_project(None, shell))
                .map(|entry| entry.id.clone());
            if let Some(id) = &self.selected_project {
                self.history.visit(Route {
                    project: Some(id.clone()),
                    thread: None,
                });
            }
        }
        self.open_added_project(cx);
        self.request_branch();
        self.sync_vcs();
        self.sync_terminal(cx);
        self.sync_diff();
        cx.notify();
    }

    /// Sends the composer: a draft launches its thread, an open thread takes a message.
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.linked_thread.is_some() {
            return;
        }
        if !self.selected_thread_accepts_messages() {
            return;
        }
        self.cancel_dictation();
        let text = self.composer.read(cx).value().to_string();
        if !send::can_send(&text, &self.attachments, self.sending.is_some()) {
            return;
        }
        let failed: Vec<String> = self
            .attachments
            .iter()
            .filter(|item| matches!(item.upload, Upload::Failed { .. }))
            .map(|item| item.id.clone())
            .collect();
        if !failed.is_empty() {
            for id in &failed {
                self.start_upload(id, cx);
            }
            self.resume_send = true;
            return cx.notify();
        }
        let planned = {
            let project = self
                .shell()
                .and_then(|shell| active_project(self.selected_project.as_deref(), shell));
            let project_id = project.map(|entry| entry.id.as_str());
            let defaults = self.providers.as_ref().map_or_else(
                || Defaults::resolve(None, None, None),
                |catalog| catalog.defaults(project_id),
            );
            let key = self.details_key();
            let pick = self.model_pick(key.as_deref());
            let trigger = self
                .providers
                .as_ref()
                .and_then(|catalog| catalog.trigger_for(project_id, pick));
            let mode = project
                .and_then(|entry| self.env_modes.get(&entry.id).copied())
                .unwrap_or(defaults.env_mode);
            let current = project
                .and_then(|entry| self.branches.get(&entry.root))
                .and_then(Option::as_ref);
            let base = project.and_then(|entry| self.draft_bases.get(&entry.id));
            let composer = send::Composer {
                thread: self.selected_thread.as_deref(),
                project: project_id,
                group: (self.selected_thread.is_none() && self.thread_groups_enabled())
                    .then(|| self.draft_group.clone())
                    .flatten(),
                text: &text,
                model: trigger.as_ref().map(|trigger| send::Model {
                    instance_id: &trigger.instance_id,
                    slug: &trigger.slug,
                    options: &trigger.options,
                }),
                picked: pick.is_some(),
                runtime_mode: self.runtime_mode.unwrap_or(defaults.runtime_mode),
                workspace: match project.and_then(|entry| self.draft_worktrees.get(&entry.id)) {
                    Some(seed) => Ok(send::Workspace::Existing {
                        worktree_path: &seed.worktree_path,
                        branch: seed.branch.as_deref(),
                    }),
                    None => send::Workspace::resolve(
                        mode,
                        strip::shown_branch(mode, current, base),
                        defaults.start_from_origin,
                    ),
                },
                running: self.thread_running(),
                attachments: &self.attachments,
            };
            send::plan(
                &composer,
                send::Ids {
                    command: command_id(),
                    thread: new_project_id(),
                    message: new_project_id(),
                },
            )
            .map(|plan| (plan, key, project_id.map(str::to_owned)))
        };
        let (plan, from_key, draft_project) = match planned {
            Ok(planned) => planned,
            Err(message) => return self.error_toast("Could not send the message", message, cx),
        };
        let action = Action::Call {
            token: SEND_TOKEN,
            call: plan.call,
            payload: plan.payload,
        };
        if self.actions.try_send(action).is_err() {
            return self.error_toast(
                "Could not send the message",
                "The connection is not ready.".to_owned(),
                cx,
            );
        }
        self.sending = Some(Sending {
            opens: plan.opens,
            from_key,
            draft_project,
            attachments: self
                .attachments
                .iter()
                .map(|item| item.id.clone())
                .collect(),
        });
        cx.notify();
    }

    /// The attach button: the native picker stands in for the web's file input.
    fn attach_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach files".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => this.add_attachments(paths, window, cx),
                Ok(Err(error)) => this.error_toast("Failed to attach files", error.to_string(), cx),
                _ => {}
            })
            .ok();
        })
        .detach();
    }

    /// The web's `addComposerAttachments`: validate, stage and start uploading each file.
    fn add_attachments(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picked: Vec<attachments::Picked> = paths
            .into_iter()
            .map(|path| attachments::Picked {
                name: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                size: std::fs::metadata(&path).map_or(0, |meta| meta.len()),
                path,
            })
            .collect();
        let limit = attachments::staging_limit(
            self.providers
                .as_ref()
                .map(|catalog| catalog.file_upload_limit()),
        );
        let (accepted, error) = attachments::intake(&picked, self.attachments.len(), limit);
        if let Some(message) = error {
            self.message_toast(message, cx);
        }
        let no_project = self.selected_thread.is_none()
            && self
                .shell()
                .and_then(|shell| active_project(self.selected_project.as_deref(), shell))
                .is_none();
        let images_chip =
            attachments::images_get_chips(&self.composer.read(cx).value(), no_project);
        let mut added = Vec::new();
        for file in accepted {
            let id = new_project_id();
            let item = attachments::Item {
                id: id.clone(),
                path: file.path,
                kind: file.kind,
                name: file.name,
                mime: file.mime,
                size: file.size,
                upload: Upload::Uploading { progress: 0. },
            };
            added.push(item.clone());
            self.attachments.push(item);
            self.start_upload(&id, cx);
        }
        added.sort_by_key(|item| item.kind == attachments::Kind::Image);
        added.retain(|item| item.kind == attachments::Kind::File || images_chip);
        self.insert_references(&added, window, cx);
        cx.notify();
    }

    /// The web's `insertAttachmentReferences`: one chip per item at the cursor, each followed by a
    /// space, with a leading space unless the cursor follows whitespace.
    fn insert_references(
        &mut self,
        items: &[attachments::Item],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        self.composer.update(cx, |composer, cx| {
            let text = composer.value();
            let cursor = composer.cursor().min(text.len());
            let plan = attachments::insertion(
                text[..cursor].chars().next_back(),
                text[cursor..].chars().next(),
            );
            composer.set_selected_range(cursor..cursor, cx);
            if plan.leading_space {
                composer.insert(" ", window, cx);
            }
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    composer.insert(" ", window, cx);
                }
                let reference = item.reference();
                let token = InlineToken::new(item.context_id(), reference.clone());
                if composer.replace_with_token(token, window, cx).is_err() {
                    composer.insert(reference, window, cx);
                }
            }
            if plan.reuse_next_space {
                let end = composer.cursor() + 1;
                composer.set_selected_range(end..end, cx);
            } else {
                composer.insert(" ", window, cx);
            }
            composer.focus(window, cx);
        });
    }

    /// The web's `removeInlineContextReference`.
    fn remove_inline_reference(
        &mut self,
        context_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |composer, cx| {
            let text = composer.value();
            for range in attachments::removal_ranges(&text, context_id) {
                composer.set_selected_range(range, cx);
                composer.replace("", window, cx);
            }
        });
    }

    /// Asks the server for an upload URL; `on_attachment_call` posts the file once it answers.
    fn start_upload(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(item) = self.attachments.iter_mut().find(|item| item.id == id) else {
            return;
        };
        item.upload = Upload::Uploading { progress: 0. };
        let mut payload = serde_json::json!({
            "name": item.name,
            "mimeType": item.mime,
            "sizeBytes": item.size,
        });
        if item.kind == attachments::Kind::File {
            payload["type"] = "file".into();
        }
        self.attachment_token += 1;
        let token = self.attachment_token;
        let sent = self.actions.try_send(Action::Call {
            token,
            call: Call::CreateUploadUrl,
            payload,
        });
        if sent.is_ok() {
            self.attachment_calls.insert(
                token,
                AttachmentCall {
                    item: id.to_owned(),
                    minted: None,
                },
            );
        } else {
            self.fail_upload(id, "Upload could not start".to_owned());
        }
        cx.notify();
    }

    fn fail_upload(&mut self, id: &str, reason: String) {
        if let Some(item) = self.attachments.iter_mut().find(|item| item.id == id) {
            item.upload = Upload::Failed { reason };
        }
    }

    fn delete_attachment(&mut self, attachment_id: &str) {
        self.actions
            .try_send(Action::Call {
                token: DELETE_ATTACHMENT_TOKEN,
                call: Call::DeleteAttachment,
                payload: serde_json::json!({ "attachmentId": attachment_id }),
            })
            .ok();
    }

    fn on_attachment_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some(call) = self.attachment_calls.get(&token) else {
            return;
        };
        let (item, minted) = (call.item.clone(), call.minted.clone());
        let result = match event {
            CallEvent::Progress(progress) => {
                let fraction = progress.as_f64().unwrap_or_default() as f32;
                if let Some(entry) = self.attachments.iter_mut().find(|entry| entry.id == item) {
                    entry.upload = Upload::Uploading { progress: fraction };
                }
                return cx.notify();
            }
            CallEvent::Done(value) => Ok(value),
            CallEvent::Failed(reason) => Err(reason),
        };
        self.attachment_calls.remove(&token);
        let present = self.attachments.iter().any(|entry| entry.id == item);
        match (minted, result) {
            (None, Ok(value)) => {
                let url = value.get("relativeUrl").and_then(|url| url.as_str());
                let id = value.get("attachmentId").and_then(|id| id.as_str());
                let entry = self.attachments.iter().find(|entry| entry.id == item);
                match (url, id, entry) {
                    (Some(url), Some(id), Some(entry)) => {
                        let action = Action::Upload {
                            token,
                            relative_url: url.to_owned(),
                            path: entry.path.clone(),
                            mime: entry.mime.clone(),
                        };
                        if self.actions.try_send(action).is_ok() {
                            self.attachment_calls.insert(
                                token,
                                AttachmentCall {
                                    item,
                                    minted: Some(id.to_owned()),
                                },
                            );
                        } else {
                            self.fail_upload(&item, "Upload could not start".to_owned());
                        }
                    }
                    (_, _, None) => {}
                    _ => self.fail_upload(&item, "Upload could not start".to_owned()),
                }
            }
            (None, Err(_)) => self.fail_upload(&item, "Upload could not start".to_owned()),
            (Some(attachment_id), Ok(_)) => {
                if present {
                    if let Some(entry) = self.attachments.iter_mut().find(|entry| entry.id == item)
                    {
                        entry.upload = Upload::Ready { attachment_id };
                    }
                } else {
                    self.delete_attachment(&attachment_id);
                }
            }
            (Some(attachment_id), Err(reason)) => {
                self.delete_attachment(&attachment_id);
                self.fail_upload(&item, reason);
            }
        }
        self.resume_pending_send(cx);
        cx.notify();
    }

    /// Resumes a send that retried failed uploads once none is still uploading.
    fn resume_pending_send(&mut self, cx: &mut Context<Self>) {
        if !self.resume_send
            || self
                .attachments
                .iter()
                .any(|item| matches!(item.upload, Upload::Uploading { .. }))
        {
            return;
        }
        self.resume_send = false;
        if self
            .attachments
            .iter()
            .any(|item| matches!(item.upload, Upload::Failed { .. }))
        {
            return self.message_toast(
                "Retry or remove failed uploads before sending.".to_owned(),
                cx,
            );
        }
        self.submit(cx);
    }

    fn remove_attachment(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.attachments.iter().position(|item| item.id == id) else {
            return;
        };
        let item = self.attachments.remove(index);
        self.remove_inline_reference(&item.context_id(), window, cx);
        if let Some(attachment_id) = item.attachment_id() {
            self.delete_attachment(attachment_id);
        }
        self.resume_pending_send(cx);
        cx.notify();
    }

    fn message_toast(&mut self, message: String, cx: &mut Context<Self>) {
        let toast = Toast::new(message).kind(ToastKind::Error);
        self.toasts.update(cx, |toasts, cx| {
            toasts.add(toast, cx);
        });
    }

    /// The web's `ComposerAttachmentMediaRow` and `ComposerAttachmentFileList`.
    fn attachment_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let inline: HashSet<String> =
            attachments::collect_references(&self.composer.read(cx).value())
                .into_iter()
                .map(|reference| reference.context_id)
                .collect();
        let shown: Vec<&attachments::Item> = self
            .attachments
            .iter()
            .filter(|item| {
                item.kind == attachments::Kind::Image || !inline.contains(&item.context_id())
            })
            .collect();
        if shown.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (border, background, foreground, muted, accent) = (
            theme.border.opacity(0.8),
            theme.background,
            theme.foreground,
            theme.muted_foreground,
            theme.accent,
        );
        let ghost = StripButton::Ghost {
            icon: muted,
            hover: accent,
        };
        let mut tiles = Vec::new();
        let mut rows = Vec::new();
        for item in shown {
            let remove_id = item.id.clone();
            let retry_id = item.id.clone();
            let progress = match &item.upload {
                Upload::Uploading { progress } => Some(attachments::format_progress(*progress)),
                _ => None,
            };
            let failed = match &item.upload {
                Upload::Failed { reason } => Some(reason.clone()),
                _ => None,
            };
            let image = item.kind == attachments::Kind::Image;
            let remove = attachment_button(
                format!("attachment-remove-{}", item.id),
                Icons::X,
                format!("Remove {}", item.name),
                if image {
                    StripButton::MediaClose
                } else {
                    ghost
                },
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.remove_attachment(&remove_id, window, cx)
            }));
            let retry = failed.map(|reason| {
                attachment_button(
                    format!("attachment-retry-{}", item.id),
                    Icons::RefreshCw,
                    reason,
                    if image { StripButton::Overlay } else { ghost },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_upload(&retry_id, cx);
                    this.resume_send = false;
                }))
            });
            if image {
                tiles.push(
                    div()
                        .id(SharedString::from(format!("attachment-{}", item.id)))
                        .relative()
                        .flex_shrink_0()
                        .size(px(64.))
                        .overflow_hidden()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .bg(background)
                        .child(
                            img(item.path.clone())
                                .size_full()
                                .object_fit(ObjectFit::Cover),
                        )
                        .children(progress.map(|label| {
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .px_1()
                                .text_center()
                                .text_size(px(10.))
                                .text_color(foreground)
                                .bg(background.opacity(0.85))
                                .child(label)
                        }))
                        .children(
                            retry.map(|retry| div().absolute().bottom_1().left_1().child(retry)),
                        )
                        .child(div().absolute().top_1().right_1().child(remove))
                        .into_any_element(),
                );
            } else {
                let detail = progress.unwrap_or_else(|| attachments::format_size(item.size));
                rows.push(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .py_1()
                        .text_sm()
                        .text_color(foreground)
                        .child(Icon::new(Icons::File).size_4().text_color(muted))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(item.name.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(muted)
                                .child(detail),
                        )
                        .children(retry)
                        .child(remove)
                        .into_any_element(),
                );
            }
        }
        Some(
            v_flex()
                .mb_3()
                .gap_1()
                .when(!tiles.is_empty(), |strip| {
                    strip.child(h_flex().flex_wrap().gap_2().children(tiles))
                })
                .children(rows)
                .into_any_element(),
        )
    }

    /// The web's stop button: `thread.stop` for the open thread.
    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.selected_thread.clone() else {
            return;
        };
        let action = Action::Call {
            token: STOP_TOKEN,
            call: crate::connection::Call::DispatchCommand,
            payload: send::stop_payload(&command_id(), &thread),
        };
        if self.actions.try_send(action).is_err() {
            self.error_toast(
                "Failed to stop the turn",
                "The connection is not ready.".to_owned(),
                cx,
            );
        }
    }

    fn on_send_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let failed = match event {
            CallEvent::Progress(_) => return,
            CallEvent::Done(_) => None,
            CallEvent::Failed(error) => Some(error),
        };
        if token == STOP_TOKEN {
            if let Some(error) = failed {
                self.error_toast("Failed to stop the turn", error, cx);
            }
            return;
        }
        if token == FAVORITE_TOKEN {
            if let Some(error) = failed {
                self.error_toast("Failed to update favorites", error, cx);
            }
            return;
        }
        if token == DELETE_ATTACHMENT_TOKEN {
            return;
        }
        let Some(sent) = self.sending.take() else {
            return;
        };
        if let Some(error) = failed {
            self.error_toast("Could not send the message", error, cx);
            return cx.notify();
        }
        self.clear_composer = true;
        self.attachments
            .retain(|item| !sent.attachments.contains(&item.id));
        if let Some(thread) = sent.opens {
            if let Some(project) = &sent.draft_project {
                self.draft_worktrees.remove(project);
            }
            if let Some(pick) = sent.from_key.and_then(|key| self.model_picks.remove(&key)) {
                self.model_picks.insert(thread.clone(), pick);
            }
            self.open_thread(Some(thread), cx);
        }
        cx.notify();
    }

    /// Whether the open thread is mid-turn, which turns Stop on and makes a message steer.
    fn thread_running(&self) -> bool {
        let id = self.selected_thread.as_deref();
        self.shell().is_some_and(|shell| {
            shell
                .rows
                .iter()
                .any(|row| Some(row.id.as_str()) == id && row.top == Some(TopStatus::Working))
        })
    }

    fn error_toast(&mut self, title: &str, description: String, cx: &mut Context<Self>) {
        let toast = Toast::new(title.to_owned())
            .kind(ToastKind::Error)
            .description(description);
        self.toasts.update(cx, |toasts, cx| {
            toasts.add(toast, cx);
        });
    }

    /// Opens a new thread in the project the server created, as the web does once it exists.
    fn open_added_project(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.adding_project.clone() else {
            return;
        };
        let listed = self.shell().is_some_and(|shell| {
            shell
                .project_entries
                .iter()
                .any(|entry| entry.contains(&id))
        });
        if listed {
            self.adding_project = None;
            self.select_project(id, cx);
        }
    }

    /// Keeps the rows of the open thread; an update for any other thread is stale.
    fn set_transcript(&mut self, id: String, result: Result<Vec<Entry>, String>) {
        if self.selected_thread.as_deref() != Some(id.as_str()) {
            return;
        }
        if result.is_err() {
            self.thread_details = None;
        }
        let previous = self.transcript.take().filter(|t| t.id == id);
        reconcile_transcript(
            &mut self.transcript_list,
            previous.as_ref().map(|transcript| &transcript.result),
            &result,
        );
        self.minimap_items = result
            .as_ref()
            .map_or_else(|_| Vec::new(), |entries| minimap::items(entries));
        self.minimap_hover = None;
        self.transcript = Some(Transcript { id, result });
        self.reconcile_html_source();
    }

    /// A linked connection's transcript lands only when its environment and thread are the
    /// open target; matching ids on another environment are ignored.
    fn set_linked_transcript(
        &mut self,
        environment: &str,
        thread_id: &str,
        result: Result<Vec<Entry>, String>,
    ) {
        if let Some(linked) = self
            .linked_thread
            .as_mut()
            .filter(|linked| linked.environment == environment && linked.thread_id == thread_id)
        {
            let previous = linked.transcript.replace(result.clone());
            let Some(current) = linked.transcript.as_ref() else {
                return;
            };
            reconcile_transcript(&mut self.linked_transcript_list, previous.as_ref(), current);
        }
        if let Some(linked) = self
            .panel_linked_thread
            .as_mut()
            .filter(|linked| linked.environment == environment && linked.thread_id == thread_id)
        {
            let previous = linked.transcript.replace(result);
            let Some(current) = linked.transcript.as_ref() else {
                return;
            };
            reconcile_transcript(
                &mut self.panel_linked_transcript_list,
                previous.as_ref(),
                current,
            );
        }
        self.reconcile_html_source();
    }

    /// Points the connection's thread subscription at the selection.
    fn sync_thread(&mut self) {
        if self.transcript.as_ref().map(|t| &t.id) != self.selected_thread.as_ref() {
            self.transcript = None;
            self.clear_html_previews();
        }
        let action = Action::SelectThread(self.selected_thread.clone());
        if self.actions.try_send(action).is_err() {
            eprintln!("[ui] could not ask for the thread");
        }
    }

    fn apply_route(&mut self, route: Route, cx: &mut Context<Self>) {
        if self.selected_thread != route.thread || self.selected_project != route.project {
            self.cancel_dictation();
        }
        let opened = route
            .thread
            .as_deref()
            .filter(|thread| self.selected_thread.as_deref() != Some(*thread))
            .map(str::to_owned);
        self.draft_group = None;
        self.sidebar_overlay_open = false;
        self.pull_requests_open = false;
        self.issues_open = false;
        self.close_linked_thread(cx);
        self.close_panel_linked_thread();
        // A thread the scope hides widens it to all projects, like the web's route reveal.
        let hidden = self
            .shell()
            .zip(route.thread.as_deref())
            .is_some_and(|(shell, id)| {
                shell
                    .rows
                    .iter()
                    .find(|row| row.id == id)
                    .is_some_and(|row| {
                        !projects::in_scope(&shell.project_entries, &self.scope(), &row.project_id)
                    })
            });
        if hidden {
            self.project_scope.clear();
        }
        self.selected_project = route.project;
        self.selected_thread = route.thread;
        if let Some(thread) = opened {
            self.mark_thread_visited(&thread);
        }
        self.sync_thread();
        self.request_branch();
        self.sync_vcs();
        self.sync_terminal(cx);
        self.sync_diff();
        cx.notify();
    }

    fn mark_thread_visited(&self, thread_id: &str) {
        if matches!(self.status, Status::Connected { .. }) {
            let visited_at = self.shell().and_then(|shell| {
                shell
                    .rows
                    .iter()
                    .find(|row| row.id == thread_id)
                    .and_then(|row| row.updated_at_ms)
            });
            let _ = self
                .actions
                .try_send(visit_thread_action(thread_id, visited_at));
        }
    }

    /// Opens a thread in its project, or the empty new-thread state for `None`.
    fn open_thread(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let project = self.shell().and_then(|shell| {
            let row = shell.rows.iter().find(|row| Some(&row.id) == id.as_ref())?;
            let entry = shell
                .project_entries
                .iter()
                .find(|entry| entry.contains(&row.project_id))?;
            Some(entry.id.clone())
        });
        let route = Route {
            project: project.or_else(|| self.selected_project.clone()),
            thread: id,
        };
        self.history.visit(route.clone());
        self.apply_route(route, cx);
    }

    /// The web's brand link to `/`, which opens a new draft in the most recently updated project.
    fn go_home(&mut self, cx: &mut Context<Self>) {
        let project = self
            .shell()
            .and_then(|shell| active_project(None, shell))
            .map(|entry| entry.id.clone())
            .or_else(|| self.selected_project.clone());
        let route = Route {
            project,
            thread: None,
        };
        self.history.visit(route.clone());
        self.apply_route(route, cx);
    }

    /// The `chat.newLocal` command: a draft in the open thread's project, else the selected one.
    fn new_thread(&mut self, cx: &mut Context<Self>) {
        if self
            .shell()
            .is_some_and(|shell| !shell.project_entries.is_empty())
        {
            self.open_thread(None, cx);
        }
    }

    /// The `chat.newWithoutProject` command: a draft in the managed scratch project.
    fn new_scratch_thread(&mut self, cx: &mut Context<Self>) {
        let scratch = self
            .shell()
            .and_then(|shell| scratch_entry(&shell.project_entries))
            .map(|entry| entry.id.clone());
        if let Some(id) = scratch {
            self.select_project(id, cx);
        }
    }

    /// The group heading's New thread action: reuse a member's project and keep the group on
    /// the launch payload, like the web's `handleNewThread(projectRef, { group })`.
    fn new_thread_in_group(&mut self, group: ThreadGroup, cx: &mut Context<Self>) {
        let Some(shell) = self.shell().filter(|_| self.can_manage_thread_groups()) else {
            return;
        };
        let member_projects: Vec<&ProjectEntry> = shell
            .rows
            .iter()
            .filter(|row| {
                row.group
                    .as_ref()
                    .is_some_and(|candidate| candidate.id == group.id)
            })
            .filter_map(|row| {
                shell
                    .project_entries
                    .iter()
                    .find(|entry| entry.contains(&row.project_id))
            })
            .collect();
        let mut unique_projects: Vec<&ProjectEntry> = Vec::new();
        for project in member_projects {
            if !unique_projects.iter().any(|known| known.id == project.id) {
                unique_projects.push(project);
            }
        }
        let member_projects = unique_projects;
        let Some(project) = self
            .selected_project
            .as_ref()
            .and_then(|selected| {
                member_projects
                    .iter()
                    .find(|entry| entry.contains(selected))
            })
            .or_else(|| member_projects.first())
            .map(|entry| entry.id.clone())
        else {
            self.error_toast(
                "Could not start a thread in this group",
                "None of this group's projects is available. Choose a project first.".to_owned(),
                cx,
            );
            return;
        };
        let route = Route {
            project: Some(project),
            thread: None,
        };
        self.history.visit(route.clone());
        self.apply_route(route, cx);
        self.draft_group = Some(group);
    }

    fn refresh_project_sources(&mut self, cx: &mut Context<Self>) {
        let target = |id: &str, label: &str, primary| {
            let permission = self.session_permissions.get(id);
            let grants = |scope| permission.is_some_and(|state| state.grants(scope));
            project_source::Target {
                id: id.to_owned(),
                label: label.to_owned(),
                primary,
                read: grants(ScopeRequirement::OrchestrationRead),
                operate: grants(ScopeRequirement::OrchestrationOperate),
                source_write: permission
                    .is_some_and(|state| state.grants_named("source-control:write")),
            }
        };
        let primary = match &self.status {
            Status::Connected {
                environment_id,
                label,
                ..
            } => Some(target(environment_id, label, true)),
            _ => None,
        };
        let targets = primary
            .into_iter()
            .chain(
                self.environments
                    .iter()
                    .filter(|environment| {
                        environment.connected
                            && Some(environment.id.as_str())
                                != self.primary_environment_id.as_deref()
                    })
                    .map(|environment| target(&environment.id, &environment.label, false)),
            )
            .collect();
        self.project_source
            .update(cx, |dialog, cx| dialog.set_targets(targets, cx));
    }

    fn add_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_project_sources(cx);
        self.project_source
            .update(cx, |dialog, cx| dialog.open_add(window, cx));
    }

    /// A folder that is already a project opens a new thread in it; any other becomes one.
    fn create_project(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(new) = NewProject::from_path(path) else {
            return;
        };
        let Some(shell) = self.shell() else {
            return;
        };
        if let Some(existing) = projects::project_at(&shell.project_entries, &new.workspace_root) {
            let id = existing.id.clone();
            return self.select_project(id, cx);
        }
        let project_id = new_project_id();
        self.adding_project = Some(project_id.clone());
        let add = Action::AddProject {
            project_id,
            title: new.title,
            workspace_root: new.workspace_root,
        };
        if self.actions.try_send(add).is_err() {
            eprintln!("[ui] could not add the project");
        }
    }

    /// The sidebar's project scope without the projects that are gone.
    fn scope(&self) -> Vec<String> {
        self.shell().map_or_else(Vec::new, |shell| {
            projects::resolve_scope(&shell.project_entries, &self.project_scope)
        })
    }

    /// A pick in the scope menu; a plain pick closes it, a shift pick keeps it open to add more.
    fn pick_scope(&mut self, key: Option<&str>, additive: bool, cx: &mut Context<Self>) {
        self.project_scope = projects::pick_scope(&self.scope(), key, additive);
        self.scope_open = additive && key.is_some();
        cx.notify();
    }

    /// Asks for the branch of the active project's root once per connection.
    fn request_branch(&mut self) {
        let Some(entry) = self
            .shell()
            .and_then(|shell| active_project(self.selected_project.as_deref(), shell))
        else {
            return;
        };
        let root = entry.root.clone();
        if entry.scratch || root.is_empty() || !self.branches_requested.insert(root.clone()) {
            return;
        }
        if self.actions.try_send(Action::LoadBranch { root }).is_err() {
            eprintln!("[ui] could not ask for the branch");
        }
    }

    /// Where the details card's state is kept: the open thread, or the project of a draft.
    fn details_key(&self) -> Option<String> {
        if let Some(linked) = &self.linked_thread {
            return Some(format!(
                "linked:{}:{}",
                linked.environment, linked.thread_id
            ));
        }
        if let Some(id) = &self.selected_thread {
            return Some(id.clone());
        }
        let shell = self.shell()?;
        let entry = active_project(self.selected_project.as_deref(), shell)?;
        Some(format!("draft:{}", entry.id))
    }

    fn details_open(&self) -> bool {
        self.details_key()
            .is_some_and(|key| !self.details_closed.contains(&key))
    }

    /// The directory the card works on: the thread's worktree, else its project's root.
    fn details_cwd(&self) -> Option<String> {
        if let Some(linked) = &self.linked_thread {
            let environment = self
                .environments
                .iter()
                .find(|environment| environment.id == linked.environment)?;
            let scope = environment.thread_scopes.get(&linked.thread_id)?;
            if let Some(worktree) = scope.worktree_path.as_ref().filter(|path| !path.is_empty()) {
                return Some(worktree.clone());
            }
            let entry = environment
                .projects
                .iter()
                .find(|entry| entry.contains(&scope.project_id))?;
            let root = entry.root_for(&scope.project_id)?;
            return (!entry.scratch && !root.is_empty()).then(|| root.to_owned());
        }
        let shell = self.shell()?;
        let row = self
            .selected_thread
            .as_deref()
            .and_then(|id| shell.rows.iter().find(|row| row.id == id));
        if let Some(path) = row.and_then(|row| row.worktree_path.clone()) {
            return Some(path);
        }
        let entry = match row {
            Some(row) => shell
                .project_entries
                .iter()
                .find(|entry| entry.contains(&row.project_id)),
            None if self.selected_thread.is_some() => None,
            None => active_project(self.selected_project.as_deref(), shell),
        }?;
        let root = match row {
            Some(row) => entry.root_for(&row.project_id)?,
            None => &entry.root,
        };
        (!entry.scratch && !root.is_empty()).then(|| root.to_owned())
    }

    fn toggle_details(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.details_key() else {
            return;
        };
        if !self.details_closed.remove(&key) {
            self.details_closed.insert(key);
        }
        self.card.update(cx, |card, _| card.close_popovers());
        self.sync_vcs();
        cx.notify();
    }

    /// Watches the status of the card's directory while the card is open, and only then.
    fn sync_vcs(&mut self) {
        if let Some(linked) = self.linked_thread.clone() {
            if self.vcs_watching.take().is_some() {
                let _ = self.actions.try_send(Action::WatchVcs(None));
            }
            let watching = self.details_open()
                && self
                    .session_permissions
                    .get(&linked.environment)
                    .is_some_and(|state| state.grants(ScopeRequirement::OrchestrationRead));
            let wanted = watching
                .then(|| self.details_cwd())
                .flatten()
                .map(|cwd| (linked.environment.clone(), cwd));
            if self.linked_vcs_watching != wanted {
                if let Some((environment, _)) = self.linked_vcs_watching.take()
                    && let Some(sender) = crate::environments::sender(&environment)
                {
                    let _ = sender.try_send(Action::WatchVcs(None));
                }
                if let Some((environment, cwd)) = &wanted
                    && let Some(sender) = crate::environments::sender(environment)
                {
                    let _ = sender.try_send(Action::WatchVcs(Some(cwd.clone())));
                }
                self.linked_vcs_watching = wanted;
            }
            if self.linked_vcs_watching.is_some() {
                self.request_linked_branches(&linked);
            }
            return;
        }
        if let Some((environment, _)) = self.linked_vcs_watching.take()
            && let Some(sender) = crate::environments::sender(&environment)
        {
            let _ = sender.try_send(Action::WatchVcs(None));
        }
        let wanted = self.details_open().then(|| self.details_cwd()).flatten();
        if wanted == self.vcs_watching {
            return;
        }
        self.vcs_watching = wanted.clone();
        if self.actions.try_send(Action::WatchVcs(wanted)).is_err() {
            eprintln!("[ui] could not ask for the version control status");
        }
    }

    /// The branch of each repository a linked details card can list, read through that
    /// environment's own connection so identical paths on two machines never mix.
    fn request_linked_branches(&mut self, linked: &LinkedThread) {
        let environment = linked.environment.as_str();
        let Some(entry) = self
            .environments
            .iter()
            .find(|entry| entry.id == environment)
        else {
            return;
        };
        let Some(scope) = entry.thread_scopes.get(&linked.thread_id) else {
            return;
        };
        let Some(project) = entry
            .projects
            .iter()
            .find(|entry| entry.contains(&scope.project_id))
        else {
            return;
        };
        let root = project.root_for(&scope.project_id);
        let tracked = project
            .members
            .iter()
            .find(|member| member.id == scope.project_id)
            .into_iter()
            .flat_map(|member| {
                member
                    .tracked_folders
                    .iter()
                    .map(|folder| folder.path.as_str())
            });
        let Some(sender) = crate::environments::sender(environment) else {
            return;
        };
        for root in root
            .into_iter()
            .chain(tracked)
            .filter(|root| !root.is_empty())
        {
            let key = (environment.to_owned(), root.to_owned());
            if self.linked_branches_requested.insert(key) {
                let _ = sender.try_send(Action::LoadBranch {
                    root: root.to_owned(),
                });
            }
        }
    }

    /// The terminal namespace for what is open now: the attached thread or draft, or the linked
    /// thread on its owning environment.
    fn terminal_scope(&self) -> Option<TerminalScope> {
        if let Some(linked) = &self.linked_thread {
            return Some(TerminalScope {
                owner: TerminalOwner::Linked(linked.environment.clone()),
                id: linked.thread_id.clone(),
            });
        }
        Some(TerminalScope {
            owner: TerminalOwner::Attached,
            id: self.details_key()?,
        })
    }

    /// A linked thread's terminal target, resolved from the owning environment's own shell.
    fn linked_terminal_target(&self, linked: &LinkedThread) -> Option<Target> {
        let environment = self
            .environments
            .iter()
            .find(|environment| environment.id == linked.environment && environment.connected)?;
        let scope = environment.thread_scopes.get(&linked.thread_id)?;
        let entry = environment
            .projects
            .iter()
            .find(|entry| entry.contains(&scope.project_id))?;
        let root = entry
            .root_for(&scope.project_id)
            .filter(|root| !root.is_empty())?;
        Some(Target {
            thread_id: linked.thread_id.clone(),
            project_root: root.to_owned(),
            worktree_path: scope.worktree_path.clone(),
            terminal_id: terminal::DEFAULT_TERMINAL_ID.into(),
        })
    }

    /// Where the open thread's terminal runs, which needs the same directory the card works on.
    fn terminal_target(&self) -> Option<Target> {
        if let Some(linked) = &self.linked_thread {
            return self.linked_terminal_target(linked);
        }
        let key = self.details_key()?;
        let cwd = self.details_cwd()?;
        let shell = self.shell()?;
        let row = self
            .selected_thread
            .as_deref()
            .and_then(|id| shell.rows.iter().find(|row| row.id == id));
        let worktree_path = row.and_then(|row| row.worktree_path.clone());
        let entry = match row {
            Some(row) => shell
                .project_entries
                .iter()
                .find(|entry| entry.contains(&row.project_id)),
            None => active_project(self.selected_project.as_deref(), shell),
        };
        let project_root = entry
            .and_then(|entry| match row {
                Some(row) => entry.root_for(&row.project_id),
                None => Some(&*entry.root),
            })
            .filter(|root| !root.is_empty())
            .map(str::to_owned)
            .unwrap_or(cwd);
        Some(Target {
            thread_id: key,
            project_root,
            worktree_path,
            terminal_id: terminal::DEFAULT_TERMINAL_ID.into(),
        })
    }

    fn terminal_visible(&self) -> bool {
        self.terminal_scope()
            .is_some_and(|scope| self.terminal_open.contains(&scope))
            && self.terminal_target().is_some()
    }

    /// The web's `terminal.toggle`. Closing the drawer leaves the shells running.
    fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.linked_thread.is_some() {
            return;
        }
        let Some(scope) = self.terminal_scope() else {
            return;
        };
        if self.terminal_target().is_none() {
            return;
        }
        let opened = self.terminal_open.insert(scope.clone());
        if opened {
            let terminals = self.terminals.entry(scope).or_default();
            if terminals.is_empty() {
                terminals.add(terminal::DEFAULT_TERMINAL_ID, Placement::New);
            }
        } else {
            self.terminal_open.remove(&scope);
        }
        self.sync_terminal(cx);
        if opened {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    fn active_terminal(&self) -> Option<(TerminalScope, &Terminals)> {
        let scope = self.terminal_scope()?;
        let terminals = self.terminals.get(&scope)?;
        Some((scope, terminals))
    }

    fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self
            .active_terminal()
            .and_then(|(key, terminals)| self.terminal_views.get(&(key, terminals.active.clone())));
        if let Some(view) = view {
            let handle = view.focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    /// The terminals the open drawer shows, plus any project action still waiting on its own
    /// terminal. That terminal stays attached after the selection moves, until its command is
    /// typed and, when it closes on success, until the shell exits.
    fn wanted_terminals(&self) -> Vec<ScopedTarget> {
        let mut wanted = Vec::new();
        if let Some(scope) = self.terminal_scope()
            && self.terminal_open.contains(&scope)
            && let Some(base) = self.terminal_target()
        {
            let owner = scope.owner.clone();
            if let Some(group) = self.terminals.get(&scope).and_then(Terminals::visible) {
                wanted.extend(group.ids.iter().map(|id| ScopedTarget {
                    owner: owner.clone(),
                    target: base.for_terminal(id),
                }));
            }
        }
        for pending in self.pending_project_actions.values() {
            if pending.written && !pending.close_on_success {
                continue;
            }
            let scoped = ScopedTarget {
                owner: pending.owner.clone(),
                target: pending.target.clone(),
            };
            if !wanted.contains(&scoped) {
                wanted.push(scoped);
            }
        }
        wanted
    }

    fn terminal_sender(&self, owner: &TerminalOwner) -> Option<ActionSender> {
        match owner {
            TerminalOwner::Attached => Some(self.actions.clone()),
            TerminalOwner::Linked(environment) => crate::environments::sender(environment),
        }
    }

    /// Attaches the visible group's terminals to each owning connection, and detaches the rest.
    fn sync_terminal(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted_terminals();
        for scoped in &wanted {
            let key = (
                TerminalScope {
                    owner: scoped.owner.clone(),
                    id: scoped.target.thread_id.clone(),
                },
                scoped.target.terminal_id.clone(),
            );
            if !self.terminal_views.contains_key(&key) {
                let Some(actions) = self.terminal_sender(&scoped.owner) else {
                    continue;
                };
                let (thread_id, terminal_id) = (
                    scoped.target.thread_id.clone(),
                    scoped.target.terminal_id.clone(),
                );
                let view = cx.new(|cx| TerminalView::new(thread_id, terminal_id, actions, cx));
                self.terminal_views.insert(key, view);
            }
        }
        self.terminal_views.retain(|(scope, terminal_id), _| {
            wanted.iter().any(|scoped| {
                scoped.owner == scope.owner
                    && scoped.target.thread_id == scope.id
                    && &scoped.target.terminal_id == terminal_id
            })
        });
        if wanted == self.terminal_attached {
            return;
        }
        let owners: HashSet<TerminalOwner> = self
            .terminal_attached
            .iter()
            .map(|scoped| scoped.owner.clone())
            .chain(wanted.iter().map(|scoped| scoped.owner.clone()))
            .collect();
        self.terminal_attached = wanted.clone();
        for owner in owners {
            let targets: Vec<Target> = wanted
                .iter()
                .filter(|scoped| scoped.owner == owner)
                .map(|scoped| scoped.target.clone())
                .collect();
            let Some(actions) = self.terminal_sender(&owner) else {
                continue;
            };
            if actions.try_send(Action::AttachTerminals(targets)).is_err() {
                eprintln!("[ui] could not ask for the terminals");
            }
        }
    }

    /// `onNewTerminal`, `onSplitTerminal` and `onSplitTerminalVertical`; a full group refuses.
    fn add_terminal(&mut self, placement: Placement, window: &mut Window, cx: &mut Context<Self>) {
        if self.linked_thread.is_some() || !self.terminal_visible() {
            return;
        }
        let Some(scope) = self.terminal_scope() else {
            return;
        };
        let terminals = self.terminals.entry(scope).or_default();
        let id = terminals.next_id(&terminal_state::uuid_suffix());
        if !terminals.add(&id, placement) {
            return;
        }
        self.sync_terminal(cx);
        self.focus_terminal(window, cx);
        cx.notify();
    }

    fn activate_terminal(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.terminal_scope() else {
            return;
        };
        let Some(terminals) = self.terminals.get_mut(&scope) else {
            return;
        };
        if terminals.active == id {
            return;
        }
        terminals.activate(id);
        self.sync_terminal(cx);
        self.focus_terminal(window, cx);
        cx.notify();
    }

    fn request_close(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.terminal_scope() else {
            return;
        };
        self.close_confirm = Some((scope, id));
        if self.settings.read(cx).confirm_terminal_close() {
            cx.notify();
        } else {
            self.answer_close(true, window, cx);
        }
    }

    fn close_confirm_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, id) = self.close_confirm.as_ref()?;
        let label = terminal_state::label(id);
        let (go, dismiss) = (cx.entity(), cx.entity());
        Some(confirm_dialog(
            ConfirmSpec::from_message(
                "terminal-close",
                &format!(
                    "Close terminal \"{label}\"?\nThis stops the running process and clears its history."
                ),
            )
            .destructive(),
            move |window, cx| go.update(cx, |this, cx| this.answer_close(true, window, cx)),
            move |window, cx| dismiss.update(cx, |this, cx| this.answer_close(false, window, cx)),
            window,
            cx,
        ))
    }

    fn answer_close(&mut self, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((scope, id)) = self.close_confirm.take() else {
            return;
        };
        if confirmed {
            self.close_terminal(&scope, &id, cx);
        }
        self.focus_terminal(window, cx);
        cx.notify();
    }

    /// `closeThreadTerminal`: ends the shell, and closes the drawer with the last terminal.
    fn close_terminal(&mut self, scope: &TerminalScope, terminal_id: &str, cx: &mut Context<Self>) {
        self.pending_project_actions
            .remove(&(scope.clone(), terminal_id.to_owned()));
        let Some(terminals) = self.terminals.get_mut(scope) else {
            return;
        };
        if !terminals.ids().any(|id| id == terminal_id) {
            return;
        }
        terminals.close(terminal_id);
        if terminals.is_empty() {
            self.terminals.remove(scope);
            self.terminal_open.remove(scope);
        }
        let close = Action::TerminalClose {
            thread_id: scope.id.clone(),
            terminal_id: terminal_id.to_owned(),
        };
        let sent = self
            .terminal_sender(&scope.owner)
            .is_some_and(|actions| actions.try_send(close).is_ok());
        if !sent {
            eprintln!("[ui] could not close the terminal");
        }
        self.sync_terminal(cx);
        cx.notify();
    }

    fn project_scripts_of(&self, shell: &ShellView, project_id: &str) -> Vec<Script> {
        shell
            .project_scripts
            .get(project_id)
            .cloned()
            .unwrap_or_default()
    }

    fn resolved_project_scripts(
        &self,
        project_id: &str,
        project_scripts: &[Script],
    ) -> Vec<Script> {
        match &self.providers {
            Some(catalog) => catalog
                .source_control()
                .resolved_project_scripts(project_id, project_scripts),
            None => settings_projects::resolve_scripts(settings_projects::ScriptSources {
                defaults: &[],
                folded: false,
                override_scripts: None,
                legacy: settings_projects::LegacyScripts::Absent,
                project_scripts,
            }),
        }
    }

    fn resolved_linked_project_scripts(
        &self,
        environment_id: &str,
        project_id: &str,
        project_scripts: &[Script],
    ) -> Vec<Script> {
        match self.linked_project_settings.get(environment_id) {
            Some(config) => config.resolved_project_scripts(project_id, project_scripts),
            None => settings_projects::resolve_scripts(settings_projects::ScriptSources {
                defaults: &[],
                folded: false,
                override_scripts: None,
                legacy: settings_projects::LegacyScripts::Absent,
                project_scripts,
            }),
        }
    }

    /// `None` while the session has not answered. A known denial is `Some(false)`.
    fn terminal_permission(&self) -> Option<bool> {
        let environment_id = self.primary_environment_id.as_deref()?;
        self.terminal_permission_for(environment_id)
    }

    fn terminal_permission_for(&self, environment_id: &str) -> Option<bool> {
        match self.session_permissions.get(environment_id) {
            None | Some(PermissionState::Unknown) => None,
            Some(state) => Some(state.grants(ScopeRequirement::TerminalOperate)),
        }
    }

    fn environment_can_operate_terminal(&self, environment_id: &str) -> bool {
        self.session_permissions
            .get(environment_id)
            .is_some_and(|state| state.grants(ScopeRequirement::TerminalOperate))
    }

    fn linked_action_context(
        &self,
        linked: &LinkedThread,
    ) -> Option<(&EnvironmentProjects, &crate::projects::ThreadScope)> {
        let environment = self
            .environments
            .iter()
            .find(|environment| environment.id == linked.environment && environment.connected)?;
        let scope = environment.thread_scopes.get(&linked.thread_id)?;
        Some((environment, scope))
    }

    /// The manual project action for the open thread. A linked transcript resolves the action on
    /// its owning environment, so it can never run against the attached environment's project.
    fn project_action_offer(&self) -> ProjectActionOffer {
        if let Some(linked) = &self.linked_thread {
            return self.linked_project_action_offer(linked);
        }
        let Some(shell) = self.shell() else {
            return ProjectActionOffer::Hidden;
        };
        let Some(thread_id) = self.selected_thread.as_deref() else {
            return ProjectActionOffer::Hidden;
        };
        let Some(row) = shell.rows.iter().find(|row| row.id == thread_id) else {
            return ProjectActionOffer::Hidden;
        };
        let project_scripts = self.project_scripts_of(shell, &row.project_id);
        let resolved = self.resolved_project_scripts(&row.project_id, &project_scripts);
        let Some(script) = settings_projects::primary_script(&resolved) else {
            return ProjectActionOffer::Hidden;
        };
        if self.terminal_target().is_none() {
            return ProjectActionOffer::OutOfScope(
                "This thread has no folder to run the action in.",
            );
        }
        match self.terminal_permission() {
            None => ProjectActionOffer::Disabled("Terminal permission is still loading."),
            Some(false) => ProjectActionOffer::Disabled(
                "Pair this client again with permission to run terminal commands.",
            ),
            Some(true) => ProjectActionOffer::Ready {
                script_id: script.id.clone(),
                name: script.name.clone(),
                close_on_success: script.close_on_success,
            },
        }
    }

    fn linked_project_action_offer(&self, linked: &LinkedThread) -> ProjectActionOffer {
        let Some((environment, scope)) = self.linked_action_context(linked) else {
            return ProjectActionOffer::Unavailable("This linked environment is not connected.");
        };
        let Some(entry) = environment
            .projects
            .iter()
            .find(|entry| entry.contains(&scope.project_id))
        else {
            return ProjectActionOffer::OutOfScope(
                "This linked thread's project is not available.",
            );
        };
        if entry.root_for(&scope.project_id).is_none_or(str::is_empty) {
            return ProjectActionOffer::OutOfScope(
                "This linked thread has no folder to run the action in.",
            );
        }
        let project_scripts = environment
            .project_scripts
            .get(&scope.project_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let resolved = self.resolved_linked_project_scripts(
            &linked.environment,
            &scope.project_id,
            project_scripts,
        );
        let Some(script) = settings_projects::primary_script(&resolved) else {
            return ProjectActionOffer::Hidden;
        };
        match self.session_permissions.get(&linked.environment) {
            None | Some(PermissionState::Unknown) => {
                ProjectActionOffer::Disabled("Terminal permission is still loading.")
            }
            Some(state) if state.grants(ScopeRequirement::TerminalOperate) => {
                ProjectActionOffer::Ready {
                    script_id: script.id.clone(),
                    name: script.name.clone(),
                    close_on_success: script.close_on_success,
                }
            }
            Some(_) => ProjectActionOffer::Disabled(
                "Pair this client again with permission to run terminal commands.",
            ),
        }
    }

    /// Runs one resolved action in a new terminal. The project, thread and terminal are the ones
    /// selected now; the pending write keeps those ids if the selection changes before the
    /// session opens.
    fn launch_project_action(
        &mut self,
        script_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(linked) = self.linked_thread.clone() {
            let Some((environment, scope)) = self.linked_action_context(&linked) else {
                return false;
            };
            let Some(base) = self.linked_terminal_target(&linked) else {
                return false;
            };
            let project_id = scope.project_id.clone();
            let project_scripts = environment
                .project_scripts
                .get(&project_id)
                .cloned()
                .unwrap_or_default();
            let environment_id = linked.environment.clone();
            if self.terminal_permission_for(&environment_id) != Some(true) {
                return false;
            }
            let resolved = self.resolved_linked_project_scripts(
                &environment_id,
                &project_id,
                &project_scripts,
            );
            let Some(script) = resolved.iter().find(|script| script.id == script_id) else {
                return false;
            };
            return self.start_project_action(
                TerminalOwner::Linked(environment_id.clone()),
                environment_id,
                base,
                linked.thread_id.clone(),
                project_id,
                script,
                window,
                cx,
            );
        }
        if self.terminal_permission() != Some(true) {
            return false;
        }
        let Some(base) = self.terminal_target() else {
            return false;
        };
        let Some(shell) = self.shell() else {
            return false;
        };
        let Some(thread_id) = self.selected_thread.clone() else {
            return false;
        };
        let Some(project_id) = shell
            .rows
            .iter()
            .find(|row| row.id == thread_id)
            .map(|row| row.project_id.clone())
        else {
            return false;
        };
        let project_scripts = self.project_scripts_of(shell, &project_id);
        let resolved = self.resolved_project_scripts(&project_id, &project_scripts);
        let Some(script) = resolved.iter().find(|script| script.id == script_id) else {
            return false;
        };
        let environment_id = self.primary_environment_id.clone().unwrap_or_default();
        self.start_project_action(
            TerminalOwner::Attached,
            environment_id,
            base,
            thread_id,
            project_id,
            script,
            window,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_project_action(
        &mut self,
        owner: TerminalOwner,
        environment_id: String,
        base: Target,
        thread_id: String,
        project_id: String,
        script: &Script,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let input = settings_projects::project_script_terminal_input(
            &script.command,
            script.close_on_success,
        );
        let close_on_success = script.close_on_success;
        let scope = TerminalScope {
            owner: owner.clone(),
            id: thread_id,
        };
        let terminal_id = self
            .terminals
            .entry(scope.clone())
            .or_default()
            .next_id(&terminal_state::uuid_suffix());
        let target = base.for_terminal(&terminal_id);
        if !self
            .terminals
            .entry(scope.clone())
            .or_default()
            .add(&terminal_id, Placement::New)
        {
            return false;
        }
        self.terminal_open.insert(scope.clone());
        self.pending_project_actions.insert(
            (scope, terminal_id),
            PendingProjectAction {
                owner,
                target,
                project_id,
                environment_id,
                input,
                close_on_success,
                written: false,
            },
        );
        self.sync_terminal(cx);
        self.focus_terminal(window, cx);
        cx.notify();
        true
    }

    /// Types the captured command once that terminal's session is open.
    fn write_pending_project_action(
        &mut self,
        scope: &TerminalScope,
        terminal_id: &str,
        cx: &mut Context<Self>,
    ) {
        let key = (scope.clone(), terminal_id.to_owned());
        let Some(pending) = self.pending_project_actions.get(&key) else {
            return;
        };
        if pending.written {
            return;
        }
        let current_environment = match &scope.owner {
            TerminalOwner::Attached => match &self.status {
                Status::Connected { environment_id, .. } => {
                    Some(environment_id) == Some(&pending.environment_id)
                }
                _ => false,
            },
            TerminalOwner::Linked(environment) => self
                .environments
                .iter()
                .any(|candidate| &candidate.id == environment && candidate.connected),
        };
        if !current_environment || !self.environment_can_operate_terminal(&pending.environment_id) {
            self.pending_project_actions.remove(&key);
            self.sync_terminal(cx);
            return;
        }
        let project_id = pending.project_id.clone();
        let write = Action::TerminalWrite {
            thread_id: pending.target.thread_id.clone(),
            terminal_id: pending.target.terminal_id.clone(),
            data: pending.input.clone(),
        };
        let close_on_success = pending.close_on_success;
        let sent = self
            .terminal_sender(&scope.owner)
            .is_some_and(|actions| actions.try_send(write).is_ok());
        if !sent {
            eprintln!("[ui] could not run the project action for {project_id}");
            self.pending_project_actions.remove(&key);
            self.sync_terminal(cx);
        } else if close_on_success {
            let pending = self
                .pending_project_actions
                .get_mut(&key)
                .expect("pending project action");
            pending.written = true;
        } else {
            self.pending_project_actions.remove(&key);
            self.sync_terminal(cx);
        }
    }

    fn apply_terminal_event(
        &mut self,
        owner: TerminalOwner,
        thread_id: String,
        terminal_id: String,
        event: TerminalEvent,
        cx: &mut Context<Self>,
    ) {
        let scope = TerminalScope {
            owner,
            id: thread_id,
        };
        // The web closes a terminal whose session exited, without asking.
        let exited = matches!(
            &event,
            TerminalEvent::Exited | TerminalEvent::Snapshot { exited: true, .. }
        );
        let opened = matches!(
            &event,
            TerminalEvent::Snapshot { exited: false, .. } | TerminalEvent::Restarted { .. }
        );
        let unavailable = matches!(&event, TerminalEvent::Closed | TerminalEvent::Error(_));
        let key = (scope.clone(), terminal_id.clone());
        if let Some(view) = self.terminal_views.get(&key) {
            view.update(cx, |view, cx| view.apply(event, cx));
        }
        if opened {
            self.write_pending_project_action(&scope, &terminal_id, cx);
        }
        if exited {
            self.close_terminal(&scope, &terminal_id, cx);
        } else if unavailable && self.pending_project_actions.remove(&key).is_some() {
            self.sync_terminal(cx);
        }
    }

    fn project_action_control(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, label, tip, script_id) = match self.project_action_offer() {
            ProjectActionOffer::Hidden => return None,
            ProjectActionOffer::Ready {
                script_id,
                name,
                close_on_success,
            } => (
                "project-action-run",
                format!("Run {name}"),
                if close_on_success {
                    format!("Run {name}. Closes the terminal when the command succeeds.")
                } else {
                    format!("Run {name}")
                },
                Some(script_id),
            ),
            ProjectActionOffer::Disabled(reason) => (
                "project-action-disabled",
                "Run action".to_owned(),
                reason.to_owned(),
                None,
            ),
            ProjectActionOffer::Unavailable(reason) => (
                "project-action-unavailable",
                "Actions".to_owned(),
                reason.to_owned(),
                None,
            ),
            ProjectActionOffer::OutOfScope(reason) => (
                "project-action-out-of-scope",
                "Run action".to_owned(),
                reason.to_owned(),
                None,
            ),
        };
        let enabled = script_id.is_some();
        let foreground = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        Some(
            div()
                .id(id)
                .debug_selector(|| id.to_owned())
                .flex_shrink_0()
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .text_xs()
                .text_color(if enabled { foreground } else { muted })
                .when(!enabled, |button| button.opacity(0.64))
                .when(enabled, |button| {
                    button
                        .cursor_pointer()
                        .hover(move |style| style.bg(foreground.opacity(0.06)))
                })
                .tooltip(tooltip(tip))
                .child(Icon::new(Icons::SquareTerminal).size(px(14.)))
                .child(div().max_w(px(140.)).truncate().child(label))
                .when_some(script_id, |button, script_id| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.launch_project_action(&script_id, window, cx);
                    }))
                })
                .into_any_element(),
        )
    }

    /// The drawer's height: as dragged, within what the window and chat column leave.
    fn terminal_height(&self, viewport_height: f32) -> f32 {
        let max = terminal::max_height(
            viewport_height,
            viewport_height - TOPBAR_HEIGHT - self.composer_height.get(),
        );
        let dragged = self
            .terminal_scope()
            .and_then(|key| self.terminal_heights.get(&key).copied())
            .unwrap_or(terminal::DEFAULT_HEIGHT);
        terminal::clamp_height(dragged, max)
    }

    fn installed_editors(&self) -> Vec<&'static str> {
        self.providers.as_ref().map_or_else(Vec::new, |catalog| {
            details::installed_editors(catalog.available_editors())
        })
    }

    /// The web's `editor.openFavorite`, live while the card's picker is.
    fn open_favorite_editor(&mut self, cx: &mut Context<Self>) {
        if self.details_open() {
            self.card.update(cx, |card, cx| card.open_favorite(cx));
        }
    }

    fn shell(&self) -> Option<&ShellView> {
        match &self.status {
            Status::Connected { shell, .. } => shell.as_ref(),
            _ => None,
        }
    }

    /// The attached machine's Labs -> Thread groups setting. Linked threads use their own
    /// server's setting when rendered by that environment's clients.
    fn thread_groups_enabled(&self) -> bool {
        self.providers
            .as_ref()
            .is_some_and(Catalog::thread_groups_enabled)
    }

    fn scheduled_task_editor_data(
        &self,
        primary: &[crate::projects::ProjectEntry],
    ) -> crate::settings_scheduled_task_editor::EditorData {
        use crate::settings_scheduled_task_editor as ed;
        let options = |entries: &[crate::projects::ProjectEntry]| -> Vec<ed::ProjectOption> {
            entries
                .iter()
                .filter(|entry| !entry.scratch)
                .flat_map(|entry| {
                    entry.members.iter().map(|member| ed::ProjectOption {
                        id: member.id.clone(),
                        title: if member.title.is_empty() {
                            entry.title.clone()
                        } else {
                            member.title.clone()
                        },
                        pinned: member.pinned,
                        archived: member.archived,
                        root: member.root.clone(),
                        icon: entry.icon.clone(),
                    })
                })
                .collect()
        };
        let mut data = ed::EditorData::default();
        data.projects.insert("primary".to_owned(), options(primary));
        for other in &self.environments {
            data.projects
                .insert(other.id.clone(), options(&other.projects));
        }
        if let Some(catalog) = &self.providers {
            data.picker = catalog.picker(None);
            data.favorites = catalog.favorites();
            data.models = catalog
                .picker(None)
                .into_iter()
                .filter(|instance| instance.unavailable.is_none())
                .map(|instance| ed::ModelGroup {
                    instance_id: instance.instance_id,
                    name: instance.name,
                    models: instance
                        .models
                        .into_iter()
                        .map(|model| (model.slug, model.label, model.legacy))
                        .collect(),
                })
                .collect();
            let configured = catalog
                .trigger_for(None, None)
                .map(|trigger| (trigger.instance_id, trigger.slug));
            data.default_model = ed::default_model(&[configured], &data.instances());
        }
        if let Status::Connected {
            shell: Some(shell), ..
        } = &self.status
        {
            data.threads = shell
                .rows
                .iter()
                .map(|row| ed::ThreadOption {
                    id: row.id.clone(),
                    project_id: row.project_id.clone(),
                    title: row.title.clone(),
                })
                .collect();
        }
        data
    }

    fn can_pin(&self) -> bool {
        matches!(&self.status, Status::Connected { can_pin: true, .. })
    }

    fn picker_ids(&self) -> Option<Vec<String>> {
        let shell = self.shell()?;
        let active = active_project(self.selected_project.as_deref(), shell);
        let entries = &shell.project_entries;
        let listed = projects::picker_entries(entries, selected_id(self, active), "");
        Some(listed.into_iter().map(|entry| entry.key.clone()).collect())
    }

    /// One draggable row: the sidebar's `SidebarChrome` on the left, the thread breadcrumb right.
    fn top_bar(
        &self,
        narrow: bool,
        sidebar_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let border = cx.theme().border;
        let linked = self.linked_thread.as_ref();
        let active = if linked.is_some() {
            None
        } else {
            self.shell()
                .and_then(|shell| active_project(self.selected_project.as_deref(), shell))
        };
        let open = self.sidebar_open && !narrow;
        let title = match linked {
            Some(linked) => self.linked_thread_title(linked),
            None => self
                .shell()
                .zip(self.selected_thread.as_deref())
                .and_then(|(shell, id)| shell.rows.iter().find(|row| row.id == id))
                .map_or_else(|| "New thread".to_owned(), |row| row.title.clone()),
        };
        let has_context = linked.is_some() || self.shell().is_some();
        TitleBar::new()
            .h(px(TOPBAR_HEIGHT))
            .pl_0()
            .border_b_0()
            .bg(gpui::transparent_black())
            .child(self.sidebar_chrome(open, sidebar_width, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px_4()
                    .border_b_1()
                    .border_color(border)
                    .when(has_context, |row| {
                        row.child(self.breadcrumb(active, &title, cx))
                            .child(div().flex_1())
                            .when(self.details_cwd().is_some(), |row| {
                                row.child(self.details_toggle(cx))
                                    .when(linked.is_none(), |row| {
                                        row.child(self.terminal_toggle(cx))
                                    })
                            })
                            .when_some(self.project_action_control(cx), |row, control| {
                                row.child(control)
                            })
                            .when(self.right_panel_available(), |row| {
                                row.child(self.right_panel_toggle(cx))
                            })
                    }),
            )
    }

    /// The web's `PanelLayoutControls` terminal drawer toggle, pressed while the drawer is open.
    fn terminal_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pressed = self.terminal_visible();
        let foreground = cx.theme().foreground;
        header_icon_button(
            "toggle-terminal",
            Icons::PanelBottom,
            format!("Toggle terminal drawer ({})", terminal::TOGGLE_SHORTCUT).into(),
            true,
            cx,
        )
        .when(pressed, move |button| {
            button.bg(foreground.opacity(0.06)).text_color(foreground)
        })
        .on_click(cx.listener(|this, _, window, cx| this.toggle_terminal(window, cx)))
    }

    /// The web's `PanelLayoutControls` thread details toggle, pressed while the card is open.
    fn details_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pressed = self.details_open();
        let foreground = cx.theme().foreground;
        header_icon_button(
            "toggle-details",
            Icons::SquareMenu,
            format!("Toggle thread details ({})", details::TOGGLE_SHORTCUT).into(),
            true,
            cx,
        )
        .when(pressed, move |button| {
            button.bg(foreground.opacity(0.06)).text_color(foreground)
        })
        .on_click(cx.listener(|this, _, _, cx| this.toggle_details(cx)))
    }

    fn details_repositories(
        &self,
        environment: Option<&str>,
        project: Option<&ProjectEntry>,
        project_id: Option<&str>,
        cwd: &str,
        status: Option<&VcsStatus>,
    ) -> Vec<crate::details::Repository> {
        let mut repositories: Vec<crate::details::Repository> = Vec::new();
        let branch_at = |path: &str| {
            if path == cwd {
                status.and_then(|status| status.local.ref_name.clone())
            } else {
                match environment {
                    Some(environment) => self
                        .linked_branches
                        .get(&(environment.to_owned(), path.to_owned()))
                        .and_then(Option::as_ref)
                        .and_then(|branch| branch.name.clone()),
                    None => self
                        .branches
                        .get(path)
                        .and_then(Option::as_ref)
                        .and_then(|branch| branch.name.clone()),
                }
            }
        };
        let mut push = |name: String, path: String, is_repo: bool| {
            if path.is_empty() || repositories.iter().any(|repo| repo.path == path) {
                return;
            }
            let name = if name.trim().is_empty() {
                path.rsplit('/').next().unwrap_or(&path).to_owned()
            } else {
                name
            };
            let branch = branch_at(&path);
            let status = (path == cwd).then_some(status).flatten();
            let changes = status.map(VcsStatus::changes_totals);
            repositories.push(crate::details::Repository {
                name,
                branch,
                path,
                is_repo: is_repo || status.is_some_and(|status| status.local.is_repo),
                changed_files: status.map_or(0, |status| status.local.files.len()),
                insertions: changes.map_or(0, |lines| lines.insertions),
                deletions: changes.map_or(0, |lines| lines.deletions),
            });
        };
        if let Some(project) = project {
            let project_id = project_id.unwrap_or(&project.id);
            let member = project
                .members
                .iter()
                .find(|member| member.id == project_id);
            if let Some(member) = member {
                let root_is_repository = project.repository.is_some()
                    || status.is_some_and(|status| status.local.is_repo);
                if root_is_repository {
                    push(member.title.clone(), member.root.clone(), true);
                }
                for folder in &member.tracked_folders {
                    push(folder.name.clone(), folder.path.clone(), true);
                }
            } else if project_id == project.id
                && (project.repository.is_some()
                    || status.is_some_and(|status| status.local.is_repo))
            {
                push(project.title.clone(), project.root.clone(), true);
            }
        }
        repositories
    }

    /// The web's `ThreadDetailsCard`, fed the open thread's directory, status and limits.
    fn details_card(&self, available: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.details_open() {
            self.card.update(cx, |card, _| card.suspend());
            return None;
        }
        let Some(max_height) = details::card_height(self.main_width.get(), available) else {
            self.card.update(cx, |card, _| card.suspend());
            return None;
        };
        let Some(cwd) = self.details_cwd() else {
            self.card.update(cx, |card, _| card.suspend());
            return None;
        };
        if self.linked_thread.is_some() {
            let Some(props) = self.linked_details_props(max_height) else {
                self.card.update(cx, |card, _| card.suspend());
                return None;
            };
            self.card.update(cx, |card, cx| card.sync(props, cx));
            return Some(
                div()
                    .absolute()
                    .top(px(details::CARD_GAP))
                    .right(px(details::CARD_GAP))
                    .child(self.card.clone())
                    .into_any_element(),
            );
        }
        let shell = self.shell();
        let row = self
            .selected_thread
            .as_deref()
            .and_then(|id| shell?.rows.iter().find(|row| row.id == id));
        let project = shell.and_then(|shell| match row {
            Some(row) => shell
                .project_entries
                .iter()
                .find(|entry| entry.contains(&row.project_id)),
            None => active_project(self.selected_project.as_deref(), shell),
        });
        let status = self.vcs.get(&cwd).and_then(Option::as_ref).cloned();
        let project_id = row
            .map(|row| row.project_id.clone())
            .or_else(|| project.map(|entry| entry.id.clone()));
        let scripts = match (shell, project_id.as_deref()) {
            (Some(shell), Some(id)) => {
                let project_scripts = self.project_scripts_of(shell, id);
                self.resolved_project_scripts(id, &project_scripts)
            }
            _ => Vec::new(),
        };
        let (environment_id, environment_label) = match &self.status {
            Status::Connected {
                environment_id,
                label,
                ..
            } => (environment_id.clone(), strip::environment_label(label)),
            _ => (
                self.primary_environment_id.clone().unwrap_or_default(),
                "This device".to_owned(),
            ),
        };
        let permission = self.session_permissions.get(&environment_id);
        let props = Props {
            project_cwd: project
                .zip(project_id.as_deref())
                .and_then(|(entry, id)| entry.root_for(id))
                .unwrap_or(&cwd)
                .to_owned(),
            status: status.clone(),
            editors: self.installed_editors(),
            limits: row
                .zip(self.providers.as_ref())
                .and_then(|(row, catalog)| catalog.usage_limits(&row.provider_instance)),
            thread_id: row.map(|row| row.id.clone()),
            project_id: project_id.clone(),
            has_run: row.is_some_and(|row| row.has_run),
            can_publish: self
                .primary_environment_id
                .as_ref()
                .and_then(|id| self.session_permissions.get(id))
                .is_some_and(|state| state.grants_named("source-control:write")),
            max_height,
            appearance: settings_appearance::runtime(),
            sender: self.actions.clone(),
            environment_id: environment_id.clone(),
            environment_label,
            environment_is_local: url::Url::parse(&crate::config::primary_url())
                .ok()
                .and_then(|url| url.host().map(crate::details_card::is_loopback))
                .unwrap_or(false),
            live_generation: permission
                .filter(|state| state.grants(ScopeRequirement::OrchestrationRead))
                .and_then(|_| {
                    self.session_permission_generations
                        .get(&environment_id)
                        .copied()
                }),
            project_name: project.map(|entry| entry.title.clone()),
            scripts,
            repositories: self.details_repositories(
                None,
                project,
                project_id.as_deref(),
                &cwd,
                status.as_ref(),
            ),
            relationships: row
                .and_then(|row| shell?.relationships.get(&row.id))
                .cloned()
                .unwrap_or_default(),
            thread_details: row
                .and_then(|row| self.thread_details.as_ref().filter(|(id, _)| id == &row.id))
                .map(|(_, details)| details.clone())
                .unwrap_or_default(),
            can_operate: permission
                .is_some_and(|state| state.grants(ScopeRequirement::OrchestrationOperate)),
            can_run_scripts: row.is_some()
                && self.environment_can_operate_terminal(&environment_id),
            can_open_servers: permission.is_some_and(|state| state.grants_named("preview:operate")),
            can_stop_servers: self
                .providers
                .as_ref()
                .is_some_and(Catalog::local_server_stop)
                && self.environment_can_operate_terminal(&environment_id),
            cwd,
        };
        self.card.update(cx, |card, cx| card.sync(props, cx));
        Some(
            div()
                .absolute()
                .top(px(details::CARD_GAP))
                .right(px(details::CARD_GAP))
                .child(self.card.clone())
                .into_any_element(),
        )
    }

    /// The same card for a linked thread, with every value read from the environment that owns
    /// it. No attached project, provider or permission is borrowed.
    fn linked_details_props(&self, max_height: f32) -> Option<Props> {
        let linked = self.linked_thread.as_ref()?;
        let environment = self
            .environments
            .iter()
            .find(|environment| environment.id == linked.environment && environment.connected)?;
        let scope = environment.thread_scopes.get(&linked.thread_id)?;
        let cwd = self.details_cwd()?;
        let sender = crate::environments::sender(&linked.environment)?;
        let catalog = self.linked_providers.get(&linked.environment);
        let permission = self.session_permissions.get(&linked.environment);
        let project = environment
            .projects
            .iter()
            .find(|entry| entry.contains(&scope.project_id));
        let project_id = scope.project_id.clone();
        let status = self
            .linked_vcs
            .get(&(linked.environment.clone(), cwd.clone()))
            .and_then(Option::as_ref)
            .cloned();
        let project_scripts = environment
            .project_scripts
            .get(&project_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let scripts =
            self.resolved_linked_project_scripts(&linked.environment, &project_id, project_scripts);
        let can_terminal = self.environment_can_operate_terminal(&linked.environment);
        Some(Props {
            project_cwd: project
                .and_then(|entry| entry.root_for(&project_id))
                .unwrap_or(&cwd)
                .to_owned(),
            status: status.clone(),
            editors: catalog.map_or_else(Vec::new, |catalog| {
                details::installed_editors(catalog.available_editors())
            }),
            limits: catalog.and_then(|catalog| catalog.usage_limits(&scope.provider_instance)),
            thread_id: Some(linked.thread_id.clone()),
            project_id: Some(project_id.clone()),
            has_run: scope.has_run,
            can_publish: permission.is_some_and(|state| state.grants_named("source-control:write")),
            max_height,
            appearance: settings_appearance::runtime(),
            sender,
            environment_id: linked.environment.clone(),
            environment_label: environment.label.clone(),
            environment_is_local: false,
            live_generation: permission
                .filter(|state| state.grants(ScopeRequirement::OrchestrationRead))
                .and_then(|_| {
                    self.session_permission_generations
                        .get(&linked.environment)
                        .copied()
                }),
            project_name: project.map(|entry| entry.title.clone()),
            scripts,
            repositories: self.details_repositories(
                Some(&linked.environment),
                project,
                Some(&project_id),
                &cwd,
                status.as_ref(),
            ),
            relationships: environment
                .relationships
                .get(&linked.thread_id)
                .cloned()
                .unwrap_or_default(),
            thread_details: self
                .linked_thread_details
                .get(&(linked.environment.clone(), linked.thread_id.clone()))
                .cloned()
                .unwrap_or_default(),
            can_operate: permission
                .is_some_and(|state| state.grants(ScopeRequirement::OrchestrationOperate)),
            can_run_scripts: can_terminal,
            // The tab runs in the owning environment's server browser, so opening needs both
            // the owner's preview permission and its advertised server-browser capability.
            can_open_servers: permission.is_some_and(|state| state.grants_named("preview:operate"))
                && catalog.is_some_and(Catalog::server_browser),
            can_stop_servers: catalog.is_some_and(Catalog::local_server_stop) && can_terminal,
            cwd,
        })
    }

    /// The web's `SidebarChrome`: toggle, then the brand and history while the sidebar is shown.
    fn sidebar_chrome(&self, open: bool, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let runtime = settings_appearance::runtime();
        let artwork = runtime.environment_identification.artwork(Stage::current());
        let backdrop = open && artwork.is_some();
        let pill = (runtime.environment_identification == EnvironmentIdentification::Pill)
            .then(|| Stage::current().pill_label())
            .flatten();
        let (brand, brand_muted) = if backdrop {
            (gpui::white(), gpui::white().opacity(0.7))
        } else {
            (cx.theme().foreground, cx.theme().muted_foreground)
        };
        let toggle = Kbd::format(&Keystroke::parse("cmd-b").expect("valid keystroke"));
        let shortcut = |keys| Kbd::format(&Keystroke::parse(keys).expect("valid keystroke"));
        let border = cx.theme().border;
        let brand_width = self.brand_width.clone();
        let content =
            h_flex()
                .relative()
                .h_full()
                .flex_shrink_0()
                .gap_1()
                .when(open, |row| {
                    row.child(
                        canvas(
                            move |rect, _, _| brand_width.set(f32::from(rect.right()) + 12.),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                })
                .child(
                    nav_button(
                        "toggle-sidebar",
                        if open {
                            IconName::PanelLeftClose
                        } else {
                            IconName::PanelLeft
                        },
                        format!("Toggle main sidebar ({toggle})").into(),
                        true,
                        backdrop,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_sidebar(narrow_window(window), cx)
                    })),
                )
                // Like the web, the brand and history live in the sidebar and hide with it.
                .when(open, |bar| {
                    bar.child(
                        h_flex()
                            .id("sidebar-brand")
                            .ml_1()
                            .h(px(28.))
                            .px_1()
                            .gap_1()
                            .rounded_md()
                            .text_sm()
                            .text_color(brand)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.go_home(cx)))
                            .child(div().font_weight(FontWeight::BOLD).child("T3"))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(brand_muted)
                                    .child("Code"),
                            ),
                    )
                    .children(pill.map(|label| {
                        div()
                            .ml_1()
                            .px_2()
                            .py(px(2.))
                            .rounded(px(6.))
                            .bg(gpui::white().opacity(0.14))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(brand)
                            .child(label)
                    }))
                    .child(
                        nav_button(
                            "go-back",
                            IconName::ArrowLeft,
                            format!("Go back ({})", shortcut("cmd-[")).into(),
                            self.history.can_back(),
                            backdrop,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
                    )
                    .child(
                        nav_button(
                            "go-forward",
                            IconName::ArrowRight,
                            format!("Go forward ({})", shortcut("cmd-]")).into(),
                            self.history.can_forward(),
                            backdrop,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.go_forward(cx))),
                    )
                });
        h_flex()
            .h_full()
            .flex_shrink_0()
            .when(open, |row| row.w(px(width)))
            .when(!open, |row| row.border_b_1().border_color(border))
            .pl(px(TITLEBAR_CONTENT_LEFT))
            .pr_3()
            .child(content)
    }

    /// Picking a project starts a new thread in it.
    fn select_project(&mut self, id: String, cx: &mut Context<Self>) {
        let route = Route {
            project: Some(id),
            thread: None,
        };
        self.history.visit(route.clone());
        self.picker_open = false;
        self.apply_route(route, cx);
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(route) = self.history.back().cloned() {
            self.apply_route(route, cx);
        }
    }

    fn go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(route) = self.history.forward().cloned() {
            self.apply_route(route, cx);
        }
    }

    fn toggle_sidebar(&mut self, narrow: bool, cx: &mut Context<Self>) {
        (self.sidebar_open, self.sidebar_overlay_open) =
            toggled(narrow, self.sidebar_open, self.sidebar_overlay_open);
        cx.notify();
    }

    fn close_sidebar_overlay(&mut self, cx: &mut Context<Self>) {
        self.sidebar_overlay_open = false;
        cx.notify();
    }

    /// The web's mobile `Sheet`: a dimmed backdrop and a left drawer sliding in over the content.
    fn sidebar_drawer(
        &self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drawer = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(width))
            .occlude()
            .shadow_lg()
            .child(self.sidebar_surface(width, cx))
            .child(
                v_flex()
                    .size_full()
                    .child(
                        TitleBar::new()
                            .h(px(TOPBAR_HEIGHT))
                            .pl_0()
                            .border_b_0()
                            .bg(gpui::transparent_black())
                            .child(self.sidebar_chrome(true, width, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(self.sidebar(width, window, cx)),
                    ),
            )
            .with_animation(
                "sidebar-drawer",
                Animation::new(Duration::from_millis(SHEET_MS)).with_easing(ease_in_out),
                |drawer, delta| drawer.left(px(-SHEET_SLIDE * (1. - delta))).opacity(delta),
            );
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("sidebar-backdrop")
                    .absolute()
                    .inset_0()
                    .cursor_default()
                    .bg(cx.theme().background.opacity(0.6))
                    .on_click(cx.listener(|this, _, _, cx| this.close_sidebar_overlay(cx)))
                    .with_animation(
                        "sidebar-backdrop",
                        Animation::new(Duration::from_millis(SHEET_MS)).with_easing(ease_in_out),
                        |backdrop, delta| backdrop.opacity(delta),
                    ),
            )
            .child(drawer)
            .into_any_element()
    }

    /// The sidebar's background, border and stage art, painted under the top bar and sidebar
    /// so the art runs behind both, as the web's `SidebarStageBackdrop` does.
    fn sidebar_surface(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let artwork = stage_artwork();
        div()
            .absolute()
            .top_0()
            .left_0()
            .bottom_0()
            .w(px(width))
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .when(artwork.is_some(), |surface| {
                surface.child(
                    img(stage_asset(artwork.unwrap()))
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(width))
                        .h(px(STAGE_BACKDROP_HEIGHT))
                        .object_fit(ObjectFit::Cover),
                )
            })
    }

    /// The web's `SidebarRail`: drag to resize, double-click to reset.
    fn sidebar_rail(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let line = cx.theme().sidebar_border;
        h_flex()
            .id("sidebar-rail")
            .group("sidebar-rail")
            .absolute()
            .top(px(TOPBAR_HEIGHT))
            .bottom_0()
            .left(px(width - SIDEBAR_RAIL_WIDTH / 2.))
            .w(px(SIDEBAR_RAIL_WIDTH))
            .justify_center()
            .occlude()
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.sidebar_width = SIDEBAR_DEFAULT_WIDTH;
                        cx.notify();
                    }
                }),
            )
            .on_drag(SidebarResize, |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<SidebarResize>, window, cx| {
                    let viewport = f32::from(window.viewport_size().width);
                    this.sidebar_width = clamp_sidebar_width(
                        f32::from(event.event.position.x),
                        this.brand_width.get(),
                        viewport,
                    );
                    cx.notify();
                }),
            )
            .child(
                div()
                    .h_full()
                    .w(px(2.))
                    .group_hover("sidebar-rail", move |style| style.bg(line)),
            )
    }

    fn sidebar(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendered_sidebar_width.set(width);
        let rows = self.sidebar_rows();
        let grouped = thread_groups::for_display(&rows, true);
        let rows: &[ThreadRow] = grouped.as_ref();
        let shelves = shelves(rows, self.shelves);
        let top = top_rows(rows);
        let top = thread_groups::items(
            rows,
            &top,
            None,
            true,
            &self.collapsed_groups,
            self.sidebar_selection(),
        );
        let appearance = settings_appearance::runtime();
        let mut list = v_flex()
            .id("threads")
            .flex_1()
            .min_h_0()
            .gap_px()
            .overflow_y_scroll();
        for item in top {
            list = list.child(self.thread_list_item(item, rows, &appearance, cx));
        }
        for (position, shelf) in shelves.into_iter().enumerate() {
            list = list.child(self.shelf(shelf, position == 0, rows, &appearance, cx));
        }
        v_flex()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .gap_2()
            .p_2()
            .child(self.sidebar_header(window, cx))
            .child(list)
            .child(self.sidebar_footer(cx))
    }

    /// The attached environment's rows plus each connected environment's own rows. A machine
    /// with Thread groups off keeps its rows but reads them as ungrouped, matching the web.
    fn sidebar_rows(&self) -> Vec<ThreadRow> {
        let mut rows = Vec::new();
        let scope = self.scope();
        if let Some(environment) = self.connected_environment_id() {
            let enabled = self.thread_group_menu_available_for(environment);
            if let Some(shell) = self.shell() {
                let scoped = projects::scoped_rows(&shell.rows, &shell.project_entries, &scope);
                rows.extend(scoped.iter().cloned().map(|mut row| {
                    row.environment = environment.to_owned();
                    if !enabled {
                        row.group = None;
                    }
                    row
                }));
            }
        }
        for environment in &self.environments {
            if !environment.connected {
                continue;
            }
            let enabled = environment.thread_groups && environment.thread_groups_supported;
            let scoped = projects::scoped_rows(&environment.rows, &environment.projects, &scope);
            rows.extend(scoped.iter().cloned().map(|mut row| {
                row.environment = environment.id.clone();
                if !enabled {
                    row.group = None;
                }
                row
            }));
        }
        rows
    }

    fn sidebar_selection(&self) -> Option<(&str, &str)> {
        if let Some(linked) = &self.linked_thread {
            return Some((&linked.environment, &linked.thread_id));
        }
        self.connected_environment_id()
            .zip(self.selected_thread.as_deref())
    }

    /// A sidebar row; picking it opens the thread, and closes the overlay like the web.
    fn thread_item(
        &self,
        row: &ThreadRow,
        appearance: &settings_appearance::RuntimeAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let attached = self.connected_environment_id() == Some(row.environment.as_str());
        let selected = if attached {
            self.selected_thread.as_deref() == Some(row.id.as_str())
        } else {
            self.linked_thread.as_ref().is_some_and(|linked| {
                linked.environment == row.environment && linked.thread_id == row.id
            })
        };
        let id = row.id.clone();
        let project = if attached {
            self.shell().and_then(|shell| {
                shell
                    .project_entries
                    .iter()
                    .find(|e| e.contains(&row.project_id))
            })
        } else {
            self.environments
                .iter()
                .find(|environment| environment.id == row.environment)
                .and_then(|environment| {
                    environment
                        .projects
                        .iter()
                        .find(|entry| entry.contains(&row.project_id))
                })
        };
        let provider = if attached {
            self.providers
                .as_ref()
                .and_then(|catalog| catalog.instance(&row.provider_instance))
        } else {
            None
        };
        let environment = if attached {
            match &self.status {
                Status::Connected { label, machine, .. } => {
                    Some((strip::environment_label(label), *machine))
                }
                _ => None,
            }
        } else {
            self.environments
                .iter()
                .find(|environment| environment.id == row.environment)
                .map(|environment| {
                    let label = if environment.label.trim().is_empty() {
                        "Linked".to_owned()
                    } else {
                        strip::environment_label(&environment.label)
                    };
                    (label, environment.machine)
                })
        };
        let running_terminals = match &self.status {
            Status::Connected { environment_id, .. } => self
                .terminal_running
                .get(environment_id)
                .and_then(|threads| threads.get(&row.id))
                .copied()
                .unwrap_or(0),
            _ => 0,
        };
        let anchor = Rc::new(Cell::new(Bounds::default()));
        let card = ThreadCard::new(
            row,
            project,
            provider.as_ref(),
            self.providers.as_ref(),
            environment.clone(),
        );
        let theme = cx.theme();
        let (muted, dark) = (theme.muted_foreground, theme.is_dark());
        let pr_control = attached
            .then(|| {
                row.pr.as_ref().map(|badge| {
                    let weak = cx.weak_entity();
                    let list_id = row.id.clone();
                    let (open_weak, thread, project_id) =
                        (weak.clone(), row.id.clone(), row.project_id.clone());
                    let open: OpenPullRequest = Rc::new(move |line, cx| {
                        let reference = crate::pull_request::Reference {
                            project_id: project_id.clone(),
                            host: Some(line.host.clone()).filter(|host| !host.is_empty()),
                            repository: line.repository.clone(),
                            number: line.number,
                        };
                        let (thread, url) = (thread.clone(), Some(line.url.clone()));
                        open_weak
                            .update(cx, |this, cx| {
                                this.open_pull_request(thread, reference, url, cx)
                            })
                            .ok();
                    });
                    pr_badge_control(
                        row,
                        badge,
                        muted,
                        dark,
                        move |cx| {
                            let list_id = list_id.clone();
                            weak.update(cx, |this, cx| this.open_thread(Some(list_id), cx))
                                .ok();
                        },
                        open,
                    )
                })
            })
            .flatten();
        let environment_id = row.environment.clone();
        let dom_id = if attached {
            row.id.clone()
        } else {
            format!("{}:{}", row.environment, row.id)
        };
        let menu_thread = (self.thread_group_menu_available_for(&row.environment)
            || self.thread_popout_menu_available_for(&row.environment))
        .then(|| (row.environment.clone(), row.id.clone()));
        let menu_view = cx.entity();
        let row = thread_row(
            row,
            project,
            provider,
            environment,
            selected,
            dom_id,
            self.rendered_sidebar_width.get(),
            &appearance.sidebar_row_layout,
            running_terminals,
            RowParts {
                anchor: anchor.clone(),
                pr_control,
            },
            cx,
        )
        .tooltip(move |window, cx| {
            let card = card.clone();
            let place = card_offset(anchor.get(), window.mouse_position());
            cx.new(|_| ThreadHoverCard { card, place }).into()
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            if this.connected_environment_id() == Some(environment_id.as_str()) {
                this.open_thread(Some(id.clone()), cx);
            } else {
                this.open_thread_target(&environment_id, &id, window, cx);
            }
        }));
        let Some(menu_thread) = menu_thread else {
            return row.into_any_element();
        };
        row.context_menu(move |menu, window, cx| {
            let view = menu_view.clone();
            let (environment, thread) = menu_thread.clone();
            let (target, state) = {
                let this = menu_view.read(cx);
                let target = this.group_target_for_thread(&environment, &thread);
                let state = target.as_ref().map(|target| this.thread_menu_state(target));
                (target, state)
            };
            let menu = match (target, state) {
                (Some(target), Some((true, enabled, groups))) => MainView::thread_context_menu(
                    menu,
                    target,
                    groups,
                    enabled,
                    view.clone(),
                    window,
                    cx,
                ),
                _ => menu,
            };
            menu_view
                .read(cx)
                .thread_popout_context_menu(menu, &environment, &thread, view)
        })
        .into_any_element()
    }

    fn thread_list_item(
        &self,
        item: ThreadListItem,
        rows: &[ThreadRow],
        appearance: &settings_appearance::RuntimeAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match item {
            ThreadListItem::Thread(index) => div()
                .flex_shrink_0()
                .child(self.thread_item(&rows[index], appearance, cx))
                .into_any_element(),
            ThreadListItem::Group {
                group,
                section,
                count,
                partial,
            } => self
                .group_heading(group, section, count, partial, cx)
                .into_any_element(),
        }
    }

    /// A group heading in the normal sidebar: collapse it, or start a draft in the group.
    fn group_heading(
        &self,
        group: ThreadGroup,
        section: Section,
        count: usize,
        partial: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover, foreground) =
            (theme.muted_foreground, theme.list_hover, theme.foreground);
        let can_manage = self.can_manage_thread_groups()
            && self.group_operation.is_none()
            && self
                .group_targets_for_group(&group.id)
                .iter()
                .any(|target| self.connected_environment_id() == Some(target.environment.as_str()));
        let collapsed = self
            .collapsed_groups
            .contains(&thread_groups::collapse_key(section, &group.id));
        let collapse_key = thread_groups::collapse_key(section, &group.id);
        let toggle = cx.listener(move |this, _, _, cx| {
            if !this.collapsed_groups.insert(collapse_key.clone()) {
                this.collapsed_groups.remove(&collapse_key);
            }
            cx.notify();
        });
        let new_group = group.clone();
        let new_thread = cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.new_thread_in_group(new_group.clone(), cx);
        });
        let id = SharedString::from(format!("thread-group-{}-{}", section as u8, group.id));
        let new_id = SharedString::from(format!("thread-group-new-{}-{}", section as u8, group.id));
        let count = format!("{count}{}", if partial { "+" } else { "" });
        let new_button = can_manage.then(|| {
            div()
                .id(new_id.clone())
                .debug_selector({
                    let id = new_id.clone();
                    move || id.to_string()
                })
                .flex_shrink_0()
                .rounded_sm()
                .p_0p5()
                .text_color(muted)
                .hover(|style| style.bg(theme.accent))
                .tooltip(tooltip("New thread in group"))
                .child(Icon::new(Icons::Plus).size(px(12.)))
                .on_click(new_thread)
        });
        let heading = h_flex()
            .id(id.clone())
            .debug_selector({
                let id = id.clone();
                move || id.to_string()
            })
            .h(px(32.))
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_2()
            .rounded_md()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(if collapsed {
                    Icons::ChevronRight
                } else {
                    Icons::ChevronDown
                })
                .size(px(12.))
                .text_color(muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(foreground)
                    .child(group.name),
            )
            .child(div().text_xs().text_color(muted).child(count))
            .children(new_button)
            .on_click(toggle);
        if !self
            .group_targets_for_group(&group.id)
            .iter()
            .any(|target| self.thread_group_menu_available_for(&target.environment))
        {
            return heading.into_any_element();
        }
        let menu_group = group.id.clone();
        let menu_view = cx.entity();
        heading
            .context_menu(move |menu, _, cx| {
                let group_id = menu_group.clone();
                let view = menu_view.clone();
                let this = menu_view.read(cx);
                this.group_heading_context_menu(menu, group_id, view)
            })
            .into_any_element()
    }

    /// One collapsible shelf: its header, then its rows while expanded. The first shelf takes
    /// the free space above it (`mt-auto`), so shelves sit at the bottom until content overflows.
    fn shelf(
        &self,
        shelf: Shelf,
        first: bool,
        all: &[ThreadRow],
        appearance: &settings_appearance::RuntimeAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Shelf {
            section,
            count,
            expanded,
        } = shelf;
        let index = shelf_index(section);
        let (muted, hover) = (cx.theme().muted_foreground, cx.theme().list_hover);
        let mut items: Vec<AnyElement> = vec![
            shelf_header(section, count, expanded, muted, hover)
                .flex_shrink_0()
                .when(first, |header| header.mt_auto())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shelves[index] = !this.shelves[index];
                    cx.notify();
                }))
                .into_any_element(),
        ];
        let mut more = 0;
        {
            let selected = self.sidebar_selection();
            let mut rows = shelf_rows(all, section, expanded, selected);
            if section == Section::Settled && expanded {
                let window = settled_window(&rows, all, self.settled_shown, selected);
                rows = window.rows;
                more = window.more;
            }
            let all_settled;
            let full = if section == Section::Settled {
                all_settled = shelf_rows(all, section, true, selected);
                Some(all_settled.as_slice())
            } else {
                None
            };
            items.extend(
                thread_groups::items(all, &rows, full, true, &self.collapsed_groups, selected)
                    .into_iter()
                    .map(|item| self.thread_list_item(item, all, appearance, cx)),
            );
        }
        if more > 0 {
            items.push(
                h_flex()
                    .id("settled-show-more")
                    .h(px(36.))
                    .flex_shrink_0()
                    .mx(px(2.))
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .text_xs()
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(|style| style.bg(hover))
                    .child(Icon::new(IconName::ChevronDown).size(px(12.)))
                    .child(format!("Show {more} more"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settled_shown += SETTLED_TAIL_PAGE_COUNT;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        v_flex()
            .gap_px()
            .flex_shrink_0()
            .when(first, |shelf| shelf.mt_auto())
            .children(items)
            .into_any_element()
    }

    /// The web's `SidebarChromeFooter`: utility buttons left, the update control right.
    fn sidebar_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let navigation = self.navigation_entries;
        h_flex()
            .pt_1()
            .gap_px()
            .child(
                footer_button(
                    "settings",
                    Icon::new(IconName::Settings),
                    tr("Settings"),
                    cx,
                )
                .debug_selector(|| "sidebar-settings".to_owned())
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            )
            .when(
                navigation.is_visible(NavigationEntry::PullRequests),
                |footer| {
                    footer.child(
                        footer_button(
                            "pull-requests",
                            Icon::new(Icons::GitPullRequest),
                            tr("Pull requests"),
                            cx,
                        )
                        .debug_selector(|| "sidebar-pull-requests".to_owned())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_dictation();
                            this.pull_requests_open = true;
                            this.issues_open = false;
                            this.close_linked_thread(cx);
                            this.close_panel_linked_thread();
                            this.sidebar_overlay_open = false;
                            this.pull_requests_page.update(cx, |page, cx| page.open(cx));
                            cx.notify();
                        })),
                    )
                },
            )
            .when(
                navigation.is_visible(NavigationEntry::Issues) && self.issues_supported_somewhere(),
                |footer| {
                    footer.child(
                        footer_button("issues", Icon::new(Icons::CircleDot), tr("Issues"), cx)
                            .debug_selector(|| "sidebar-issues".to_owned())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_dictation();
                                this.issues_open = true;
                                this.pull_requests_open = false;
                                this.close_linked_thread(cx);
                                this.close_panel_linked_thread();
                                this.sidebar_overlay_open = false;
                                this.open_issues(cx);
                                cx.notify();
                            })),
                    )
                },
            )
            .when(navigation.is_visible(NavigationEntry::Usage), |footer| {
                footer.child(
                    footer_button(
                        "usage",
                        Icon::new(Icons::ChartNoAxesColumn),
                        tr("Usage"),
                        cx,
                    )
                    .debug_selector(|| "sidebar-usage".to_owned())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.usage.update(cx, |usage, cx| usage.open(window, cx));
                    })),
                )
            })
            .child(div().flex_1())
            .child(update_button(cx))
    }

    /// The web's `SidebarThreadHeader`: search, then the project filter, add project and new thread.
    fn sidebar_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit_assets::IconName as Icons;
        let has_projects = self
            .shell()
            .is_some_and(|shell| !shell.project_entries.is_empty());
        let new_thread = Kbd::format(&Keystroke::parse("cmd-n").expect("valid keystroke"));
        let focused = self.search.focus_handle(cx).is_focused(window);
        let (hover, ring) = (cx.theme().list_hover, cx.theme().ring.opacity(0.7));
        h_flex()
            .gap_1()
            .child(
                // The web's unstyled search: only hover and focus paint the row.
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_8()
                    .px_2()
                    .gap_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .text_color(cx.theme().muted_foreground)
                    .hover(move |style| style.bg(hover))
                    .when(focused, |row| row.bg(hover).border_color(ring))
                    .child(Icon::new(IconName::Search).size_4())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(Input::new(&self.search).appearance(false).small()),
                    ),
            )
            .when(has_projects, |row| row.child(self.scope_menu(cx)))
            .child(
                header_icon_button(
                    "add-project",
                    Icons::FolderPlus,
                    key_or_text("a98430e73239726f", "Add project").into(),
                    true,
                    cx,
                )
                .debug_selector(|| "sidebar-add-project".into())
                .on_click(cx.listener(|this, _, window, cx| this.add_project(window, cx))),
            )
            .child(
                header_icon_button(
                    "new-thread",
                    Icons::SquarePen,
                    format!("New thread ({new_thread})").into(),
                    has_projects,
                    cx,
                )
                .when(has_projects, |button| {
                    button.on_click(cx.listener(|this, _, _, cx| this.new_thread(cx)))
                }),
            )
    }

    /// The web's project scope combobox: "All projects" and one row per project; a shift click
    /// adds a project to the scope instead of replacing it.
    fn scope_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let search = self.scope_search.clone();
        let entries = self
            .shell()
            .map_or_else(Vec::new, |shell| shell.project_entries.clone());
        let scope = self.scope();
        let scoped: Vec<_> = entries
            .iter()
            .filter(|entry| scope.contains(&entry.key))
            .map(|entry| entry.icon.clone())
            .collect();
        let label = {
            let names: Vec<&str> = entries
                .iter()
                .filter(|entry| scope.contains(&entry.key))
                .map(|entry| entry.title.as_str())
                .collect();
            if names.is_empty() {
                "Filter threads by project".to_owned()
            } else {
                format!("Filter threads by project: {}", names.join(", "))
            }
        };
        Popover::new("project-scope")
            .anchor(Anchor::TopLeft)
            .open(self.scope_open)
            .track_focus(&search.focus_handle(cx))
            .p_0()
            .on_open_change({
                let (view, search) = (view.clone(), search.clone());
                move |open, window, cx| {
                    search.update(cx, |state, cx| state.set_value("", window, cx));
                    view.update(cx, |this, cx| {
                        this.scope_open = *open;
                        cx.notify();
                    });
                }
            })
            .trigger(ScopeTrigger {
                label: label.into(),
                scoped,
                open: false,
            })
            .content(move |_, _, cx| {
                let query = search.read(cx).value();
                let listed = projects::picker_entries(&entries, None, &query);
                let theme = cx.theme();
                let muted = theme.muted_foreground;
                let (hover, selected, border) = (theme.list_hover, theme.list_active, theme.border);
                let row = |id: SharedString, active: bool, key: Option<String>| {
                    let view = view.clone();
                    h_flex()
                        .id(id)
                        .gap_2()
                        .px_2()
                        .py_1p5()
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .when(active, |row| row.bg(selected))
                        .hover(move |style| style.bg(hover))
                        .on_click(move |event, _, cx| {
                            let additive = event.modifiers().shift;
                            view.update(cx, |this, cx| {
                                this.pick_scope(key.as_deref(), additive, cx)
                            });
                        })
                };
                let all = "all projects".contains(query.trim().to_lowercase().as_str());
                let rows = listed.iter().enumerate().map(|(index, entry)| {
                    let active = scope.contains(&entry.key);
                    row(
                        format!("scope-{index}").into(),
                        active,
                        Some(entry.key.clone()),
                    )
                    .child(project_icon(&entry.icon, 20., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .child(entry.title.clone()),
                    )
                    .when(active, |row| {
                        row.child(Icon::new(IconName::Check).size_4().text_color(muted))
                    })
                });
                v_flex()
                    .w(px(288.))
                    .rounded_lg()
                    .overflow_hidden()
                    .child(
                        div().px_3().pt(px(10.)).child(
                            h_flex()
                                .pb(px(6.))
                                .border_b_1()
                                .border_color(border.opacity(0.7))
                                .child(
                                    Input::new(&search)
                                        .appearance(false)
                                        .h(px(26.))
                                        .px_0()
                                        .prefix(
                                            Icon::new(IconName::Search)
                                                .size_4()
                                                .text_color(muted.opacity(0.55)),
                                        ),
                                ),
                        ),
                    )
                    .child(
                        v_flex()
                            .id("scope-list")
                            .max_h(px(PICKER_MAX_HEIGHT - PICKER_SEARCH_HEIGHT))
                            .overflow_y_scroll()
                            .p_1()
                            .when(all, |list| {
                                list.child(
                                    row("scope-all".into(), scope.is_empty(), None)
                                        .child(
                                            div()
                                                .flex()
                                                .flex_shrink_0()
                                                .justify_center()
                                                .size(px(20.))
                                                .child(
                                                    Icon::new(Icons::Folder)
                                                        .size_4()
                                                        .text_color(muted),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_sm()
                                                .truncate()
                                                .child("All projects"),
                                        )
                                        .when(scope.is_empty(), |row| {
                                            row.child(
                                                Icon::new(IconName::Check)
                                                    .size_4()
                                                    .text_color(muted),
                                            )
                                        }),
                                )
                            })
                            .children(rows)
                            .when(!all && listed.is_empty(), |list| {
                                list.child(div().p_2().text_sm().text_color(muted).child(
                                    key_or_text("08ff4b5e32bc46b8", "No matching projects."),
                                ))
                            }),
                    )
            })
    }

    /// The main content, with the thread details card floating at its top right when it fits.
    fn main_area(&mut self, viewport_height: f32, cx: &mut Context<Self>) -> AnyElement {
        if let Some((environment, thread)) = self
            .linked_thread
            .as_ref()
            .map(|linked| (linked.environment.clone(), linked.thread_id.clone()))
        {
            if self.is_thread_popped_out(&environment, &thread) {
                return self.popped_out_placeholder(&environment, &thread, cx);
            }
        } else if let Some(thread) = self.selected_thread.as_deref()
            && let Some(environment) = self
                .connected_environment_id()
                .map(str::to_owned)
                .or_else(|| self.primary_environment_id.clone())
            && self.is_thread_popped_out(&environment, thread)
        {
            return self.popped_out_placeholder(&environment, thread, cx);
        }
        if self.pull_requests_open || self.issues_open {
            self.card.update(cx, |card, _| card.suspend());
        }
        if self.pull_requests_open {
            return self.pull_requests_page.clone().into_any_element();
        }
        if self.issues_open {
            return self.issues_page.clone().into_any_element();
        }
        let drawer = self.terminal_drawer(viewport_height, cx);
        let drawer_height = if self.terminal_visible() {
            self.terminal_height(viewport_height)
        } else {
            0.
        };
        let card = self.details_card(viewport_height - TOPBAR_HEIGHT - drawer_height, cx);
        let width = self.main_width.get();
        let chat = details::lane_insets(width, card.is_some(), self.chat_width);
        let lane =
            if card.is_some() && (self.selected_thread.is_some() || self.linked_thread.is_some()) {
                details::preview_lane_insets(width, chat, self.html_preview_width)
            } else {
                chat
            };
        self.main_chat_insets = (chat.0 - lane.0, chat.1 - lane.1);
        self.main_lane = (width - lane.0 - lane.1 - details::TRANSCRIPT_ROW_PADDING * 2.).max(0.);
        let content = self.main_content(viewport_height, cx);
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(card.is_some(), |area| area.pl(px(lane.0)).pr(px(lane.1)))
                    .child(content)
                    .children(card)
                    .children(self.floating_preview(cx)),
            )
            .children(drawer)
            .into_any_element()
    }

    /// The web's `ThreadTerminalDrawer`: the thread's shell under the chat, its top edge draggable.
    fn terminal_drawer(&self, viewport_height: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.terminal_visible() {
            return None;
        }
        let line = cx.theme().border;
        let height = self.terminal_height(viewport_height);
        Some(
            div()
                .relative()
                .flex_none()
                .w_full()
                .h(px(height))
                .border_t_1()
                .border_color(line)
                .child(self.terminal_body(cx))
                .child(
                    div()
                        .id("terminal-resize")
                        .absolute()
                        .top(px(-TERMINAL_HANDLE_HEIGHT / 2.))
                        .left_0()
                        .right_0()
                        .h(px(TERMINAL_HANDLE_HEIGHT))
                        .occlude()
                        .cursor_row_resize()
                        .on_drag(TerminalResizeDrag, |drag, _, _, cx| {
                            cx.stop_propagation();
                            cx.new(|_| drag.clone())
                        })
                        .on_drag_move(cx.listener(
                            |this, event: &DragMoveEvent<TerminalResizeDrag>, window, cx| {
                                let Some(key) = this.terminal_scope() else {
                                    return;
                                };
                                let viewport = f32::from(window.viewport_size().height);
                                let dragged = viewport - f32::from(event.event.position.y);
                                this.terminal_heights.insert(key, dragged);
                                cx.notify();
                            },
                        )),
                )
                .into_any_element(),
        )
    }

    /// The drawer's panes, with the toolbar floating over them, or the sidebar beside them once
    /// there is more than one terminal.
    fn terminal_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((key, terminals)) = self.active_terminal() else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let (background, border) = (theme.background, theme.border);
        let sidebar = terminals.count() > 1;
        let linked = matches!(key.owner, TerminalOwner::Linked(_));
        let panes = self.terminal_panes(&key, terminals, cx);
        let buttons = self.terminal_buttons(terminals, sidebar, cx);
        let (pill, side) = if sidebar {
            (None, Some(buttons))
        } else {
            (Some(buttons), None)
        };
        div()
            .relative()
            .size_full()
            .flex()
            .bg(background)
            .when(sidebar, |body| body.gap(px(6.)))
            .child(div().flex_1().min_w_0().h_full().child(panes))
            .when_some(pill, |body, [split, split_vertical, new, close]| {
                let line = border.opacity(0.8);
                let separator = move || div().h(px(16.)).w(px(1.)).bg(line);
                let bar = h_flex()
                    .absolute()
                    .top(px(8.))
                    .right(px(8.))
                    .items_center()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(line)
                    .bg(background)
                    .shadow_xs();
                // A linked transcript only opens the terminal its project action needs. Other
                // terminal management stays on the attached environment.
                if linked {
                    body.child(bar.child(close))
                } else {
                    body.child(
                        bar.child(split)
                            .child(separator())
                            .child(split_vertical)
                            .child(separator())
                            .child(new)
                            .child(separator())
                            .child(close),
                    )
                }
            })
            .when_some(side, |body, [split, split_vertical, new, close]| {
                let line = border.opacity(0.7);
                let divided =
                    move |button: gpui::Stateful<gpui::Div>| button.border_l_1().border_color(line);
                body.child(
                    v_flex()
                        .w(px(TERMINAL_SIDEBAR_WIDTH))
                        .min_w(px(TERMINAL_SIDEBAR_WIDTH))
                        .h_full()
                        .border_1()
                        .border_color(line)
                        .bg(cx.theme().muted.opacity(0.1))
                        .child(
                            h_flex()
                                .h(px(22.))
                                .items_stretch()
                                .justify_end()
                                .border_b_1()
                                .border_color(line)
                                .child(split)
                                .child(divided(split_vertical))
                                .child(divided(new))
                                .child(divided(close)),
                        )
                        .child(self.terminal_list(terminals, cx)),
                )
            })
            .into_any_element()
    }

    /// The web's split, split vertically, new and close buttons, with its labels and shortcuts.
    fn terminal_buttons(
        &self,
        terminals: &Terminals,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) -> [gpui::Stateful<gpui::Div>; 4] {
        let limit = terminals.split_limit_reached();
        let active = terminals.active.clone();
        let accent = cx
            .theme()
            .foreground
            .opacity(if sidebar { 0.042 } else { 0.06 });
        let split_label = |direction: &str, shortcut: &str| {
            if limit {
                format!(
                    "Split Terminal {direction} (max {} per group)",
                    terminal_state::MAX_PER_GROUP
                )
            } else {
                format!("Split Terminal {direction} ({shortcut})")
            }
        };
        let button = |id: &'static str, icon: Icons, label: String, disabled: bool, cx: &App| {
            let foreground = cx.theme().foreground.opacity(0.9);
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .when(sidebar, |button| button.h_full().px(px(4.)))
                .when(!sidebar, |button| button.p(px(4.)))
                .text_color(foreground)
                .child(Icon::new(icon).size(px(13.)))
                .when(disabled, |button| button.opacity(0.64).cursor_not_allowed())
                .when(!disabled, |button| {
                    button.cursor_pointer().hover(move |style| style.bg(accent))
                })
                .tooltip(tooltip(label))
        };
        [
            button(
                "terminal-split",
                Icons::SquareSplitHorizontal,
                split_label("Horizontally", "\u{2318}D"),
                limit,
                cx,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.add_terminal(Placement::Split { vertical: false }, window, cx)
            })),
            button(
                "terminal-split-vertical",
                Icons::SquareSplitVertical,
                split_label("Vertically", "\u{21e7}\u{2318}D"),
                limit,
                cx,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.add_terminal(Placement::Split { vertical: true }, window, cx)
            })),
            button(
                "terminal-new",
                Icons::Plus,
                "New Terminal (\u{2318}N)".into(),
                false,
                cx,
            )
            .on_click(
                cx.listener(|this, _, window, cx| this.add_terminal(Placement::New, window, cx)),
            ),
            button(
                "terminal-close",
                Icons::Trash,
                "Close Terminal (\u{2318}W)".into(),
                false,
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.request_close(active.clone(), window, cx)
            })),
        ]
    }

    /// `TerminalSplitPanes`: the visible group's terminals side by side, or stacked.
    fn terminal_panes(
        &self,
        key: &TerminalScope,
        terminals: &Terminals,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(group) = terminals.visible() else {
            return div().into_any_element();
        };
        let border = cx.theme().border;
        let vertical = group.vertical;
        let panes = group
            .ids
            .iter()
            .enumerate()
            .filter_map(|(index, id)| {
                let view = self.terminal_views.get(&(key.clone(), id.clone()))?;
                let line = if *id == terminals.active {
                    border
                } else {
                    border.opacity(0.7)
                };
                let activate = id.clone();
                Some(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .when(index > 0 && vertical, |pane| pane.border_t_1())
                        .when(index > 0 && !vertical, |pane| pane.border_l_1())
                        .border_color(line)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.activate_terminal(&activate, window, cx)
                            }),
                        )
                        .child(view.clone()),
                )
            })
            .collect::<Vec<_>>();
        let container = if vertical { v_flex() } else { h_flex() };
        container
            .size_full()
            .overflow_hidden()
            .children(panes)
            .into_any_element()
    }

    /// `TerminalSidebarGroup` for each group.
    fn terminal_list(&self, terminals: &Terminals, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted, muted_background) =
            (theme.foreground, theme.muted_foreground, theme.muted);
        let accent = |scale: f32| foreground.opacity(0.06 * scale);
        let headers =
            terminals.groups.len() > 1 || terminals.groups.iter().any(|group| group.ids.len() > 1);
        let groups = terminals.groups.iter().map(|group| {
            let active_group = group.ids.contains(&terminals.active);
            let focus = if active_group {
                terminals.active.clone()
            } else {
                group.ids.first().cloned().unwrap_or_default()
            };
            let split = group.ids.len() > 1;
            let (title, icon) = match (split, group.vertical) {
                (false, _) => ("Single", Icons::Square),
                (true, true) => ("Stacked", Icons::SquareSplitVertical),
                (true, false) => ("Side by side", Icons::SquareSplitHorizontal),
            };
            let header = div()
                .id(SharedString::from(format!("terminal-group-{}", group.id)))
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(22.))
                .w_full()
                .px(px(6.))
                .rounded(px(4.))
                .text_size(px(11.))
                .cursor_pointer()
                .when(active_group, |header| {
                    header.bg(accent(0.5)).text_color(foreground)
                })
                .when(!active_group, |header| {
                    header
                        .text_color(muted)
                        .hover(move |style| style.bg(accent(0.4)).text_color(foreground))
                })
                .child(Icon::new(icon).size(px(12.)).flex_shrink_0())
                .child(div().flex_1().min_w_0().truncate().child(title))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(muted.opacity(0.7))
                        .child(group.ids.len().to_string()),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.activate_terminal(&focus, window, cx)
                }));
            let rows = group.ids.iter().map(|id| {
                let active = *id == terminals.active;
                let label = terminal_state::label(id);
                let close_label = if active {
                    format!("Close {label} (\u{2318}W)")
                } else {
                    format!("Close {label}")
                };
                let hover_group = SharedString::from(format!("terminal-tab-{id}"));
                let (close_id, select_id, close_target, select_target) =
                    (id.clone(), id.clone(), id.clone(), id.clone());
                h_flex()
                    .id(SharedString::from(format!("terminal-row-{id}")))
                    .group(hover_group.clone())
                    .h(px(24.))
                    .w_full()
                    .items_center()
                    .gap(px(2.))
                    .rounded(px(6.))
                    .pr(px(8.))
                    .pl(px(6.))
                    .text_xs()
                    .when(active, |row| row.bg(accent(1.)).text_color(foreground))
                    .when(!active, |row| {
                        row.text_color(muted)
                            .hover(move |style| style.bg(accent(0.6)).text_color(foreground))
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("terminal-close-{close_id}")))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(16.))
                            .rounded(px(2.))
                            .cursor_pointer()
                            .hover(move |style| style.bg(muted_background))
                            .tooltip(tooltip(close_label))
                            .child(
                                div()
                                    .flex()
                                    .group_hover(hover_group.clone(), |style| style.hidden())
                                    .child(Icon::new(Icons::SquareTerminal).size(px(12.))),
                            )
                            .child(
                                div()
                                    .hidden()
                                    .group_hover(hover_group, |style| style.flex())
                                    .child(Icon::new(Icons::X).size(px(12.))),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.request_close(close_target.clone(), window, cx)
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("terminal-select-{select_id}")))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_terminal(&select_target, window, cx)
                            })),
                    )
            });
            v_flex()
                .pb(px(2.))
                .when(headers, |group| group.child(header))
                .child(v_flex().gap(px(2.)).children(rows))
        });
        v_flex()
            .id("terminal-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(4.))
            .py(px(4.))
            .children(groups)
    }

    fn main_content(&self, viewport_height: f32, cx: &mut Context<Self>) -> AnyElement {
        if let Some(linked) = &self.linked_thread {
            return self.linked_thread_content(linked, cx);
        }
        let Some(shell) = self.shell() else {
            return centered(cx)
                .text_xl()
                .child(self.status.to_string())
                .into_any_element();
        };
        let active = active_project(self.selected_project.as_deref(), shell);
        let scratch = active.is_some_and(|entry| entry.scratch);
        let project = active.map_or_else(|| "your project".to_owned(), |entry| entry.title.clone());
        if self.selected_thread.is_some() {
            // The web's `persistComposerContextStrip` defaults off, so open threads show no strip,
            // and the composer floats over the transcript, which scrolls beneath it.
            let measured = self.composer_height.clone();
            let composer = if self.selected_thread_accepts_messages() {
                self.composer_box(cx).into_any_element()
            } else {
                self.provider_subagent_bar(cx).into_any_element()
            };
            return v_flex()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.transcript_view(viewport_height, cx))
                .child(
                    v_flex()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .items_center()
                        .pl(px(details::TRANSCRIPT_ROW_PADDING + self.main_chat_insets.0))
                        .pr(px(details::TRANSCRIPT_ROW_PADDING + self.main_chat_insets.1))
                        .pb_4()
                        .child(
                            canvas(
                                move |rect, window, _| {
                                    let height = f32::from(rect.size.height);
                                    if measured.replace(height) != height {
                                        window.refresh();
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(composer),
                )
                .into_any_element();
        }
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                centered(cx)
                    .gap_6()
                    .child(self.hero(
                        &project,
                        scratch,
                        selected_id(self, active).map(str::to_owned),
                        projects::with_remote_members(&shell.project_entries, &self.environments),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .w_full()
                            .when_some(self.chat_width.lane_max(), |this, max| this.max_w(px(max)))
                            .child(self.composer_box(cx))
                            .children(active.and_then(|entry| self.context_strip(entry, cx))),
                    ),
            )
            .into_any_element()
    }

    /// The open thread's rows, or why there are none yet.
    fn transcript_view(&self, viewport_height: f32, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: String| {
            centered(cx)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(text)
                .into_any_element()
        };
        match self.transcript.as_ref().map(|t| &t.result) {
            None => note("Loading...".to_owned()),
            Some(Err(message)) => note(format!("Could not load this thread: {message}")),
            Some(Ok(entries)) if entries.is_empty() => note("No messages yet".to_owned()),
            Some(Ok(entries)) => {
                let reserve = self.composer_height.get();
                if self.reserved_composer_height.replace(reserve) != reserve {
                    let last = entries.len() - 1;
                    self.transcript_list.remeasure_items(last..last + 1);
                }
                self.transcript_list_view(viewport_height, cx)
            }
        }
    }

    fn transcript_list_view(&self, viewport_height: f32, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                list(
                    self.transcript_list.clone(),
                    cx.processor(|this, ix, window, cx| this.transcript_item(ix, window, cx)),
                )
                .size_full(),
            )
            .children(self.transcript_minimap(viewport_height, cx))
            .into_any_element()
    }

    fn linked_thread_content(&self, linked: &LinkedThread, cx: &mut Context<Self>) -> AnyElement {
        let environment = self
            .environments
            .iter()
            .find(|candidate| candidate.id == linked.environment);
        let label = environment.map_or_else(
            || linked.environment.clone(),
            |environment| environment.label.clone(),
        );
        let title = self.linked_thread_title(linked);
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().list_hover;
        let header = h_flex()
            .h(px(40.))
            .px_3()
            .gap_2()
            .items_center()
            .ml(px(self.main_chat_insets.0))
            .mr(px(self.main_chat_insets.1))
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .id("linked-thread-close")
                    .debug_selector(|| "linked-thread-close".to_owned())
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.))
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .tooltip(tooltip("Close linked thread"))
                    .child(Icon::new(Icons::X).size(px(14.)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_linked_thread(cx);
                        cx.notify();
                    })),
            )
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .child(div().text_xs().text_color(muted).child(label));
        v_flex()
            .size_full()
            .child(header)
            .child(self.linked_transcript_view(cx))
            .children(self.linked_subagent_bar(linked, cx).map(|bar| {
                div()
                    .pl(px(self.main_chat_insets.0))
                    .pr(px(self.main_chat_insets.1))
                    .child(bar)
            }))
            .into_any_element()
    }

    /// The right panel's linked thread. It is read-only and shares the owning environment's
    /// connection with the main linked view.
    fn linked_panel_content(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(linked) = self.panel_linked_thread.as_ref() else {
            return div().into_any_element();
        };
        let environment = self
            .environments
            .iter()
            .find(|candidate| candidate.id == linked.environment);
        let label = environment.map_or_else(
            || linked.environment.clone(),
            |environment| environment.label.clone(),
        );
        let title = self.linked_thread_title(linked);
        let environment_id = linked.environment.clone();
        let thread_id = linked.thread_id.clone();
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().list_hover;
        let header = h_flex()
            .h(px(40.))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .id("linked-panel-thread-close")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.))
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .tooltip(tooltip("Close linked thread"))
                    .child(Icon::new(Icons::X).size(px(14.)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_panel_linked_thread();
                        cx.notify();
                    })),
            )
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .child(div().text_xs().text_color(muted).child(label))
            .child(div().flex_1())
            .child(
                header_icon_button(
                    "linked-panel-open-in-main",
                    Icons::ExternalLink,
                    "Open in main view".into(),
                    true,
                    cx,
                )
                .debug_selector(|| "linked-panel-open-in-main".to_owned())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_thread_target_with_intent(
                        &environment_id,
                        &thread_id,
                        crate::settings::SideThreadOpenIntent::Main,
                        window,
                        cx,
                    );
                })),
            );
        v_flex()
            .size_full()
            .child(header)
            .child(self.linked_panel_transcript_view(cx))
            .children(self.linked_subagent_bar(linked, cx))
            .into_any_element()
    }

    fn linked_subagent_bar(
        &self,
        linked: &LinkedThread,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.environments
            .iter()
            .find(|environment| environment.id == linked.environment)
            .and_then(|environment| environment.side_threads.get(&linked.thread_id))
            .is_some_and(|kind| !kind.accepts_messages())
            .then(|| self.provider_subagent_bar(cx).into_any_element())
    }

    fn linked_panel_transcript_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: String| {
            centered(cx)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(text)
                .into_any_element()
        };
        let Some(linked) = self.panel_linked_thread.as_ref() else {
            return note("Loading...".to_owned());
        };
        match linked.transcript.as_ref() {
            None => note("Loading...".to_owned()),
            Some(Err(message)) => note(format!("Could not load this thread: {message}")),
            Some(Ok(entries)) if entries.is_empty() => note("No messages yet".to_owned()),
            Some(Ok(_)) => self.linked_panel_transcript_list_view(cx),
        }
    }

    fn linked_panel_transcript_list_view(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                list(
                    self.panel_linked_transcript_list.clone(),
                    cx.processor(|this, ix, window, cx| {
                        this.linked_panel_transcript_item(ix, window, cx)
                    }),
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn linked_transcript_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: String| {
            centered(cx)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(text)
                .into_any_element()
        };
        let Some(linked) = self.linked_thread.as_ref() else {
            return note("Loading...".to_owned());
        };
        match linked.transcript.as_ref() {
            None => note("Loading...".to_owned()),
            Some(Err(message)) => note(format!("Could not load this thread: {message}")),
            Some(Ok(entries)) if entries.is_empty() => note("No messages yet".to_owned()),
            Some(Ok(_)) => self.linked_transcript_list_view(cx),
        }
    }

    fn linked_transcript_list_view(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                list(
                    self.linked_transcript_list.clone(),
                    cx.processor(|this, ix, window, cx| {
                        this.linked_transcript_item(ix, window, cx)
                    }),
                )
                .size_full(),
            )
            .into_any_element()
    }

    /// The rows on screen, from the list's last layout.
    fn visible_rows(&self) -> Option<(usize, usize)> {
        let viewport = self.transcript_list.viewport_bounds();
        if viewport.size.height <= px(0.) {
            return None;
        }
        let start = self.transcript_list.logical_scroll_top().item_ix;
        let mut end = start;
        for ix in start..self.transcript_list.item_count() {
            match self.transcript_list.bounds_for_item(ix) {
                Some(bounds) if bounds.top() < viewport.bottom() => end = ix,
                _ => break,
            }
        }
        Some((start, end))
    }

    /// The web's `TimelineMinimap`: a tick per user turn at the left edge, brighter while the turn
    /// is on screen, with a card of the turn on hover and a click that scrolls to it.
    fn transcript_minimap(
        &self,
        viewport_height: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let items = &self.minimap_items;
        let count = items.len();
        let viewport = self.transcript_list.viewport_bounds();
        let (width, height) = (
            f32::from(viewport.size.width) - self.main_chat_insets.0 - self.main_chat_insets.1,
            f32::from(viewport.size.height),
        );
        let hit_width = minimap::hit_strip_width(width);
        if count < minimap::MIN_ITEMS || hit_width <= 0. || height <= 0. {
            return None;
        }
        let theme = cx.theme();
        let (foreground, muted, border, popover) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.popover,
        );
        let rail_height = minimap::rail_height(count, viewport_height);
        let rail_top = (height - rail_height) / 2.;
        let window_top = f32::from(viewport.top()) + rail_top;
        let hover = self
            .minimap_hover
            .as_ref()
            .filter(|(index, _)| *index < count);
        let hover_index = hover.map(|(index, _)| *index);
        let visible = self.visible_rows();
        let persistent = minimap::has_persistent_gutter(width);
        let strips = items.iter().enumerate().map(|(index, item)| {
            let distance = hover_index.map(|active| index.abs_diff(active));
            let top = minimap::top_percent(index, count) / 100. * rail_height;
            div()
                .absolute()
                .left_0()
                .top(px(top - 1.))
                .h(px(2.))
                .w(px(24. * minimap::strip_scale(distance)))
                .rounded_full()
                .bg(muted.opacity(if distance == Some(0) { 0.6 } else { 0.25 }))
                .when(minimap::in_view(item.row, visible), |strip| {
                    strip.child(
                        div()
                            .size_full()
                            .rounded_full()
                            .bg(foreground.opacity(0.55)),
                    )
                })
        });
        let card = hover.map(|(index, preview)| {
            let top = minimap::top_percent(*index, count) / 100. * rail_height;
            // The web shifts the card by a share of its own height, which GPUI cannot do before
            // layout, so the card sits in a zero-height row that is centered, or pinned, on the tick.
            let shift = minimap::card_shift(*index, count);
            div()
                .absolute()
                .left(px(32.))
                .top(px(top))
                .w(px(320.))
                .h_0()
                .flex()
                .flex_col()
                .justify_center()
                .when(shift == 0., |row| row.justify_start())
                .when(shift == -1., |row| row.justify_end())
                .child(
                    div()
                        .id("minimap-card")
                        .flex_shrink_0()
                        .p_3()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(border)
                        .bg(popover)
                        .shadow_xl()
                        .on_mouse_move(|_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .line_height(px(20.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(
                                    preview
                                        .user
                                        .clone()
                                        .unwrap_or_else(|| "User message".to_owned()),
                                ),
                        )
                        .children(preview.assistant.clone().map(|text| {
                            div()
                                .mt_1()
                                .line_clamp(3)
                                .text_sm()
                                .line_height(px(20.))
                                .text_color(muted)
                                .child(text)
                        })),
                )
        });
        Some(
            div()
                .id("transcript-minimap")
                .absolute()
                .left(px(minimap::HIT_STRIP_LEFT_PX + self.main_chat_insets.0))
                .top(px(rail_top))
                .h(px(rail_height))
                .w(px(if hover.is_some() { 352. } else { hit_width }))
                .cursor_pointer()
                .when(!persistent && hover.is_none(), |rail| rail.opacity(0.))
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                    let y = f32::from(event.position.y);
                    let index = minimap::index_from_pointer(
                        this.minimap_items.len(),
                        window_top,
                        rail_height,
                        y,
                    );
                    if index == this.minimap_hover.as_ref().map(|(index, _)| *index) {
                        return;
                    }
                    this.minimap_hover = index.and_then(|index| {
                        let item = this.minimap_items.get(index)?;
                        Some((index, minimap::preview(item)))
                    });
                    cx.notify();
                }))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if !hovered && this.minimap_hover.take().is_some() {
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    let row = this
                        .minimap_hover
                        .as_ref()
                        .and_then(|(index, _)| this.minimap_items.get(*index).map(|item| item.row));
                    if let Some(item_ix) = row {
                        this.transcript_list.scroll_to(ListOffset {
                            item_ix,
                            offset_in_item: px(0.),
                        });
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(12.))
                        .h_full()
                        .w(px(1.))
                        .bg(border.opacity(0.15)),
                )
                .children(strips)
                .children(card)
                .into_any_element(),
        )
    }

    /// One row in the web's chat content column: the user's words in a bubble on the right, the
    /// assistant's plain, tool work as a muted line.
    fn transcript_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entries) = self
            .transcript
            .as_ref()
            .and_then(|t| t.result.as_ref().ok())
        else {
            return div().into_any_element();
        };
        let Some(entry) = entries.get(ix).cloned() else {
            return div().into_any_element();
        };
        self.transcript_entry_row(
            &entry,
            ix + 1 == entries.len(),
            TranscriptSurface::Attached,
            self.main_chat_insets,
            window,
            cx,
        )
    }

    fn linked_transcript_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entries) = self
            .linked_thread
            .as_ref()
            .and_then(|linked| linked.transcript.as_ref())
            .and_then(|result| result.as_ref().ok())
        else {
            return div().into_any_element();
        };
        let Some(entry) = entries.get(ix).cloned() else {
            return div().into_any_element();
        };
        self.transcript_entry_row(
            &entry,
            ix + 1 == entries.len(),
            TranscriptSurface::Linked,
            self.main_chat_insets,
            window,
            cx,
        )
    }

    fn linked_panel_transcript_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entries) = self
            .panel_linked_thread
            .as_ref()
            .and_then(|linked| linked.transcript.as_ref())
            .and_then(|result| result.as_ref().ok())
        else {
            return div().into_any_element();
        };
        let Some(entry) = entries.get(ix).cloned() else {
            return div().into_any_element();
        };
        self.transcript_entry_row(
            &entry,
            ix + 1 == entries.len(),
            TranscriptSurface::SidePanel,
            (0., 0.),
            window,
            cx,
        )
    }

    fn transcript_entry_row(
        &mut self,
        entry: &Entry,
        last: bool,
        surface: TranscriptSurface,
        chat_insets: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let text: gpui::SharedString = entry.text.to_string().into();
        let body = match &entry.kind {
            Kind::User => h_flex().justify_end().child(
                div()
                    .max_w(px(560.))
                    .px_3()
                    .py_2()
                    .rounded(px(16.))
                    .bg(crate::theme_runtime::color(
                        cx,
                        "messageSurface",
                        theme.secondary,
                    ))
                    .text_color(crate::theme_runtime::color(
                        cx,
                        "messageForeground",
                        theme.foreground,
                    ))
                    .text_sm()
                    .child(text),
            ),
            Kind::Assistant => h_flex().child(div().min_w_0().text_sm().child(text)),
            Kind::Work => h_flex().child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(text),
            ),
            Kind::HtmlRender(reference) => {
                h_flex().child(self.html_source_row(entry, reference, surface, window, cx))
            }
        };
        let html = matches!(&entry.kind, Kind::HtmlRender(_));
        let (left, right) = if html { (0., 0.) } else { chat_insets };
        h_flex()
            .w_full()
            .justify_center()
            .pl(px(details::TRANSCRIPT_ROW_PADDING + left))
            .pr(px(details::TRANSCRIPT_ROW_PADDING + right))
            .py_2()
            .when(last, |row| {
                row.pb(px(8.
                    + if matches!(surface, TranscriptSurface::Attached) {
                        self.reserved_composer_height.get()
                    } else {
                        0.
                    }))
            })
            .child({
                let lane = div().w_full().child(body);
                if html {
                    let selector = format!("timeline-html-preview-{}", entry.id);
                    let lane = lane.debug_selector(move || selector.clone());
                    match self.html_preview_width.lane_max(self.chat_width) {
                        Some(max) => lane.max_w(px(max)),
                        None => lane,
                    }
                } else {
                    match self.chat_width.lane_max() {
                        Some(max) => lane.max_w(px(max)),
                        None => lane,
                    }
                }
            })
            .into_any_element()
    }

    fn breadcrumb(
        &self,
        active: Option<&ProjectEntry>,
        title: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted) = (theme.foreground, theme.muted_foreground);
        let project = active.map(|entry| {
            let icon = project_icon(&entry.icon, 14., cx);
            h_flex()
                .gap_3()
                .child(
                    h_flex()
                        .id("breadcrumb-project")
                        .gap(px(6.))
                        .min_w_0()
                        .text_color(muted)
                        .cursor_pointer()
                        .hover(move |style| style.text_color(foreground))
                        .tooltip(tooltip(format!(
                            "New thread in {}",
                            project_label(Some(entry))
                        )))
                        .on_click(cx.listener({
                            let id = entry.id.clone();
                            move |this, _, _, cx| this.select_project(id.clone(), cx)
                        }))
                        .child(icon)
                        .child(
                            div()
                                .max_w(px(160.))
                                .truncate()
                                .child(project_label(Some(entry))),
                        ),
                )
                .child(div().flex_shrink_0().text_color(muted).child("/"))
        });
        h_flex()
            .gap_3()
            .items_center()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .children(project)
            .child(
                div()
                    .text_color(foreground)
                    .truncate()
                    .child(title.to_owned()),
            )
    }

    fn hero(
        &self,
        project: &str,
        scratch: bool,
        active_id: Option<String>,
        entries: Vec<ProjectEntry>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        let link_view = view.clone();
        let foreground = cx.theme().foreground;
        let (actions, can_pin) = (self.actions.clone(), self.can_pin());
        let scratch_id = self
            .shell()
            .and_then(|shell| scratch_entry(&shell.project_entries))
            .map(|entry| entry.id.clone());
        let order = self.picker_order.clone();
        let search = self.project_search.clone();
        let trigger_bounds = self.picker_trigger.clone();
        let picker = Popover::new("project-picker")
            .anchor(Anchor::TopCenter)
            .open(self.picker_open)
            .track_focus(&search.focus_handle(cx))
            .p_0()
            .on_open_change({
                let (view, search) = (view.clone(), search.clone());
                move |open, window, cx| {
                    search.update(cx, |state, cx| state.set_value("", window, cx));
                    view.update(cx, |this, cx| {
                        this.picker_open = *open;
                        this.picker_order = open.then(|| this.picker_ids()).flatten();
                        cx.notify();
                    });
                }
            })
            .trigger(ProjectTrigger::new(
                project,
                scratch,
                trigger_bounds.clone(),
            ))
            .content(move |_, window, cx| {
                let query = search.read(cx).value();
                let searching = search.focus_handle(cx).is_focused(window);
                // Shrinking keeps the positioner from flipping the popup over the headline.
                let below = window.viewport_size().height - trigger_bounds.get().bottom();
                let list_height =
                    (below - px(PICKER_GAP)).min(px(PICKER_MAX_HEIGHT)) - px(PICKER_SEARCH_HEIGHT);
                let mut listed = projects::picker_entries(&entries, active_id.as_deref(), &query);
                if let Some(order) = &order {
                    listed = projects::order_while_open(listed, order);
                }
                let theme = cx.theme();
                let muted = theme.muted_foreground;
                let (hover, selected) = (theme.list_hover, theme.list_active);
                let (border, ring) = (theme.border, theme.ring);
                let rows = listed.iter().enumerate().map(|(index, entry)| {
                    let (view, id) = (view.clone(), entry.target(active_id.as_deref()).to_owned());
                    let (actions, pin_ids) = (actions.clone(), entry.member_ids.clone());
                    let pinned = entry.pinned;
                    let active = active_id.as_deref().is_some_and(|id| entry.contains(id));
                    h_flex()
                        .id(("project", index))
                        .group(PICKER_ROW_GROUP)
                        .gap_2()
                        .px_2()
                        .py_1p5()
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .when(active, |row| row.bg(selected))
                        .hover(move |style| style.bg(hover))
                        .child(project_icon(&entry.icon, 20., cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .truncate()
                                .child(entry.title.clone()),
                        )
                        .when(can_pin, |row| {
                            row.child(pin_button(index, entry, actions, pin_ids))
                        })
                        .when(!can_pin && pinned, |row| {
                            row.child(
                                Icon::new(gpui_kit_assets::IconName::Pin)
                                    .small()
                                    .text_color(muted),
                            )
                        })
                        .children(environment_badge(index, entry, muted))
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.select_project(id.clone(), cx);
                            });
                        })
                });
                // The web's `ComboboxPopup` (`w-72`, at most 23rem tall) and `ComboboxSearchInput`.
                v_flex()
                    .w(px(288.))
                    .rounded_lg()
                    .overflow_hidden()
                    .child(
                        div().px_3().pt(px(10.)).child(
                            h_flex()
                                .pb(px(6.))
                                .border_b_1()
                                .border_color(if searching { ring } else { border.opacity(0.7) })
                                .child(
                                    Input::new(&search)
                                        .appearance(false)
                                        .h(px(26.))
                                        .px_0()
                                        .prefix(
                                            Icon::new(IconName::Search)
                                                .size_4()
                                                .text_color(muted.opacity(0.55)),
                                        ),
                                ),
                        ),
                    )
                    .child(
                        v_flex()
                            .id("project-list")
                            .max_h(list_height.max(px(0.)))
                            .overflow_y_scroll()
                            .p_1()
                            .children(rows)
                            .when(listed.is_empty(), |list| {
                                list.child(
                                    div()
                                        .p_2()
                                        .text_sm()
                                        .text_color(muted)
                                        .child("No matching projects."),
                                )
                            }),
                    )
            });
        let (heading, below) = if scratch {
            let heading = h_flex()
                .items_center()
                .text_3xl()
                .text_color(foreground)
                .child(key_or_text("c5b11890aa7f406f", HEADLINE_SCRATCH))
                .into_any_element();
            (heading, picker.into_any_element())
        } else {
            let (before, after) = draft_heading_parts();
            let heading = h_flex()
                .items_center()
                .text_2xl()
                .child(before)
                .child(picker)
                .child(after)
                .into_any_element();
            let link = div()
                .id("start-without-project")
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().muted_foreground)
                .cursor_pointer()
                .hover(|style| style.underline().text_color(foreground))
                .tooltip(tooltip(Kbd::format(
                    &Keystroke::parse("alt-cmd-n").expect("valid keystroke"),
                )))
                .on_click(move |_, _, cx| {
                    let Some(id) = scratch_id.clone() else { return };
                    link_view.update(cx, |this, cx| {
                        this.select_project(id, cx);
                    });
                })
                .child(key_or_text(
                    "1bbfd30a652f7e0f",
                    "or start without a project",
                ))
                .into_any_element();
            (heading, link)
        };
        v_flex().items_center().child(heading).child(
            h_flex()
                .mt_2()
                .h_6()
                .items_center()
                .justify_center()
                .text_sm()
                .child(below),
        )
    }

    /// The web's `ComposerSurface.ContextStrip` under the composer. The no-project draft keeps only the run-on and permissions controls.
    fn context_strip(
        &self,
        project: &ProjectEntry,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let Status::Connected { label, machine, .. } = &self.status else {
            return None;
        };
        let defaults = self.providers.as_ref().map_or_else(
            || Defaults::resolve(None, None, None),
            |c| c.defaults(Some(&project.id)),
        );
        let environment = strip::environment_label(label);
        let (draft, previous) = self.workspace_draft(project);
        let workspace = draft.mode;
        let current = self.branches.get(&project.root).and_then(Option::as_ref);
        let is_repo = current.is_some();
        let shown = strip::shown_branch(workspace, current, self.draft_bases.get(&project.id));
        let branch_label = shown.map(|branch| branch.label(workspace, defaults.start_from_origin));
        if !project.scratch {
            self.branch_picker
                .update(cx, |picker, _| picker.sync(&project.root, workspace));
        }
        // A reused worktree fixes the ref, so the control names its branch and does not open.
        let branch = if !is_repo {
            None
        } else if let Some(label) = draft.branch_label() {
            let label = if label == "Select ref" {
                tr("Select ref")
            } else {
                label
            };
            Some(
                strip_control("branch", Icons::GitBranch, label.clone(), label, false, cx)
                    .into_any_element(),
            )
        } else {
            branch_label.map(|label| self.branch_popover(label, cx))
        };
        let workspace_control = is_repo.then(|| {
            workspace_menu::popover(
                workspace_menu::Menu {
                    view: cx.entity(),
                    draft,
                    previous,
                    highlight: self.workspace_highlight,
                },
                self.workspace_open,
                WORKSPACE_SHORTCUT,
            )
        });
        let add_targets = self.add_targets(project);
        // `useLogicalProjectEnvironments` with `scratchDraft`: every connected environment that
        // has its own scratch project, instead of those that share the project.
        let others = if project.scratch {
            self.scratch_environments()
        } else {
            project.remote.clone()
        };
        let host_control = if run_on_menu::is_select(&others, !add_targets.is_empty()) {
            run_on_menu::popover(
                run_on_menu::Menu {
                    view: cx.entity(),
                    current: run_on_menu::Env {
                        label: environment.clone(),
                        machine: *machine,
                    },
                    others,
                    can_add: !add_targets.is_empty(),
                    highlight: self.host_highlight,
                },
                self.host_open,
                HOST_SHORTCUT,
            )
        } else {
            // One environment is the only one a draft can run on: the web's locked label.
            composer_menu::locked("host", machine_icon(*machine), environment.clone(), cx)
                .into_any_element()
        };
        let runtime_mode = self.runtime_mode.unwrap_or(defaults.runtime_mode);
        Some(
            h_flex()
                .w_full()
                .items_center()
                .gap_1()
                .px_2()
                .pt_2()
                .child(host_control)
                .children(is_repo.then(|| strip_separator(cx)))
                .children(workspace_control)
                .child(div().flex_1())
                .children(branch)
                .child(permissions_popover(
                    &self.permissions,
                    // One flag serves both triggers: the model picker's footer owns it while open.
                    self.permissions_open && !self.model_open,
                    runtime_mode,
                    PermissionsTrigger {
                        mode: runtime_mode,
                        open: false,
                    },
                    cx,
                )),
        )
    }

    /// The workspace mode of a project's draft, its worktree, and the worktree Previous worktree
    /// would reuse (`resolvePreviousWorktreeSeed` over the project's threads).
    fn workspace_draft(&self, project: &ProjectEntry) -> (Draft, Option<workspace::Seed>) {
        let defaults = self.providers.as_ref().map_or_else(
            || Defaults::resolve(None, None, None),
            |catalog| catalog.defaults(Some(&project.id)),
        );
        let draft = Draft {
            mode: self
                .env_modes
                .get(&project.id)
                .copied()
                .unwrap_or(defaults.env_mode),
            worktree: self.draft_worktrees.get(&project.id).cloned(),
        };
        let current = draft
            .worktree
            .as_ref()
            .map(|seed| seed.worktree_path.as_str());
        let previous = self.shell().and_then(|shell| {
            workspace::previous_seed(
                shell
                    .rows
                    .iter()
                    .filter(|row| row.project_id == project.id)
                    .map(|row| workspace::Thread {
                        branch: row.branch.as_deref(),
                        worktree_path: row.worktree_path.as_deref(),
                        updated_at_ms: row.updated_at_ms,
                    }),
                current,
            )
        });
        (draft, previous)
    }

    /// Whether the composer shows the workspace control: a project, and a repository.
    fn workspace_project(&self) -> Option<&ProjectEntry> {
        let project = self.draft_project().filter(|entry| !entry.scratch)?;
        self.branches
            .get(&project.root)
            .and_then(Option::as_ref)
            .map(|_| project)
    }

    /// Opens or closes the menu; opening lights the selected row and takes over the arrow keys.
    pub(crate) fn set_workspace_open(
        &mut self,
        open: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace_open = open;
        self.workspace_keys = None;
        if open {
            let lit = self.workspace_project().map(|project| {
                let (draft, previous) = self.workspace_draft(project);
                Draft::rows(previous.is_some())
                    .iter()
                    .position(|row| *row == draft.selected())
                    .unwrap_or(0)
            });
            self.workspace_highlight = lit.unwrap_or(0);
            let view = cx.weak_entity();
            self.workspace_keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
                let handled = view
                    .update(cx, |this, cx| {
                        this.workspace_key(&event.keystroke, window, cx)
                    })
                    .unwrap_or(false);
                if handled {
                    cx.stop_propagation();
                }
            }));
        }
        cx.notify();
    }

    pub(crate) fn set_host_open(&mut self, open: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.host_open = open;
        self.host_highlight = 0;
        cx.notify();
    }

    /// The other saved environments a no-project draft lists under "Run on".
    fn scratch_environments(&self) -> Vec<projects::RemoteMember> {
        let mut others: Vec<_> = self
            .environments
            .iter()
            .filter(|environment| {
                environment.connected && environment.projects.iter().any(|entry| entry.scratch)
            })
            .map(|environment| projects::RemoteMember {
                label: environment.label.clone(),
                machine: environment.machine,
            })
            .collect();
        others.sort_by_key(|member| member.label.to_lowercase());
        others
    }

    /// `useAddProjectTargets`: connected machines without the project that can be reached from
    /// here, for a project that has a git remote.
    fn add_targets(&self, project: &ProjectEntry) -> Vec<add_to_machine::Target> {
        if project.repository.is_none() {
            return Vec::new();
        }
        let mut targets: Vec<_> = self
            .environments
            .iter()
            .filter(|environment| {
                environment.connected
                    && crate::environments::sender(&environment.id).is_some()
                    && !environment.projects.iter().any(|other| {
                        project.logical_key.is_some() && other.logical_key == project.logical_key
                    })
            })
            .map(|environment| add_to_machine::Target {
                id: environment.id.clone(),
                label: environment.label.clone(),
                machine: environment.machine,
            })
            .collect();
        targets.sort_by_key(|target| target.label.to_lowercase());
        targets
    }

    /// "Add to another machine": closes the menu and opens the clone dialog.
    pub(crate) fn open_add_to_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_host_open(false, window, cx);
        let Status::Connected { label, machine, .. } = &self.status else {
            return;
        };
        let Some(project) = self.draft_project().filter(|entry| !entry.scratch) else {
            return;
        };
        let Some(repository) = project.repository.clone() else {
            return;
        };
        let targets = self.add_targets(project);
        let request = add_to_machine::Request {
            title: project.title.clone(),
            root: project.root.clone(),
            repository,
            source_label: strip::environment_label(label),
            source_machine: *machine,
            targets,
        };
        self.add_to_machine
            .update(cx, |dialog, cx| dialog.open(request, window, cx));
    }

    pub(crate) fn highlight_host(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.host_highlight != index {
            self.host_highlight = index;
            cx.notify();
        }
    }

    pub(crate) fn highlight_workspace(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.workspace_highlight != index {
            self.workspace_highlight = index;
            cx.notify();
        }
    }

    /// Applies a row to the draft (`onEnvModeChange`, `onUsePreviousWorktree`) and returns focus
    /// to the composer, as the web does (`scheduleComposerFocus`).
    pub(crate) fn pick_workspace(
        &mut self,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace_open = false;
        self.workspace_keys = None;
        let Some(project) = self.workspace_project() else {
            return cx.notify();
        };
        let id = project.id.clone();
        let (draft, previous) = self.workspace_draft(project);
        let next = draft.choose(choice, previous.as_ref());
        self.env_modes.insert(id.clone(), next.mode);
        match next.worktree {
            Some(seed) => {
                self.draft_worktrees.insert(id, seed);
            }
            None => {
                self.draft_worktrees.remove(&id);
            }
        }
        window.focus(&self.composer.focus_handle(cx), cx);
        cx.notify();
    }

    /// The menu's keyboard, which the select gives the web: arrows and Home and End move the lit
    /// row, Enter and Space choose it, Escape closes. Returns whether the key was taken.
    fn workspace_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = keystroke.modifiers;
        if !self.workspace_open
            || modifiers.platform
            || modifiers.control
            || modifiers.alt
            || modifiers.shift
        {
            return false;
        }
        let Some(project) = self.workspace_project() else {
            return false;
        };
        let count = Draft::rows(self.workspace_draft(project).1.is_some()).len();
        match keystroke.key.as_str() {
            "down" => {
                self.workspace_highlight = model_picker::step(self.workspace_highlight, count, 1);
            }
            "up" => {
                self.workspace_highlight = model_picker::step(self.workspace_highlight, count, -1);
            }
            "home" => self.workspace_highlight = 0,
            "end" => self.workspace_highlight = count.saturating_sub(1),
            "enter" | "space" => {
                let (draft, previous) = self.workspace_draft(project);
                let rows = Draft::rows(previous.is_some());
                let choice = rows.get(self.workspace_highlight).copied();
                let _ = draft;
                match choice {
                    Some(choice) => self.pick_workspace(choice, window, cx),
                    None => return false,
                }
            }
            "escape" => self.set_workspace_open(false, window, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// `composer.workspace`: opens the menu when the control is on screen.
    fn open_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace_project().is_some() {
            self.set_workspace_open(true, window, cx);
        }
    }

    /// `composer.previousWorktree` (`usePreviousWorktree`): reuses the previous worktree without
    /// opening the menu, when one is offered.
    fn use_previous_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offered = self
            .workspace_project()
            .is_some_and(|project| self.workspace_draft(project).1.is_some());
        if offered {
            self.pick_workspace(Choice::Previous, window, cx);
        }
    }

    /// The web's `BranchToolbarBranchSelector` in the composer strip.
    fn branch_popover(&self, label: String, cx: &mut Context<Self>) -> AnyElement {
        let picker = self.branch_picker.clone();
        let menu = picker.read(cx).menu(&picker);
        Popover::new("branch")
            .anchor(Anchor::BottomRight)
            .open(picker.read(cx).is_open())
            .p_0()
            .on_open_change({
                let picker = picker.clone();
                move |open, window, cx| {
                    picker.update(cx, |picker, cx| picker.set_open(*open, window, cx));
                }
            })
            .trigger(StripTrigger {
                id: "branch",
                icon: Icons::GitBranch,
                tip: label.clone(),
                label,
                shrink: true,
                open: false,
            })
            .content(move |_, window, cx| menu.render(window, cx))
            .into_any_element()
    }

    fn on_branch_event(&mut self, event: &branch_picker::Event, cx: &mut Context<Self>) {
        match event {
            branch_picker::Event::Base(branch) => {
                if let Some(id) = self.draft_project().map(|entry| entry.id.clone()) {
                    self.draft_bases.insert(id, branch.clone());
                }
            }
            branch_picker::Event::Switched => {
                if let Some(root) = self.draft_project().map(|entry| entry.root.clone()) {
                    self.branches_requested.remove(&root);
                    self.request_branch();
                }
            }
            branch_picker::Event::Failed { title, message } => {
                let toast = Toast::new(*title)
                    .kind(ToastKind::Error)
                    .description(message.clone());
                self.toasts.update(cx, |toasts, cx| {
                    toasts.add(toast, cx);
                });
            }
        }
        cx.notify();
    }

    /// The project the composer's draft belongs to.
    fn draft_project(&self) -> Option<&ProjectEntry> {
        active_project(self.selected_project.as_deref(), self.shell()?)
    }

    /// The model picked for the composer in view, when it still resolves.
    fn model_pick(&self, key: Option<&str>) -> Option<&Pick> {
        self.model_picks.get(key?)
    }

    pub(crate) fn pick_model(&mut self, instance_id: &str, slug: &str, cx: &mut Context<Self>) {
        let project = self.selected_project.clone().filter(|id| !id.is_empty());
        self.model_ui.origin = Some(if self.model_ui.tab == Some(model_picker::Tab::Favorites) {
            model_picker::Origin::Favorites
        } else {
            model_picker::Origin::Instance
        });
        self.model_open = false;
        let key = self.details_key();
        let kept = key
            .as_deref()
            .and_then(|key| self.model_pick(Some(key)))
            .is_some_and(|pick| pick.instance_id == instance_id && pick.model == slug);
        if kept {
            return cx.notify();
        }
        let picked = self
            .providers
            .as_ref()
            .and_then(|catalog| catalog.pick(project.as_deref(), instance_id, slug));
        match (picked, key) {
            (Some(pick), Some(key)) => {
                self.model_picks.insert(key, pick);
            }
            _ => {
                let toast = Toast::new("That model is no longer available.").kind(ToastKind::Error);
                self.toasts.update(cx, |toasts, cx| {
                    toasts.add(toast, cx);
                });
            }
        }
        cx.notify();
    }

    /// The picker's instances and the trigger of the model in view.
    fn picker_context(&self) -> Option<(Vec<providers::PickerInstance>, Trigger)> {
        let catalog = self.providers.as_ref()?;
        let project = self.selected_project.clone().filter(|id| !id.is_empty());
        let key = self.details_key();
        let trigger = catalog.trigger_for(project.as_deref(), self.model_pick(key.as_deref()))?;
        Some((catalog.picker(project.as_deref()), trigger))
    }

    /// Opens on the active model's rail entry, or on Favorites (`initialModelPickerProvider`).
    fn picker_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((instances, trigger)) = self.picker_context() else {
            return;
        };
        let visible = instances
            .iter()
            .any(|i| i.instance_id == trigger.instance_id && i.unavailable.is_none());
        let has_favorites = self.providers.as_ref().is_some_and(Catalog::has_favorites);
        let tab = model_picker::initial_tab(
            &trigger.instance_id,
            visible,
            has_favorites,
            self.model_ui.origin,
        );
        let expanded =
            model_picker::starts_expanded(&instances, &trigger.instance_id, &trigger.slug);
        let listing = model_picker::listing(&instances, &tab, "", expanded);
        let highlight = listing
            .rows
            .iter()
            .position(|row| {
                row.instance.instance_id == trigger.instance_id && row.model.slug == trigger.slug
            })
            .unwrap_or(0);
        self.model_ui = model_picker::State {
            tab: Some(tab),
            expanded,
            highlight,
            origin: self.model_ui.origin,
            ..model_picker::State::default()
        };
        let view = cx.weak_entity();
        self.model_keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            let handled = view
                .update(cx, |this, cx| this.picker_key(&event.keystroke, window, cx))
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        }));
        window.focus(&self.model_search.focus_handle(cx), cx);
        cx.notify();
    }

    fn picker_closed(&mut self) {
        self.model_keys = None;
    }

    pub(crate) fn picker_select_tab(
        &mut self,
        tab: model_picker::Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model_search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.model_ui.tab = Some(tab);
        self.model_ui.expanded = false;
        self.model_ui.highlight = 0;
        self.model_ui.focus = model_picker::Focus::List;
        cx.notify();
    }

    pub(crate) fn picker_toggle_older(&mut self, cx: &mut Context<Self>) {
        self.flip_older(cx);
        cx.notify();
    }

    fn flip_older(&mut self, cx: &App) {
        self.model_ui.expanded = !self.model_ui.expanded;
        let Some((instances, _)) = self.picker_context() else {
            return;
        };
        let tab = self
            .model_ui
            .tab
            .clone()
            .unwrap_or(model_picker::Tab::Favorites);
        let query = self.model_search.read(cx).value();
        self.model_ui.highlight =
            model_picker::listing(&instances, &tab, &query, self.model_ui.expanded)
                .rows
                .len();
    }

    /// Writes one option of the model in view into the composer's pick, so the next turn sends it.
    pub(crate) fn picker_set_option(
        &mut self,
        id: &str,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let (Some((_, trigger)), Some(key)) = (self.picker_context(), self.details_key()) else {
            return;
        };
        let options = providers::with_option(&trigger.options, id, value);
        self.model_picks.insert(
            key,
            Pick {
                instance_id: trigger.instance_id,
                model: trigger.slug,
                options,
            },
        );
        cx.notify();
    }

    /// Stars or unstars a model: the local copy now, the server's `setModelFavorites` behind it.
    pub(crate) fn picker_toggle_favorite(
        &mut self,
        instance_id: &str,
        slug: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(catalog) = self.providers.as_mut() else {
            return;
        };
        let favorite = !catalog.is_favorite(instance_id, slug);
        catalog.set_favorite(instance_id, slug, favorite);
        let action = Action::Call {
            token: FAVORITE_TOKEN,
            call: crate::connection::Call::UpdateSettings,
            payload: send::favorite_payload(instance_id, slug, favorite),
        };
        if self.actions.try_send(action).is_err() {
            self.error_toast(
                "Failed to update favorites",
                "The connection is not ready.".to_owned(),
                cx,
            );
        }
        cx.notify();
    }

    /// The picker's keyboard: Cmd+1..9 jump, arrows move within the focused column, Left and Right
    /// cross columns at the search's edges. Returns whether the key was taken.
    fn picker_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use model_picker::Focus;
        if !self.model_open || self.permissions_open {
            return false;
        }
        let Some((instances, trigger)) = self.picker_context() else {
            return false;
        };
        let modifiers = keystroke.modifiers;
        let tab = self
            .model_ui
            .tab
            .clone()
            .unwrap_or_else(|| model_picker::Tab::Instance(trigger.instance_id.clone()));
        let search = self.model_search.read(cx);
        let (query, cursor) = (search.value(), search.cursor());
        let listing = model_picker::listing(&instances, &tab, &query, self.model_ui.expanded);
        let key = keystroke.key.as_str();
        if modifiers.platform && !modifiers.alt && !modifiers.control {
            let Some(number) = key.parse::<usize>().ok().filter(|n| (1..=9).contains(n)) else {
                return false;
            };
            if let Some(&at) = listing.jump_rows().get(number - 1) {
                let row = listing.rows[at];
                let (instance, slug) = (row.instance.instance_id.clone(), row.model.slug.clone());
                self.pick_model(&instance, &slug, cx);
            }
            return true;
        }
        if modifiers.platform || modifiers.control || modifiers.alt || modifiers.shift {
            return false;
        }
        let delta = match key {
            "down" => 1,
            "up" => -1,
            _ => 0,
        };
        let actions = trigger.controls.actions();
        match (self.model_ui.focus, key) {
            (Focus::List, "down" | "up") => {
                let at = model_picker::step(self.model_ui.highlight, listing.items(), delta);
                self.model_ui.highlight = at;
            }
            (Focus::List, "enter") => {
                let at = self.model_ui.highlight;
                if let Some(row) = listing.rows.get(at) {
                    if row.usable() {
                        let (instance, slug) =
                            (row.instance.instance_id.clone(), row.model.slug.clone());
                        self.pick_model(&instance, &slug, cx);
                    }
                } else if listing.older.is_some() {
                    self.flip_older(cx);
                }
            }
            (Focus::List, "left") if cursor == 0 => self.model_ui.focus = Focus::Sidebar,
            (Focus::List, "right") if cursor >= query.len() && !actions.is_empty() => {
                self.model_ui.focus = Focus::Effort;
                self.model_ui.effort = 0;
            }
            (Focus::Sidebar, "down" | "up") => {
                let next = model_picker::adjacent_tab(&instances, &tab, delta);
                self.picker_select_tab(next, window, cx);
                self.model_ui.focus = Focus::Sidebar;
            }
            (Focus::Sidebar, "right" | "enter") => self.model_ui.focus = Focus::List,
            (Focus::Effort, "down" | "up") => {
                self.model_ui.effort =
                    model_picker::step(self.model_ui.effort, actions.len(), delta);
            }
            (Focus::Effort, "enter") => {
                if let Some((id, value)) = actions.get(self.model_ui.effort) {
                    self.picker_set_option(id, value.clone(), cx);
                }
            }
            (Focus::Effort, "left") => self.model_ui.focus = Focus::List,
            _ => return false,
        }
        cx.notify();
        true
    }

    fn open_permissions(&mut self, cx: &mut Context<Self>) {
        let strip = self.shell().is_some_and(|shell| {
            active_project(self.selected_project.as_deref(), shell).is_some_and(|e| !e.scratch)
        });
        self.permissions_open = strip;
        cx.notify();
    }

    /// The web's `ProviderModelPicker`: the chip, and the popover opening above it.
    fn model_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (instances, trigger) = self.picker_context()?;
        let project = self.selected_project.clone().filter(|id| !id.is_empty());
        let mode = self.runtime_mode.unwrap_or_else(|| {
            self.providers
                .as_ref()
                .map_or(RuntimeMode::FullAccess, |catalog| {
                    catalog.defaults(project.as_deref()).runtime_mode
                })
        });
        let (view, search) = (cx.entity(), self.model_search.clone());
        let host: model_popover::Host = {
            let view = view.clone();
            std::rc::Rc::new(move |act, window, cx| {
                view.update(cx, |this, cx| match act {
                    model_popover::Act::Tab(tab) => this.picker_select_tab(tab, window, cx),
                    model_popover::Act::Older => this.picker_toggle_older(cx),
                    model_popover::Act::Favorite(id, slug) => {
                        this.picker_toggle_favorite(&id, &slug, cx)
                    }
                    model_popover::Act::Pick(id, slug) => this.pick_model(&id, &slug, cx),
                    model_popover::Act::Option(id, value) => this.picker_set_option(&id, value, cx),
                });
            })
        };
        let panel = model_popover::Panel {
            host,
            search: search.clone(),
            tab: self
                .model_ui
                .tab
                .clone()
                .unwrap_or_else(|| model_picker::Tab::Instance(trigger.instance_id.clone())),
            expanded: self.model_ui.expanded,
            highlight: self.model_ui.highlight,
            focus: self.model_ui.focus,
            effort: self.model_ui.effort,
            footer: Some(model_popover::Footer {
                permissions: self.permissions.clone(),
                open: self.permissions_open && self.model_open,
                mode,
            }),
            instances,
            trigger: trigger.clone(),
        };
        Some(
            Popover::new("model-picker")
                .anchor(Anchor::BottomRight)
                .open(self.model_open)
                .track_focus(&search.focus_handle(cx))
                .p_0()
                .bg(cx.theme().popover)
                .border_1()
                .border_color(dropdown_glass_edge(cx))
                .on_open_change(move |open, window, cx| {
                    search.update(cx, |state, cx| state.set_value("", window, cx));
                    view.update(cx, |this, cx| {
                        this.model_open = *open;
                        if *open {
                            this.picker_opened(window, cx);
                        } else {
                            this.picker_closed();
                        }
                        cx.notify();
                    });
                })
                .trigger(ModelTrigger {
                    trigger,
                    open: self.model_open,
                })
                .content(move |_, window, cx| panel.render(window, cx))
                .into_any_element(),
        )
    }

    fn composer_provider_setup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let catalog = self.providers.as_ref()?;
        let key = self.details_key();
        let project = self.selected_project.as_deref().filter(|id| !id.is_empty());
        let target = catalog.setup_target(project, self.model_pick(key.as_deref()));
        let Some(instance) = target.map(str::to_owned) else {
            return Some(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("No provider available"))
                    .into_any_element(),
            );
        };
        Some(
            div()
                .debug_selector(|| "composer-open-provider-settings".to_owned())
                .child(
                    Button::new("composer-open-provider-settings")
                        .ghost()
                        .small()
                        .label(tr("Open provider settings"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_settings(window, cx);
                            this.settings.update(cx, |settings, cx| {
                                settings.open_provider_setup("primary", &instance, window, cx);
                            });
                        })),
                )
                .into_any_element(),
        )
    }

    fn next_dictation_token(&mut self) -> u64 {
        let token = self.dictation_next_token;
        self.dictation_next_token += 1;
        token
    }

    pub fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.linked_thread.is_some()
            || !self.selected_thread_accepts_messages()
            || self.settings.read(cx).is_open()
            || self.issues_open
            || self.pull_requests_open
        {
            return;
        }
        if self.dictation.active() {
            let events = self.dictation.finish();
            self.apply_dictation_events(events, window, cx);
            return;
        }
        if self.dictation_pending_status.take().is_some() {
            self.dictation_error = None;
            cx.notify();
            return;
        }
        self.start_dictation(cx);
    }

    fn cancel_dictation(&mut self) {
        self.dictation_pending_status = None;
        self.dictation_destination = None;
        self.dictation_task = None;
        self.dictation.cancel();
        self.dictation_error = None;
    }

    fn cancel_dictation_on(&mut self, environment: &str) {
        let destination = self.dictation_destination.as_ref().or_else(|| {
            self.dictation_pending_status
                .as_ref()
                .map(|(_, destination)| destination)
        });
        if destination
            .and_then(crate::settings_voice::Destination::environment)
            .is_some_and(|owner| {
                owner == environment
                    || (owner == "primary"
                        && self.primary_environment_id.as_deref() == Some(environment))
            })
        {
            self.cancel_dictation();
        }
    }

    fn dictation_sender(&self, environment: &str) -> Option<ActionSender> {
        let id = if environment == "primary" {
            let Status::Connected { environment_id, .. } = &self.status else {
                return None;
            };
            environment_id
        } else {
            environment
        };
        if !self
            .session_permissions
            .get(id)
            .is_some_and(|permission| permission.grants(ScopeRequirement::OrchestrationOperate))
        {
            return None;
        }
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn start_dictation(&mut self, cx: &mut Context<Self>) {
        self.dictation_error = None;
        let grants = crate::settings_voice::Grants::load();
        let Some(destination) = grants.destination.clone() else {
            self.dictation_error = Some(
                "Voice transcription is off. Choose a destination in Settings → Voice.".to_owned(),
            );
            cx.notify();
            return;
        };
        match &destination {
            crate::settings_voice::Destination::Environment { id } => {
                let sender = self.dictation_sender(id);
                let Some(sender) = sender else {
                    self.dictation_error = Some("The environment is not connected.".to_owned());
                    cx.notify();
                    return;
                };
                let token = self.next_dictation_token();
                self.dictation_pending_status = Some((token, destination.clone()));
                if sender
                    .try_send(Action::Call {
                        token,
                        call: Call::VoiceEffect,
                        payload: serde_json::json!({"kind": "status"}),
                    })
                    .is_err()
                {
                    self.dictation_pending_status = None;
                    self.dictation_error = Some("The environment is not connected.".to_owned());
                }
            }
            crate::settings_voice::Destination::Cloud { environment, .. } => {
                let config = if environment == "primary" {
                    self.providers.as_ref().map(Catalog::source_control)
                } else {
                    self.linked_project_settings.get(environment)
                };
                if !config.is_some_and(SourceControlConfig::cloud_voice_transcription) {
                    self.dictation_error =
                        Some("This environment does not offer cloud transcription.".to_owned());
                    cx.notify();
                    return;
                }
                let sender = self.dictation_sender(environment);
                if sender.is_none() {
                    self.dictation_error = Some("The environment is not connected.".to_owned());
                } else {
                    self.start_dictation_with(destination.clone(), sender, None, cx);
                }
            }
            crate::settings_voice::Destination::Device => {
                self.start_dictation_with(destination.clone(), None, None, cx);
            }
        }
        cx.notify();
    }

    fn start_dictation_with(
        &mut self,
        destination: crate::settings_voice::Destination,
        sender: Option<ActionSender>,
        status: Option<crate::voice_input::TranscriptionStatus>,
        cx: &mut Context<Self>,
    ) {
        let settings = crate::settings_voice::VoiceSettings::load();
        self.start_dictation_with_settings(destination, sender, status, settings, cx);
    }

    fn start_dictation_with_settings(
        &mut self,
        destination: crate::settings_voice::Destination,
        sender: Option<ActionSender>,
        status: Option<crate::voice_input::TranscriptionStatus>,
        settings: crate::settings_voice::VoiceSettings,
        cx: &mut Context<Self>,
    ) {
        let token = self.next_dictation_token();
        let preferred = self.dictation.preferred_languages();
        let helper = crate::apple_speech::helper_path();
        match self.dictation.start(
            &settings,
            &destination,
            sender,
            token,
            status,
            helper,
            preferred,
        ) {
            Ok(()) => {
                self.dictation_destination = Some(destination);
                self.dictation_error = None;
                self.start_dictation_pump(cx);
            }
            Err(error) => self.dictation_error = Some(error),
        }
        cx.notify();
    }

    fn start_dictation_pump(&mut self, cx: &mut Context<Self>) {
        self.dictation_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let (events, active) = this
                    .update(cx, |this, _| {
                        let events = this.dictation.tick();
                        (events, this.dictation.active())
                    })
                    .unwrap_or_default();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.apply_dictation_events(events, window, cx)
                });
                if !active {
                    break;
                }
            }
        }));
    }

    fn apply_dictation_events(
        &mut self,
        events: Vec<crate::dictation::Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for event in events {
            match event {
                crate::dictation::Event::Done(text) => {
                    self.insert_dictation_text(&text, window, cx);
                    self.dictation_error = None;
                }
                crate::dictation::Event::Error(error) => {
                    self.dictation_error = Some(error);
                }
                crate::dictation::Event::Cancelled => {}
                crate::dictation::Event::Level(_) | crate::dictation::Event::Preview { .. } => {}
            }
        }
        if !self.dictation.active() {
            self.dictation_destination = None;
        }
        cx.notify();
    }

    fn insert_dictation_text(
        &mut self,
        transcript: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let transcript = transcript.trim();
        if transcript.is_empty() {
            return;
        }
        let text = self.composer.read(cx).value().to_string();
        let cursor = self.composer.read(cx).cursor().min(text.len());
        let needs_space = cursor > 0
            && !text[..cursor]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let inserted = if needs_space {
            format!(" {transcript}")
        } else {
            transcript.to_owned()
        };
        self.composer.update(cx, |composer, cx| {
            composer.set_selected_range(cursor..cursor, cx);
            composer.insert(&inserted, window, cx);
        });
        window.focus(&self.composer.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn on_dictation_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if let Some((pending, _)) = &self.dictation_pending_status
            && *pending == token
        {
            if matches!(event, CallEvent::Progress(_)) {
                return;
            }
            let (_, destination) = self
                .dictation_pending_status
                .take()
                .expect("pending dictation");
            match event {
                CallEvent::Done(value) => {
                    let status = crate::settings_voice::decode_status(&value)
                        .map(|status| crate::voice_input::TranscriptionStatus::from(&status));
                    let grants = crate::settings_voice::Grants::load();
                    if grants.destination.as_ref() == Some(&destination) {
                        let sender = destination
                            .environment()
                            .and_then(|id| self.dictation_sender(id));
                        self.start_dictation_with(destination, sender, status, cx);
                    }
                }
                CallEvent::Failed(message) => {
                    self.dictation_error = Some(message);
                    cx.notify();
                }
                CallEvent::Progress(_) => {}
            }
            return;
        }
        self.dictation.on_call(token, event);
    }

    #[cfg(test)]
    pub fn set_dictation_audio_for_test(&mut self, audio: Box<dyn crate::voice_audio::VoiceAudio>) {
        self.dictation = crate::dictation::Dictation::new(audio);
    }

    #[cfg(test)]
    pub fn start_dictation_for_test(
        &mut self,
        destination: crate::settings_voice::Destination,
        sender: Option<ActionSender>,
        status: Option<crate::voice_input::TranscriptionStatus>,
        settings: crate::settings_voice::VoiceSettings,
        cx: &mut Context<Self>,
    ) {
        self.start_dictation_with_settings(destination, sender, status, settings, cx);
    }

    fn composer_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let model_picker = self
            .model_popover(cx)
            .or_else(|| self.composer_provider_setup(cx));
        let primary = send::primary(
            self.thread_running(),
            &self.composer.read(cx).value(),
            &self.attachments,
            self.sending.is_some(),
        );
        let chips = chip_infos(&self.attachments);
        let dictation_active = self.dictation.active();
        let dictation_error = self.dictation_error.clone();
        let prompt = cx
            .try_global::<crate::settings_typography::RenderedTypography>()
            .map(|fonts| fonts.prompt.clone());
        // The web's `px-4 pt-4 pb-2` body. Negative margins cancel the textarea's own padding.
        let body = div()
            .px_4()
            .pt_4()
            .pb_2()
            .children(self.attachment_strip(cx))
            .when_some(dictation_error, |body, error| {
                body.child(
                    div()
                        .pb_2()
                        .text_xs()
                        .text_color(gpui::rgb(0xef4444))
                        .child(error),
                )
            });
        #[cfg(test)]
        let body = body.when_some(prompt.as_ref(), |body, font| {
            let selector = format!("composer-font-{}", f32::from(font.size));
            body.debug_selector(move || selector.clone())
        });
        v_flex()
            .debug_selector(|| "composer-box".to_owned())
            .w_full()
            .when_some(self.chat_width.lane_max(), |this, max| this.max_w(px(max)))
            .p_px()
            .rounded(px(16.))
            .border_1()
            .border_color(composer_outline(cx.theme().is_dark()))
            .bg(composer_surface(cx.theme().is_dark()))
            .child(
                body.child(
                    Textarea::new(&self.composer)
                        .appearance(false)
                        .bordered(false)
                        .mx(px(-10.))
                        .my(px(-8.))
                        // The web's `leading-relaxed` at 14px.
                        .line_height(px(22.75))
                        .when_some(prompt, |textarea, font| {
                            textarea
                                .font_family(font.family)
                                .text_size(font.size)
                                .line_height(font.size * 1.625)
                        })
                        .token(move |token, _, cx| composer_chip(token, &chips, cx)),
                ),
            )
            .child(
                h_flex()
                    .px_2()
                    .pb_2()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                header_icon_button(
                                    "attach",
                                    gpui_kit_assets::IconName::Paperclip,
                                    tr("Attach files").into(),
                                    true,
                                    cx,
                                )
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.attach_files(window, cx)
                                    }),
                                ),
                            )
                            .child(
                                header_icon_button(
                                    "dictation",
                                    if dictation_active {
                                        Icons::Square
                                    } else {
                                        Icons::Mic
                                    },
                                    if dictation_active {
                                        "Stop dictation".into()
                                    } else {
                                        "Start dictation".into()
                                    },
                                    true,
                                    cx,
                                )
                                .debug_selector(|| "composer-dictation".to_owned())
                                .on_click(cx.listener(
                                    |this, _, window, cx| this.toggle_dictation(window, cx),
                                )),
                            ),
                    )
                    .child(
                        h_flex().gap_2().children(model_picker).child(
                            send_button(primary, self.send_hovered, cx)
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    this.send_hovered = *hovered;
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| match primary {
                                    Primary::Stop => this.stop(cx),
                                    Primary::Send { .. } => this.submit(cx),
                                })),
                        ),
                    ),
            )
    }

    /// The web's `ProviderSubagentBar`: provider-native children run on their own and take no
    /// messages, so no composer is mounted for them.
    fn provider_subagent_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .w_full()
            .when_some(self.chat_width.lane_max(), |this, max| this.max_w(px(max)))
            .px_4()
            .py_3()
            .rounded(px(16.))
            .border_1()
            .border_color(composer_outline(theme.is_dark()))
            .bg(composer_surface(theme.is_dark()))
            .debug_selector(|| "provider-subagent-bar".to_owned())
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr("Runs on its own")),
            )
    }
}

/// The strip's 20px remove and retry control.
fn attachment_button(
    id: String,
    icon: Icons,
    label: String,
    look: StripButton,
) -> gpui::Stateful<gpui::Div> {
    let black = gpui::black();
    let white = gpui::white();
    let button = div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(6.))
        .border_1()
        .cursor_pointer()
        .tooltip(tooltip(label));
    let button = match look {
        StripButton::MediaClose => button
            .border_color(white.opacity(0.2))
            .bg(black.opacity(0.65))
            .text_color(white)
            .hover(move |style| style.bg(black.opacity(0.8))),
        StripButton::Overlay => button
            .border_color(gpui::transparent_black())
            .bg(black.opacity(0.7))
            .text_color(white.opacity(0.65))
            .hover(move |style| style.bg(black.opacity(0.9))),
        StripButton::Ghost { icon, hover } => button
            .border_color(gpui::transparent_black())
            .text_color(icon)
            .hover(move |style| style.bg(hover)),
    };
    button.child(Icon::new(icon).size(px(14.)))
}

/// The web `Button` variants the attachment strip uses at `icon-xs`.
#[derive(Clone, Copy)]
enum StripButton {
    MediaClose,
    Overlay,
    Ghost { icon: Hsla, hover: Hsla },
}

/// The web's `ComposerControl` at `xs`: a ghost button with a 12px icon and a 12px label.
fn strip_control(
    id: &'static str,
    icon: Icons,
    label: String,
    tip: String,
    interactive: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let (foreground, muted) = (theme.foreground, theme.muted_foreground);
    let label_selector = format!("{id}-{label}");
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(8.))
        .text_xs()
        .text_color(muted)
        .when(interactive, |control| {
            control
                .cursor_pointer()
                .hover(move |style| style.bg(foreground.opacity(0.06)).text_color(foreground))
        })
        .tooltip(tooltip(tip))
        .child(Icon::new(icon).size(px(12.)))
        .child(
            div()
                .debug_selector(move || label_selector.clone())
                .max_w(px(240.))
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label),
        )
}

/// A strip control as a popover trigger.
#[derive(IntoElement)]
struct StripTrigger {
    id: &'static str,
    icon: Icons,
    label: String,
    tip: String,
    shrink: bool,
    open: bool,
}

impl Selectable for StripTrigger {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for StripTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tip = if self.open { String::new() } else { self.tip };
        let foreground = cx.theme().foreground;
        strip_control(self.id, self.icon, self.label, tip, true, cx)
            .when(self.shrink, |control| control.flex_shrink(1.).min_w_0())
            .when(self.open, move |control| {
                control.bg(foreground.opacity(0.06)).text_color(foreground)
            })
    }
}

/// The web's `ComposerContextPermissions` menu: opens above its trigger, aligned to the end.
fn permissions_popover(
    panel: &Entity<PermissionsPanel>,
    open: bool,
    mode: RuntimeMode,
    trigger: impl Selectable + IntoElement + 'static,
    cx: &App,
) -> impl IntoElement {
    let view = panel.read(cx).view.clone();
    let (panel, content_panel) = (panel.clone(), panel.clone());
    Popover::new("permissions")
        .anchor(Anchor::BottomRight)
        .open(open)
        .p_0()
        .on_open_change(move |open, _, cx| {
            panel.update(cx, |panel, _| panel.preview = None);
            view.update(cx, |this, cx| {
                this.permissions_open = *open;
                cx.notify();
            })
            .ok();
        })
        .trigger(trigger)
        .content(move |_, _, cx| {
            content_panel.update(cx, |panel, _| panel.selected = mode);
            content_panel.clone()
        })
}

/// The permissions chip as a popover trigger.
#[derive(IntoElement)]
struct PermissionsTrigger {
    mode: RuntimeMode,
    open: bool,
}

impl Selectable for PermissionsTrigger {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for PermissionsTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tip = if self.open {
            String::new()
        } else {
            strip::tooltip_text(&tr("Permissions"), Some(PERMISSIONS_SHORTCUT))
        };
        let control = strip_control(
            "permissions",
            runtime_icon(self.mode),
            self.mode.label(),
            tip,
            true,
            cx,
        );
        let foreground = cx.theme().foreground;
        control.when(self.open, move |control| {
            control.bg(foreground.opacity(0.06)).text_color(foreground)
        })
    }
}

/// The web's `ComposerPermissionsSection`: four icon segments, and the shown mode named below.
struct PermissionsPanel {
    view: gpui::WeakEntity<MainView>,
    selected: RuntimeMode,
    preview: Option<RuntimeMode>,
}

impl Render for PermissionsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted) = (theme.foreground, theme.muted_foreground);
        let (track, selected_bg, hover_bg) = (
            theme.input.opacity(0.4),
            theme.input.opacity(0.72),
            theme.accent,
        );
        let (shown, is_selected) = strip::previewed(self.selected, self.preview);
        let last = RuntimeMode::ALL.len() - 1;
        let segments = RuntimeMode::ALL
            .into_iter()
            .enumerate()
            .map(|(index, mode)| {
                let chosen = mode == self.selected;
                div()
                    .id(("runtime-mode", index))
                    .flex()
                    .flex_1()
                    .h_6()
                    .items_center()
                    .justify_center()
                    .when(index == 0, |segment| segment.rounded_l_md())
                    .when(index == last, |segment| segment.rounded_r_md())
                    .cursor_pointer()
                    .when(chosen, |segment| {
                        segment.bg(selected_bg).text_color(foreground)
                    })
                    .when(!chosen, |segment| {
                        segment
                            .text_color(muted)
                            .hover(move |style| style.bg(hover_bg).text_color(foreground))
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.preview = Some(mode);
                        } else if this.preview == Some(mode) {
                            this.preview = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = mode;
                        this.preview = None;
                        this.view
                            .update(cx, |view, cx| {
                                view.runtime_mode = Some(mode);
                                view.permissions_open = false;
                                cx.notify();
                            })
                            .ok();
                        cx.notify();
                    }))
                    .child(Icon::new(runtime_icon(mode)).size(px(14.)))
            });
        v_flex()
            .w(px(288.))
            .gap(px(6.))
            .px_2()
            .py(px(6.))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .child("Permissions"),
            )
            .child(h_flex().rounded_lg().bg(track).p(px(2.)).children(segments))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if is_selected { foreground } else { muted })
                            .child(shown.label()),
                    )
                    .child(
                        div()
                            .min_h_8()
                            .text_xs()
                            .line_height(px(16.))
                            .text_color(muted)
                            .child(shown.description()),
                    ),
            )
    }
}

/// The web's `Separator` between the environment and the workspace: `mx-0.5 h-3.5`.
fn strip_separator(cx: &App) -> gpui::Div {
    div()
        .flex_shrink_0()
        .mx(px(2.))
        .w(px(1.))
        .h(px(14.))
        .bg(cx.theme().border)
}

/// `runtimeModeConfig`'s icons.
fn runtime_icon(mode: RuntimeMode) -> Icons {
    match mode {
        RuntimeMode::ApprovalRequired => Icons::Lock,
        RuntimeMode::AutoAcceptEdits => Icons::PenLine,
        RuntimeMode::Auto => Icons::Sparkles,
        RuntimeMode::FullAccess => Icons::ShieldOff,
    }
}

/// The web's `ProviderModelPicker` trigger, a `ComposerControl` at `sm`. Clicking does nothing yet.
/// The model chip as a popover trigger.
#[derive(IntoElement)]
struct ModelTrigger {
    trigger: Trigger,
    open: bool,
}

impl Selectable for ModelTrigger {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for ModelTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let foreground = cx.theme().foreground;
        model_trigger(&self.trigger, self.open, cx).when(self.open, move |chip| {
            chip.bg(foreground.opacity(0.06)).text_color(foreground)
        })
    }
}

fn model_trigger(trigger: &Trigger, open: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let (foreground, muted) = (theme.foreground, theme.muted_foreground);
    div()
        .id("model-trigger")
        .group("model-trigger")
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .px_2()
        .rounded(px(8.))
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(foreground.opacity(0.8))
        .cursor_pointer()
        .hover(move |style| style.bg(foreground.opacity(0.06)).text_color(foreground))
        .when(!open, |chip| chip.tooltip(tooltip(trigger.title.clone())))
        .child(provider_mark(&trigger.mark, 1., cx))
        .child(
            div()
                .max_w(px(224.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(trigger.model.clone()),
        )
        .children(trigger.fast.then(|| {
            div()
                .text_color(muted)
                .group_hover("model-trigger", move |style| style.text_color(foreground))
                .child(Icon::new(Icons::Zap).size(px(12.)))
        }))
        .children(trigger.effort.clone().map(|effort| {
            div()
                .ml(px(-2.))
                .max_w(px(96.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(muted)
                .group_hover("model-trigger", move |style| style.text_color(foreground))
                .child(effort)
        }))
}

/// The web's `ProviderInstanceIcon` at `size-4`: the driver's art, or its initials, with the
/// instance chip at the bottom-right. `icon_opacity` dims the art only, like `iconClassName`.
pub(crate) fn provider_mark(mark: &Mark, icon_opacity: f32, cx: &App) -> gpui::Div {
    provider_mark_at(mark, 16., 16., icon_opacity, cx)
}

/// The mark in a `frame` square with its art at `art`: the picker's rail uses `size-6` around `size-5`.
fn provider_mark_at(
    mark: &Mark,
    frame: f32,
    art_size: f32,
    icon_opacity: f32,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let art = match provider_icon(&mark.driver, theme.is_dark()) {
        Some(path) => img(path).size_full().into_any_element(),
        None => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(crate::providers::initials(&mark.display_name))
            .into_any_element(),
    };
    div()
        .relative()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(frame))
        .child(div().size(px(art_size)).opacity(icon_opacity).child(art))
        .children(mark.badge.as_ref().map(|badge| {
            let (bg, fg) = match badge.accent {
                Some((bg, fg)) => (rgb(bg).into(), rgb(fg).into()),
                None => (theme.background, theme.muted_foreground),
            };
            div()
                .absolute()
                .right(px(-2.))
                .bottom(px(-2.))
                .h(px(12.))
                .min_w(px(12.))
                .px(px(2.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(theme.secondary)
                .shadow_sm()
                .bg(bg)
                .text_color(fg)
                .text_size(px(7.))
                .line_height(px(7.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(badge.initials.clone())
        }))
}

/// The project name as plain heading text that underlines on hover and while its picker is open.
/// Under a scratch draft it is the `InlineButton` `picker` tone at `text-sm`, `font-medium`.
#[derive(IntoElement)]
struct ProjectTrigger {
    name: String,
    scratch: bool,
    open: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl ProjectTrigger {
    fn new(name: &str, scratch: bool, bounds: Rc<Cell<Bounds<Pixels>>>) -> Self {
        Self {
            name: if scratch {
                key_or_text("6a34c0d17c259cc9", NO_PROJECT)
            } else {
                name.to_owned()
            },
            scratch,
            open: false,
            bounds,
        }
    }
}

impl Selectable for ProjectTrigger {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for ProjectTrigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let name = self.name.clone();
        let bounds = self.bounds;
        let trigger = div()
            .id("project")
            .relative()
            .child(
                canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .min_w_0()
            .max_w_full()
            .truncate()
            .cursor_pointer()
            .when(self.open, |name| name.underline())
            .hover(|style| style.underline());
        if self.scratch {
            trigger.font_weight(FontWeight::MEDIUM).child(self.name)
        } else {
            trigger
                .ml_2()
                .text_2xl()
                .tooltip(tooltip(name))
                .child(self.name)
        }
    }
}

fn project_label(entry: Option<&ProjectEntry>) -> String {
    match entry {
        Some(entry) if entry.scratch => key_or_text("6a34c0d17c259cc9", NO_PROJECT),
        Some(entry) => entry.title.clone(),
        None => String::new(),
    }
}

fn scratch_entry(entries: &[ProjectEntry]) -> Option<&ProjectEntry> {
    entries.iter().find(|entry| entry.scratch)
}

/// The web's `TooltipPopup` sizing: `text-xs`, `px-2 py-1`, `rounded-md`.
/// What a chip shows beyond its reference text.
struct ChipInfo {
    name: String,
    size: String,
    kind: attachments::ChipKind,
    progress: Option<String>,
    failed: Option<String>,
}

fn chip_infos(items: &[attachments::Item]) -> Rc<HashMap<String, ChipInfo>> {
    Rc::new(
        items
            .iter()
            .map(|item| {
                let info = ChipInfo {
                    name: item.name.clone(),
                    size: attachments::format_size(item.size),
                    kind: attachments::ChipKind::of(item),
                    progress: match &item.upload {
                        Upload::Uploading { progress } => {
                            Some(attachments::format_progress(*progress))
                        }
                        _ => None,
                    },
                    failed: match &item.upload {
                        Upload::Failed { reason } => Some(reason.clone()),
                        _ => None,
                    },
                };
                (item.context_id(), info)
            })
            .collect(),
    )
}

/// The web's `FileChipContent` / `ImageChipButton` as an inline chip (`ContextChip`).
fn composer_chip(
    token: &InlineTokenContext,
    chips: &HashMap<String, ChipInfo>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let dark = theme.is_dark();
    let info = chips.get(token.token().id().as_ref());
    let reference = attachments::collect_references(token.token().text())
        .into_iter()
        .next();
    let name = info
        .map(|info| info.name.clone())
        .or_else(|| reference.as_ref().map(|reference| reference.label.clone()))
        .unwrap_or_default();
    let kind = info.map(|info| info.kind).unwrap_or_else(|| {
        let wire = reference
            .as_ref()
            .map_or("file", |reference| &reference.kind);
        attachments::ChipKind::of_reference(wire, &name)
    });
    let failed = info.and_then(|info| info.failed.clone());
    let color: Hsla = rgb(if failed.is_some() {
        attachments::ChipKind::invalid(dark)
    } else {
        kind.accent(dark)
    })
    .into();
    let size = info.map(|info| info.size.clone());
    let mut hint = name.clone();
    if let Some(size) = &size {
        hint = format!("{hint}\n{size}");
    }
    if let Some(reason) = &failed {
        hint = format!("{hint}\n{reason}");
    } else if let Some(progress) = info.and_then(|info| info.progress.as_ref()) {
        hint = format!("{hint}\nUploading {progress}");
    }
    let icon = match chip_icon(kind) {
        Some(path) => Icon::empty().path(path),
        None => Icon::new(Icons::File),
    };
    h_flex()
        .id(("composer-chip", token.range().start))
        .group("composer-chip")
        .max_w_full()
        .items_center()
        .gap(px(2.8))
        .rounded(px(4.))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .when(token.is_selected(), |chip| chip.bg(theme.selection))
        .tooltip(tooltip(hint))
        .child(icon.size(px(14.)).flex_shrink_0().text_color(color))
        .child(
            h_flex()
                .min_w_0()
                .items_baseline()
                .gap(px(4.62))
                .group_hover("composer-chip", |label| label.underline())
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(288.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(attachments::middle_truncate_name(&name, 36)),
                )
                .children(size.map(|size| {
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .child(size)
                })),
        )
        .into_any_element()
}

fn tooltip(
    text: impl Into<gpui::SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |window, cx| {
        Tooltip::new(text.clone())
            .text_xs()
            .py_1()
            .rounded(px(6.))
            .build(window, cx)
    }
}

/// The web's `SidebarHeaderIconButton`: a 28px ghost button whose icon turns to the foreground on hover.
fn header_icon_button(
    id: &'static str,
    icon: gpui_kit_assets::IconName,
    label: gpui::SharedString,
    enabled: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    ghost_icon_button(id, Icon::new(icon).size_4(), label, enabled, cx)
}

/// The scope menu's header button: the filter icon, or the badges of the scoped projects.
#[derive(IntoElement)]
struct ScopeTrigger {
    label: SharedString,
    scoped: Vec<crate::projects::ProjectIcon>,
    open: bool,
}

impl Selectable for ScopeTrigger {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for ScopeTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.scoped.is_empty() {
            return ghost_icon_button(
                "filter-projects",
                Icon::new(Icons::ListFilter).size_4(),
                self.label,
                true,
                cx,
            );
        }
        // Two badges at most, overlapped, as the web's stacked favicons.
        let size = if self.scoped.len() > 1 { 14. } else { 16. };
        let badges =
            h_flex().children(self.scoped.iter().take(2).enumerate().map(|(index, icon)| {
                div()
                    .when(index > 0, |badge| badge.ml(px(-6.)))
                    .child(project_icon(icon, size, cx))
            }));
        ghost_icon_button("filter-projects", badges, self.label, true, cx)
    }
}

/// The top bar's `icon-sm` buttons: `ghost`, or `media-navigation` on the stage art.
/// Disabled ones stay dim and ignore the pointer.
fn nav_button(
    id: &'static str,
    icon: IconName,
    label: gpui::SharedString,
    enabled: bool,
    on_backdrop: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let icon = Icon::new(icon).size(px(14.));
    if !on_backdrop {
        return ghost_icon_button(id, icon, label, enabled, cx);
    }
    let white = gpui::white();
    icon_button(
        id,
        icon,
        label,
        enabled,
        white.opacity(0.9),
        white.opacity(0.1),
        white,
    )
}

fn ghost_icon_button(
    id: &'static str,
    icon: impl IntoElement,
    label: gpui::SharedString,
    enabled: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    // Translucent like the web's `--accent`, so it shows on the composer as well as the sidebar.
    let (idle, hover) = (theme.muted_foreground, theme.foreground.opacity(0.06));
    icon_button(id, icon, label, enabled, idle, hover, theme.foreground)
}

fn icon_button(
    id: &'static str,
    icon: impl IntoElement,
    label: gpui::SharedString,
    enabled: bool,
    idle: Hsla,
    hover_bg: Hsla,
    hover_fg: Hsla,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_color(idle)
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg).text_color(hover_fg))
                .tooltip(tooltip(label))
        })
        // The web's `disabled:opacity-64`.
        .when(!enabled, |button| button.opacity(0.64))
        .child(icon)
}

/// The sidebar footer's `size-8` menu button.
fn footer_button(
    id: &'static str,
    icon: Icon,
    label: impl Into<SharedString>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let (idle, hover_bg, hover_fg) = (theme.muted_foreground, theme.list_hover, theme.foreground);
    div()
        .id(id)
        .flex_shrink_0()
        .size_8()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_color(idle)
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(hover_fg))
        .tooltip(tooltip(label.into()))
        .child(icon.size_4())
}

/// The web's idle `SidebarUpdatePill`. This build has no update feed, which the desktop reports as
/// `status: "disabled"` (`resolveDisabledReason` in DesktopUpdates.ts): a dimmed, inert refresh.
fn update_button(cx: &App) -> gpui::Stateful<gpui::Div> {
    use gpui_kit_assets::IconName as Icons;
    const TITLE: &str = "Updates unavailable";
    const DETAIL: &str =
        "Automatic updates are not available because no update feed is configured.";
    div()
        .id("update")
        .flex_shrink_0()
        .size_8()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_color(cx.theme().muted_foreground)
        .opacity(0.6)
        .cursor_not_allowed()
        .tooltip(|window, cx| {
            Tooltip::element(|_, cx| {
                v_flex()
                    .child(div().font_weight(FontWeight::MEDIUM).child(TITLE))
                    .child(div().text_color(cx.theme().muted_foreground).child(DETAIL))
            })
            .text_xs()
            .py_1()
            .rounded(px(6.))
            .build(window, cx)
        })
        .child(Icon::new(Icons::RefreshCw).size_4())
}

/// The web's `ComposerPrimaryActions` send button: stage art in dev builds, else `message-action`.
fn send_button(primary: Primary, hovered: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let enabled = !matches!(primary, Primary::Send { enabled: false });
    let stop = primary == Primary::Stop;
    let theme = cx.theme();
    let artwork = stage_artwork();
    let backdrop = artwork.is_some();
    let (bg, hover_bg, fg) = if backdrop {
        (
            gpui::transparent_black(),
            gpui::white().opacity(0.1),
            gpui::white(),
        )
    } else if enabled {
        (
            crate::theme_runtime::color(cx, "messageAction", theme.primary),
            crate::theme_runtime::color(cx, "messageActionHover", theme.primary_hover),
            crate::theme_runtime::color(cx, "messageActionForeground", theme.primary_foreground),
        )
    } else {
        (
            theme.foreground.opacity(0.12),
            theme.foreground.opacity(0.12),
            theme.muted_foreground,
        )
    };
    // The web's `hover:scale-105` over 150ms: the circle grows 5% inside a fixed slot.
    let grown = enabled && hovered;
    div()
        .id("send")
        .group("send")
        .relative()
        .flex_shrink_0()
        .size(px(32.))
        .when(enabled, |slot| {
            slot.cursor_pointer().tooltip(tooltip(if stop {
                tr("Stop generation")
            } else {
                tr("Submit message")
            }))
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .bg(bg)
                .when(backdrop && !enabled, |circle| circle.opacity(0.64))
                .when(backdrop, |circle| {
                    circle.child(
                        img(stage_button_asset(artwork.unwrap()))
                            .absolute()
                            .size_full()
                            // `overflow_hidden` does not round-clip images.
                            .rounded_full()
                            .object_fit(ObjectFit::Cover),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(fg)
                        .when(enabled, |face| {
                            face.group_hover("send", move |style| style.bg(hover_bg))
                        })
                        .child(if stop {
                            // The web's `size-3 rounded-[2px] bg-current` stop square.
                            div()
                                .size(px(12.))
                                .rounded(px(2.))
                                .bg(fg)
                                .into_any_element()
                        } else {
                            Icon::new(IconName::ArrowUp).size_4().into_any_element()
                        }),
                )
                .with_animation(
                    ("send-grow", usize::from(grown)),
                    Animation::new(Duration::from_millis(150)).with_easing(ease_in_out),
                    move |circle, delta| {
                        let inset = px(-0.8) * if grown { delta } else { 1. - delta };
                        circle.top(inset).left(inset).right(inset).bottom(inset)
                    },
                ),
        )
}

fn machine_icon(kind: MachineKind) -> gpui_kit_assets::IconName {
    use gpui_kit_assets::IconName as Icons;
    match kind {
        MachineKind::Server => Icons::Server,
        MachineKind::Cloud => Icons::Cloud,
        MachineKind::Linux => Icons::Terminal,
        MachineKind::Desktop => Icons::Monitor,
        MachineKind::Laptop => Icons::Laptop,
        MachineKind::MacMini => Icons::HardDrive,
        MachineKind::MacStudio => Icons::Computer,
    }
}

/// The web's `ProjectEnvironmentBadge`: a machine icon with "Also on <labels>", right of the pin.
fn environment_badge(
    index: usize,
    entry: &ProjectEntry,
    muted: Hsla,
) -> Option<impl IntoElement + use<>> {
    let text = projects::badge_text(&entry.remote)?;
    let machine = projects::badge_machine(&entry.remote)?;
    Some(
        div()
            .id(("environment", index))
            .flex_shrink_0()
            .tooltip(tooltip(text))
            .child(Icon::new(machine_icon(machine)).small().text_color(muted)),
    )
}

const PICKER_ROW_GROUP: &str = "project-row";

/// Shown on row hover, and always for a pinned project. A click toggles the pin and, because
/// `Button` stops propagation, does not select the row.
fn pin_button(
    index: usize,
    entry: &ProjectEntry,
    actions: ActionSender,
    project_ids: Vec<String>,
) -> impl IntoElement + use<> {
    let pinned = entry.pinned;
    let icon = |name| Icon::new(name).small();
    let hint = tooltip(projects::pin_tooltip(&entry.title, pinned));
    let button = Button::new(("pin", index))
        .ghost()
        .xsmall()
        .when(!pinned, |button| {
            button
                .invisible()
                .group_hover(PICKER_ROW_GROUP, |style| style.visible())
        })
        .child(if pinned {
            div()
                .group("pin-icon")
                .child(
                    div()
                        .group_hover("pin-icon", |style| style.invisible())
                        .child(icon(gpui_kit_assets::IconName::Pin)),
                )
                .child(
                    div()
                        .absolute()
                        .invisible()
                        .group_hover("pin-icon", |style| style.visible())
                        .child(icon(gpui_kit_assets::IconName::PinOff)),
                )
        } else {
            div().child(icon(gpui_kit_assets::IconName::Pin))
        })
        .on_click(move |_, _, _| {
            // Clients write every member of the group together.
            for project_id in &project_ids {
                let action = Action::SetProjectPinned {
                    project_id: project_id.clone(),
                    pinned: !pinned,
                };
                if actions.try_send(action).is_err() {
                    eprintln!("[ui] could not queue the pin request");
                }
            }
        });
    div().id(("pin-tooltip", index)).tooltip(hint).child(button)
}

/// The picked project id while its row still exists, else the active row's target.
fn selected_id<'a>(view: &'a MainView, active: Option<&'a ProjectEntry>) -> Option<&'a str> {
    view.selected_project
        .as_deref()
        .filter(|id| active.is_some_and(|entry| entry.contains(id)))
        .or(active.map(|entry| entry.id.as_str()))
}

/// The picked project while it still exists, else the newest thread's project, else the first listed.
fn active_project<'a>(selected: Option<&str>, shell: &'a ShellView) -> Option<&'a ProjectEntry> {
    let by_id = |id: &str| {
        shell
            .project_entries
            .iter()
            .find(|entry| entry.contains(id))
    };
    selected
        .and_then(by_id)
        .or_else(|| {
            shell
                .rows
                .iter()
                .filter_map(|row| by_id(&row.project_id))
                .find(|entry| !entry.scratch)
        })
        .or_else(|| shell.project_entries.iter().find(|entry| !entry.scratch))
}

fn centered(cx: &Context<MainView>) -> gpui::Div {
    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .px_6()
        .items_center()
        .justify_center()
        .text_color(cx.theme().foreground)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shelf {
    section: Section,
    count: usize,
    expanded: bool,
}

/// The web's `SETTLED_TAIL_INITIAL_COUNT` and `SETTLED_TAIL_PAGE_COUNT`.
const SETTLED_TAIL_INITIAL_COUNT: usize = 10;
const SETTLED_TAIL_PAGE_COUNT: usize = 25;
/// The web's shelf header and footer button size (`h-8`, `size-8`).
const SHELF_HEADER_HEIGHT: f32 = 32.;

fn shelf_index(section: Section) -> usize {
    match section {
        Section::Working => 0,
        Section::Snoozed => 1,
        _ => 2,
    }
}

/// The pinned and active rows, listed above the shelves.
fn top_rows(rows: &[ThreadRow]) -> Vec<usize> {
    let listed = |row: &ThreadRow| matches!(row.section, Section::Pinned | Section::Active);
    (0..rows.len())
        .filter(|&index| listed(&rows[index]))
        .collect()
}

/// A shelf's rows: all while expanded, else only the open thread (`routeThreadOnly`).
fn shelf_rows(
    rows: &[ThreadRow],
    section: Section,
    expanded: bool,
    selected: Option<(&str, &str)>,
) -> Vec<usize> {
    (0..rows.len())
        .filter(|&index| {
            let row = &rows[index];
            row.section == section
                && (expanded || selected == Some((row.environment.as_str(), row.id.as_str())))
        })
        .collect()
}

struct SettledWindow {
    rows: Vec<usize>,
    more: usize,
}

/// The first `shown` settled rows plus the open thread when it falls outside them, and how many
/// the next "Show more" reveals.
fn settled_window(
    rows: &[usize],
    all: &[ThreadRow],
    shown: usize,
    selected: Option<(&str, &str)>,
) -> SettledWindow {
    let hidden = rows.len().saturating_sub(shown);
    let open = rows.iter().skip(shown).copied().find(|&index| {
        let row = &all[index];
        selected == Some((row.environment.as_str(), row.id.as_str()))
    });
    let mut window = rows[..rows.len().min(shown)].to_vec();
    window.extend(open);
    SettledWindow {
        rows: window,
        more: hidden.min(SETTLED_TAIL_PAGE_COUNT),
    }
}

/// The web's shelves, bottom-anchored: Working and Snoozed only when non-empty, Settled always.
fn shelves(rows: &[ThreadRow], expanded: [bool; 3]) -> Vec<Shelf> {
    if rows.is_empty() {
        return Vec::new();
    }
    [Section::Working, Section::Snoozed, Section::Settled]
        .into_iter()
        .filter_map(|section| {
            let count = rows.iter().filter(|row| row.section == section).count();
            (count > 0 || section == Section::Settled).then(|| Shelf {
                section,
                count,
                expanded: expanded[shelf_index(section)],
            })
        })
        .collect()
}

/// The web's `CollapsibleSectionHeader`: label left, then the count and a chevron right.
fn shelf_header(
    section: Section,
    count: usize,
    expanded: bool,
    muted: Hsla,
    hover: Hsla,
) -> gpui::Stateful<gpui::Div> {
    let label = match section {
        Section::Working => "Working",
        Section::Snoozed => "Snoozed",
        _ => "Settled",
    };
    let chevron = if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    h_flex()
        .id(label)
        .h(px(SHELF_HEADER_HEIGHT))
        .mx(px(2.))
        .px_2()
        .gap_2()
        .rounded_md()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .cursor_pointer()
        .hover(|style| style.bg(hover))
        .child(div().flex_1().child(label))
        .child(
            div()
                .font_weight(FontWeight::NORMAL)
                .child(count.to_string()),
        )
        .child(Icon::new(chevron).size(px(12.)))
}

/// The web's `text-info-foreground`, `text-error-foreground` and `text-warning-foreground`.
fn top_status_color(status: TopStatus, dark: bool) -> Option<u32> {
    match (status, dark) {
        (TopStatus::Waiting, _) => None,
        (TopStatus::Working, true) => Some(0x60a5fa),
        (TopStatus::Working, false) => Some(0x1d4ed8),
        (TopStatus::Limited, true) => Some(0xfbbf24),
        (TopStatus::Limited, false) => Some(0xb45309),
        (TopStatus::Failed, true) => Some(0xf87171),
        (TopStatus::Failed, false) => Some(0xb91c1c),
    }
}

fn top_status_icon(status: TopStatus) -> Icons {
    match status {
        TopStatus::Working => Icons::CircleDashed,
        TopStatus::Waiting => Icons::CircleDotDashed,
        TopStatus::Limited | TopStatus::Failed => Icons::CircleAlert,
    }
}

/// The project avatar at `size` px (the favicon's `size-4` is 16).
fn project_badge(entry: Option<&ProjectEntry>, size: f32, cx: &App) -> AnyElement {
    match entry {
        Some(entry) => project_icon(&entry.icon, size, cx),
        None => div().flex_shrink_0().size(px(size)).into_any_element(),
    }
}

/// The web's `PULL_REQUEST_STATE_PRESENTATION` tones.
fn pr_color(state: PrState, dark: bool) -> Option<Hsla> {
    let (hex, alpha) = match (state, dark) {
        (PrState::Pending, _) => return None,
        (PrState::Open, false) => (0x059669, 1.),
        (PrState::Open, true) => (0x6ee7b7, 0.9),
        (PrState::Draft, false) => (0x71717a, 1.),
        (PrState::Draft, true) => (0xa1a1aa, 0.8),
        (PrState::Closed, false) => (0xdc2626, 1.),
        (PrState::Closed, true) => (0xfca5a5, 0.9),
        (PrState::Merged, false) => (0x7c3aed, 1.),
        (PrState::Merged, true) => (0xc4b5fd, 0.9),
    };
    Some(Hsla::from(rgb(hex)).opacity(alpha))
}

fn pr_icon(badge: &PrBadge) -> Icons {
    if badge.stack {
        Icons::Layers
    } else {
        pr_state_icon(badge.state)
    }
}

fn pr_state_icon(state: PrState) -> Icons {
    match state {
        PrState::Draft => Icons::GitPullRequestDraft,
        PrState::Closed => Icons::GitPullRequestClosed,
        PrState::Merged => Icons::GitMerge,
        PrState::Pending | PrState::Open => Icons::GitPullRequestArrow,
    }
}

/// The web's `MiddleTruncate` with a character budget in place of measured text.
fn middle_truncate(text: &str, budget: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= budget || budget < 3 {
        return text.to_owned();
    }
    let keep = budget - 1;
    let (head, tail) = (keep.div_ceil(2), keep / 2);
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}\u{2026}{end}")
}

/// How many `text-xs` characters fit the branch: the card's width less its padding, icons and
/// the pull request badge.
fn branch_budget(
    sidebar_width: f32,
    worktree: bool,
    pr: Option<&PrBadge>,
    provider: bool,
) -> usize {
    const CHAR_WIDTH: f32 = 6.4;
    const GAP: f32 = 6.;
    // Sidebar padding and the card's horizontal padding.
    let mut room = sidebar_width - 16. - 20.;
    if worktree {
        room -= 14. + GAP;
    }
    if provider {
        room -= 16. + GAP;
    }
    if let Some(pr) = pr {
        room -= 12. + 4. + pr.text.chars().count() as f32 * CHAR_WIDTH + GAP;
    }
    (room / CHAR_WIDTH).max(0.) as usize
}

fn card_action(
    id: &'static str,
    label: &'static str,
    muted: Hsla,
    foreground: Hsla,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .h_full()
        .gap_1()
        .px(px(6.))
        .rounded_md()
        .text_xs()
        .text_color(muted)
        .cursor_pointer()
        .hover(move |style| style.text_color(foreground))
        .tooltip(tooltip(label))
}

/// One `ThreadPullRequestMiniListItem`: state glyph, `#number`, title and the chain tag.
fn pr_line_row(
    line: &PrLine,
    mono: gpui::SharedString,
    muted: Hsla,
    foreground: Hsla,
    dark: bool,
) -> gpui::Div {
    let tone = pr_color(line.state, dark).unwrap_or(muted);
    h_flex()
        .min_w_0()
        .items_center()
        .gap_2()
        .pl(px(line.depth.min(3) as f32 * 12.))
        .child(
            Icon::new(pr_state_icon(line.state))
                .size(px(12.))
                .flex_shrink_0()
                .text_color(tone),
        )
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono)
                .child(format!("#{}", line.number)),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(foreground.opacity(0.75))
                .child(line.title.clone()),
        )
        .children(line.stack.map(|(kind, size)| {
            let word = match kind {
                ChainKind::Native => "stack",
                ChainKind::Derived => "chain",
            };
            div()
                .ml_auto()
                .flex_shrink_0()
                .pl_1()
                .text_size(px(10.))
                .child(format!("{word} \u{b7} {size}"))
        }))
}

/// What the badge popup lists: the thread's links, else the one pull request the badge names.
fn badge_lines(badge: &PrBadge, lines: &[PrLine]) -> Vec<PrLine> {
    if !lines.is_empty() {
        return lines.to_vec();
    }
    match (&badge.url, badge.text.parse::<u64>()) {
        (Some(url), Ok(number)) => vec![PrLine {
            number,
            state: badge.state,
            title: format!("Pull request #{number}"),
            depth: 0,
            url: url.clone(),
            host: String::new(),
            repository: badge.repository.clone().unwrap_or_default(),
            stack: None,
        }],
        _ => Vec::new(),
    }
}

/// The web's `w-80` and the height of one `px-1 py-1` item at `text-xs`.
const POPUP_WIDTH: f32 = 320.;
const POPUP_ITEM_HEIGHT: f32 = 24.;

/// The popup's height: the list's rows, capped at the room above the badge.
fn popup_height(lines: usize, room: f32) -> f32 {
    let rows = lines as f32 * POPUP_ITEM_HEIGHT + lines.saturating_sub(1) as f32 * 4.;
    // The popup's own `p-1`, the border and the list's `-mx-1`.
    (rows + 8. + 2.).min((room - 10.).max(POPUP_ITEM_HEIGHT))
}

/// GPUI places a tooltip at the pointer, so the popup moves itself to sit centred on top of the
/// badge with no gap, which keeps the pointer inside the trigger or the popup while it travels
/// (`side="top" sideOffset={0}`).
fn popup_offset(
    anchor: Bounds<Pixels>,
    mouse: gpui::Point<Pixels>,
    height: f32,
) -> gpui::Point<Pixels> {
    let left = (anchor.center().x - px(POPUP_WIDTH / 2.)).max(px(8.));
    gpui::point(
        left - (mouse.x + px(1.)),
        anchor.top() - px(height) - (mouse.y + px(1.)),
    )
}

/// The web's `PullRequestBadge` tooltip popup: a mini list whose items open their pull request.
struct PrPopup {
    lines: Vec<PrLine>,
    open: OpenPullRequest,
    place: gpui::Point<Pixels>,
    height: f32,
}

impl Render for PrPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, foreground, accent) = (theme.muted_foreground, theme.foreground, theme.accent);
        let (dark, mono) = (theme.is_dark(), theme.mono_font_family.clone());
        let items = self.lines.iter().enumerate().map(|(index, line)| {
            let (line_to_open, open) = (line.clone(), self.open.clone());
            pr_line_row(line, mono.clone(), muted, foreground, dark)
                .id(("pr-popup-item", index))
                .px_1()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(move |style| style.bg(accent))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    open(&line_to_open, cx);
                })
        });
        div().relative().left(self.place.x).top(self.place.y).child(
            div()
                .id("pr-popup")
                .w(px(POPUP_WIDTH))
                .max_h(px(self.height))
                .p_1()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_lg()
                .overflow_y_scroll()
                .text_xs()
                .text_color(muted)
                .child(v_flex().gap_1().children(items)),
        )
    }
}

/// Opens one popup item's pull request in the right panel.
type OpenPullRequest = Rc<dyn Fn(&PrLine, &mut App)>;

/// The badge in a row's meta line: a link for one pull request, else it opens the list. Hovering
/// shows the popup. The web opens the right panel's pull requests view for a list; GPUI has
/// none, so it activates the thread and the popup stays the list.
fn pr_badge_control(
    row: &ThreadRow,
    badge: &PrBadge,
    muted: Hsla,
    dark: bool,
    on_list: impl Fn(&mut App) + 'static,
    open: OpenPullRequest,
) -> gpui::Stateful<gpui::Div> {
    let tone = pr_color(badge.state, dark).unwrap_or(muted);
    let anchor = Rc::new(Cell::new(Bounds::default()));
    let lines = badge_lines(badge, &row.pr_lines);
    let popup_anchor = anchor.clone();
    let url = badge.url.clone().filter(|_| !badge.opens_list);
    let control = h_flex()
        .id(gpui::SharedString::from(format!("pr-badge-{}", row.id)))
        .relative()
        .flex_shrink_0()
        .gap_1()
        .cursor_pointer()
        .child(
            canvas(move |bounds, _, _| anchor.set(bounds), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .child(Icon::new(pr_icon(badge)).size(px(12.)).text_color(tone))
        .child(div().text_color(muted).child(badge.text.clone()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            match &url {
                Some(url) => cx.open_url(url),
                None => on_list(cx),
            }
        });
    if lines.is_empty() {
        return control;
    }
    control.hoverable_tooltip(move |window, cx| {
        let room = f32::from(popup_anchor.get().top());
        let height = popup_height(lines.len(), room);
        let place = popup_offset(popup_anchor.get(), window.mouse_position(), height);
        let lines = lines.clone();
        let open = open.clone();
        cx.new(|_| PrPopup {
            lines,
            open,
            place,
            height,
        })
        .into()
    })
}

/// What `SidebarThreadTooltip` shows for one thread, resolved when the row is built.
#[derive(Clone)]
struct ThreadCard {
    title: String,
    project: Option<(Option<ProjectEntry>, String)>,
    environment: Option<(String, MachineKind)>,
    branch: Option<String>,
    provider: Option<CardProvider>,
    handed_off_from: Vec<String>,
    last_error: Option<LastError>,
    pr_lines: Vec<PrLine>,
}

#[derive(Clone)]
struct CardProvider {
    /// Without the chip unless the instance has an accent color, like `showBadge` on the web.
    mark: Mark,
    label: String,
}

impl ThreadCard {
    fn new(
        row: &ThreadRow,
        project: Option<&ProjectEntry>,
        provider: Option<&Mark>,
        catalog: Option<&Catalog>,
        environment: Option<(String, MachineKind)>,
    ) -> Self {
        let name = project_name(row, project);
        let model = catalog.map(|catalog| catalog.model_label(&row.provider_instance, &row.model));
        let provider = provider.zip(model).map(|(mark, model)| CardProvider {
            label: match &mark.badge {
                Some(_) => format!("{model} \u{b7} {}", mark.display_name),
                None => model,
            },
            mark: Mark {
                badge: mark.badge.clone().filter(|badge| badge.accent.is_some()),
                ..mark.clone()
            },
        });
        Self {
            title: row.title.clone(),
            project: (!name.is_empty()).then(|| (project.cloned(), name.to_owned())),
            environment,
            branch: row.branch.clone().filter(|branch| !branch.is_empty()),
            provider,
            handed_off_from: thread_card::previous_providers(
                &row.instance_history,
                &row.provider_instance,
                |id| {
                    catalog
                        .and_then(|catalog| catalog.instance(id))
                        .map(|mark| mark.display_name)
                },
            ),
            last_error: row.last_error,
            pr_lines: row.pr_lines.clone(),
        }
    }
}

/// GPUI places a tooltip at the pointer, so the card shifts itself to the trigger's right edge
/// (`side="right" align="start" sideOffset={4}`).
fn card_offset(anchor: Bounds<Pixels>, mouse: gpui::Point<Pixels>) -> gpui::Point<Pixels> {
    gpui::point(
        anchor.right() + px(4.) - (mouse.x + px(1.)),
        anchor.top() - (mouse.y + px(1.)),
    )
}

/// The web's `ThreadHoverCard` in a `ThreadHoverCardPopup`.
struct ThreadHoverCard {
    card: ThreadCard,
    place: gpui::Point<Pixels>,
}

impl Render for ThreadHoverCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let text = foreground.opacity(0.75);
        let card = &self.card;
        let row = |icon: AnyElement, label: AnyElement| {
            h_flex()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(icon)
                .child(label)
        };
        let label = |text_color: Hsla, content: String| {
            div()
                .min_w_0()
                .truncate()
                .text_color(text_color)
                .child(content)
                .into_any_element()
        };
        let glyph = |icon: Icons, color: Hsla| {
            Icon::new(icon)
                .size(px(12.))
                .flex_shrink_0()
                .text_color(color)
                .into_any_element()
        };
        let mut rows = v_flex().gap(px(6.)).pl(px(2.)).text_xs().text_color(muted);
        if let Some((entry, name)) = &card.project {
            rows = rows.child(row(
                project_badge(entry.as_ref(), 12., cx),
                label(text, name.clone()),
            ));
        }
        if let Some((name, machine)) = &card.environment {
            rows = rows.child(row(
                glyph(machine_icon(*machine), muted),
                label(text, name.clone()),
            ));
        }
        if let Some(branch) = &card.branch {
            rows = rows.child(row(
                glyph(Icons::GitBranch, muted),
                label(text, middle_truncate(branch, 40)),
            ));
        }
        if let Some(provider) = &card.provider {
            rows = rows.child(row(
                provider_mark(&provider.mark, 0.6, cx).into_any_element(),
                label(text, provider.label.clone()),
            ));
        }
        if !card.handed_off_from.is_empty() {
            rows = rows.child(row(
                glyph(Icons::ArrowRightLeft, muted),
                label(
                    text,
                    format!("Handed off from {}", card.handed_off_from.join(", ")),
                ),
            ));
        }
        if let Some(error) = card.last_error {
            let (color, message) = match error {
                LastError::UsageLimit => (
                    rgb(if dark { 0xfbbf24 } else { 0xb45309 }),
                    "Usage limit reached",
                ),
                LastError::Other => (
                    rgb(if dark { 0xf87171 } else { 0xdc2626 }),
                    "Error occurred",
                ),
            };
            let color: Hsla = color.into();
            rows = rows.child(row(
                glyph(Icons::CircleAlert, color),
                label(color, message.to_owned()),
            ));
        }
        let footer = (!card.pr_lines.is_empty()).then(|| {
            v_flex()
                .gap_1()
                .pt_2()
                .pl(px(2.))
                .border_t_1()
                .border_color(theme.border.opacity(0.6))
                .text_xs()
                .text_color(muted)
                .children(card.pr_lines.iter().map(|line| {
                    pr_line_row(
                        line,
                        theme.mono_font_family.clone(),
                        muted,
                        foreground,
                        dark,
                    )
                }))
        });
        div().relative().left(self.place.x).top(self.place.y).child(
            v_flex()
                .max_w(px(320.))
                .gap_2()
                .px(px(10.))
                .py(px(8.))
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_lg()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(foreground)
                        .child(card.title.clone()),
                )
                .child(rows)
                .children(footer),
        )
    }
}

/// The group's label, else the project's own title.
fn project_name<'a>(row: &'a ThreadRow, entry: Option<&'a ProjectEntry>) -> &'a str {
    entry.map_or(row.project.as_str(), |entry| entry.title.as_str())
}

/// What a row takes from its owner: the hover card's anchor and interactive PR badge.
struct RowParts {
    anchor: Rc<Cell<Bounds<Pixels>>>,
    pr_control: Option<gpui::Stateful<gpui::Div>>,
}

/// The web's card `SidebarThreadRow`, arranged by the user's `sidebarRowLayout`.
fn thread_row(
    row: &ThreadRow,
    project: Option<&ProjectEntry>,
    provider: Option<Mark>,
    environment: Option<(String, MachineKind)>,
    selected: bool,
    dom_id: String,
    sidebar_width: f32,
    layout: &sidebar_row_layout::Layout,
    running_terminals: usize,
    parts: RowParts,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let RowParts {
        anchor,
        mut pr_control,
    } = parts;
    let theme = cx.theme();
    let dark = theme.is_dark();
    let (muted, foreground) = (theme.muted_foreground, theme.foreground);
    let group = gpui::SharedString::from(format!("thread-{dom_id}"));
    let name = project_name(row, project);
    let provider_present = provider.is_some();
    let unread = row.unread && !selected;
    let unread_label = {
        let label = crate::localization::key("3289313a9cc92802");
        if label.is_empty() { tr("Done") } else { label }
    };
    let make_status = |group: &gpui::SharedString| {
        row.top.map(|top| {
            let color = top_status_color(top, dark).map_or(muted, |hex| rgb(hex).into());
            h_flex()
                .gap_1()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .group_hover(group.clone(), |style| style.invisible())
                .child(Icon::new(top_status_icon(top)).size_4())
                .child(tr(top.label()))
                .into_any_element()
        })
    };
    let make_unread = |group: &gpui::SharedString| {
        let selector = format!("row-unread-{}", row.id);
        h_flex()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .gap_1()
            .font_weight(FontWeight::MEDIUM)
            .text_color(gpui::rgb(0x3fb950))
            .group_hover(group.clone(), |style| style.invisible())
            .child(Icon::new(Icons::Check).size_4())
            .child(unread_label.clone())
            .into_any_element()
    };
    let actions = h_flex()
        .absolute()
        .top_0()
        .right_0()
        .h_full()
        .invisible()
        .group_hover(group.clone(), |style| style.visible())
        .child(
            card_action("snooze", "Snooze thread", muted, foreground)
                .child(Icon::new(Icons::Clock).size(px(12.))),
        )
        .child(
            card_action("settle", "Settle thread", muted, foreground)
                .child(Icon::new(Icons::Check).size(px(14.)))
                .child("Settle"),
        );
    let has_content = |token: &RowToken| match token.id {
        RowItem::Title | RowItem::Time | RowItem::Spacer => true,
        RowItem::ProjectIcon => project.is_some(),
        RowItem::ProjectName => !name.is_empty(),
        RowItem::Environment => environment.is_some(),
        RowItem::Branch => row
            .branch
            .as_deref()
            .is_some_and(|branch| !branch.is_empty()),
        RowItem::PullRequest => row.pr.is_some(),
        RowItem::Agents => provider_present,
        RowItem::Terminals => running_terminals > 0,
        RowItem::Issues => !row.issues.is_empty(),
        RowItem::Subagents => row.running_subagents > 0,
    };
    let lines = sidebar_row_layout::resolve_lines(layout, has_content);
    let title_line = lines.title_line(layout);
    let title_wrapped = layout
        .line(title_line)
        .iter()
        .any(|token| token.id == RowItem::Title && token.form == Some(RowForm::Wrap));
    let time_present = RowLine::VISIBLE.into_iter().any(|line| {
        lines
            .line(line)
            .is_some_and(|tokens| tokens.iter().any(|token| token.id == RowItem::Time))
    });
    let branch_room = branch_budget(
        sidebar_width,
        row.worktree,
        row.pr.as_ref(),
        provider_present,
    );
    let mut render_token = |token: &RowToken| -> Option<AnyElement> {
        match token.id {
            RowItem::Title => {
                let title = div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(foreground)
                    .child(row.title.clone());
                Some(if token.form == Some(RowForm::Wrap) {
                    title.line_clamp(2).h(px(40.)).into_any_element()
                } else {
                    title
                        .truncate()
                        .h(px(sidebar_row_layout::line_height(title_line, title_line)))
                        .into_any_element()
                })
            }
            RowItem::ProjectIcon => Some(project_badge(project, 16., cx)),
            RowItem::ProjectName => Some(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(name.to_owned())
                    .into_any_element(),
            ),
            RowItem::Environment => {
                let (label, machine) = environment.as_ref()?;
                let icon = machine_icon(*machine);
                let item = h_flex()
                    .id(format!("row-environment-{}", row.id))
                    .gap_1()
                    .flex_shrink_0()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(icon).size(px(14.)));
                Some(if token.form == Some(RowForm::Compact) {
                    item.tooltip(tooltip(label.clone())).into_any_element()
                } else {
                    item.child(div().truncate().child(label.clone()))
                        .into_any_element()
                })
            }
            RowItem::Branch => {
                let branch = row.branch.as_deref().filter(|branch| !branch.is_empty())?;
                let icon = if row.worktree {
                    Icons::FolderGit2
                } else {
                    Icons::GitBranch
                };
                let item = h_flex()
                    .id(format!("row-branch-{}", row.id))
                    .gap_1()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(icon).size(px(14.)));
                Some(if token.form == Some(RowForm::Compact) {
                    item.tooltip(tooltip(branch.to_owned())).into_any_element()
                } else {
                    item.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(middle_truncate(branch, branch_room)),
                    )
                    .into_any_element()
                })
            }
            RowItem::PullRequest => pr_control.take().map(|control| control.into_any_element()),
            RowItem::Agents => provider
                .as_ref()
                .map(|mark| provider_mark(mark, 0.6, cx).into_any_element()),
            RowItem::Time => {
                if let Some(status) = make_status(&group) {
                    return Some(status);
                }
                if unread {
                    return Some(make_unread(&group));
                }
                let updated = row.updated_at_ms?;
                Some(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted)
                        .child(crate::pull_request::relative_age(
                            updated,
                            crate::auth::now_ms() as i64,
                        ))
                        .into_any_element(),
                )
            }
            RowItem::Terminals => Some(
                h_flex()
                    .id(format!("row-terminals-{}", row.id))
                    .debug_selector({
                        let id = format!("row-terminals-{}", row.id);
                        move || id.clone()
                    })
                    .gap_1()
                    .flex_shrink_0()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(Icons::Terminal).size(px(14.)))
                    .child(running_terminals.to_string())
                    .tooltip(tooltip(format!(
                        "{running_terminals} terminal processes running"
                    )))
                    .into_any_element(),
            ),
            RowItem::Issues => {
                let first = row.issues.first()?;
                let label = if row.issues.len() == 1 {
                    first.key.trim_start_matches('#').to_owned()
                } else {
                    format!("+{}", row.issues.len())
                };
                let details = row
                    .issues
                    .iter()
                    .map(|issue| format!("{}: {}", issue.key, issue.title))
                    .collect::<Vec<_>>()
                    .join("\n");
                Some(
                    h_flex()
                        .id(format!("row-issues-{}", row.id))
                        .debug_selector({
                            let id = format!("row-issues-{}", row.id);
                            move || id.clone()
                        })
                        .gap_1()
                        .flex_shrink_0()
                        .items_center()
                        .text_xs()
                        .text_color(muted)
                        .child(Icon::new(Icons::Ticket).size(px(14.)))
                        .child(label)
                        .tooltip(tooltip(details))
                        .into_any_element(),
                )
            }
            RowItem::Subagents => Some(
                h_flex()
                    .id(format!("row-subagents-{}", row.id))
                    .debug_selector({
                        let id = format!("row-subagents-{}", row.id);
                        move || id.clone()
                    })
                    .gap_1()
                    .flex_shrink_0()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(Icons::Bot).size(px(14.)))
                    .child(row.running_subagents.to_string())
                    .tooltip(tooltip(format!(
                        "{} subagents running",
                        row.running_subagents
                    )))
                    .into_any_element(),
            ),
            RowItem::Spacer => Some(div().flex_1().min_w_0().into_any_element()),
        }
    };
    let card_height = sidebar_row_layout::card_height(layout, &lines);
    let mut rendered_lines: Vec<AnyElement> = Vec::new();
    for line in RowLine::VISIBLE {
        let Some(tokens) = lines.line(line) else {
            continue;
        };
        let height = sidebar_row_layout::line_height(line, title_line)
            + if title_wrapped && line == title_line {
                20.
            } else {
                0.
            };
        let mut rendered = h_flex()
            .h(px(height))
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.));
        for token in tokens {
            if let Some(token) = render_token(token) {
                rendered = rendered.child(token);
            }
        }
        if line == RowLine::Top && !time_present {
            if let Some(status) = make_status(&group) {
                rendered = rendered.child(div().ml_auto().child(status));
            } else if unread {
                rendered = rendered.child(div().ml_auto().child(make_unread(&group)));
            }
        }
        rendered_lines.push(rendered.into_any_element());
    }
    div()
        .id(dom_id.clone())
        .debug_selector({
            let id = dom_id.clone();
            move || id.clone()
        })
        .group(group)
        .h(px(card_height + 4.))
        .w_full()
        .py(px(2.))
        .cursor_pointer()
        .child(
            v_flex()
                .h(px(card_height))
                .w_full()
                .overflow_hidden()
                .px(px(10.))
                .py_2()
                .rounded_md()
                .when(selected, |card| card.bg(theme.list_active))
                .when(!selected, |card| {
                    card.hover(|style| style.bg(theme.list_hover))
                })
                // Where the hover card anchors: the web's popup sits at this card's right edge.
                .child(
                    canvas(move |bounds, _, _| anchor.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .children(rendered_lines)
                .child(actions),
        )
}

/// Rows that streamed keep their measured height; only the changed tail is remeasured.
fn reconcile_transcript(
    list: &mut ListState,
    previous: Option<&Result<Vec<Entry>, String>>,
    result: &Result<Vec<Entry>, String>,
) {
    let count = |result: &Result<Vec<Entry>, String>| result.as_ref().map_or(0, Vec::len);
    match previous {
        Some(previous) => {
            let same = match (previous, result) {
                (Ok(old), Ok(new)) => old.iter().zip(new).take_while(|(a, b)| a == b).count(),
                _ => 0,
            };
            let (old, new) = (count(previous), count(result));
            // The old last row loses the composer reserve when rows arrive after it.
            let same = if same == old && new > old {
                same.saturating_sub(1)
            } else {
                same
            };
            list.splice(same..old, new - same);
        }
        None => {
            list.reset(count(result));
            list.set_follow_mode(FollowMode::Tail);
        }
    }
}

impl Render for MainView {
    #[allow(refining_impl_trait)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(index) = self.popout_index_for_window(window) {
            return self.render_popout(index, window, cx);
        }
        if window.window_handle().window_id() != self.notification_window.window_id() {
            // `open_thread_popout` opens the native window before its entry lands; keep that
            // first frame blank instead of drawing the main window into it.
            return div()
                .size_full()
                .bg(cx.theme().background)
                .into_any_element();
        }
        if std::mem::take(&mut self.clear_composer) {
            self.composer
                .update(cx, |composer, cx| composer.set_value("", window, cx));
        }
        let width = f32::from(window.viewport_size().width);
        let narrow = is_narrow(width);
        let docked = self.sidebar_open && !narrow;
        let sidebar_width = clamp_sidebar_width(self.sidebar_width, self.brand_width.get(), width);
        let overlay = narrow && self.sidebar_overlay_open;
        let container = width - if docked { sidebar_width } else { 0. };
        self.preview_sheet = right_panel::is_sheet(width);
        self.sync_browser_views(window, cx);
        let panel = self.right_panel(width, container, cx);
        let close_confirm = self.close_confirm_dialog(window, cx);
        self.main_width.set(container - panel.docked_width);
        v_flex()
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .when(overlay, |root| root.key_context(OVERLAY_CONTEXT))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                this.toggle_sidebar(narrow_window(window), cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleDictation, window, cx| {
                this.toggle_dictation(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &DismissSidebar, _, cx| this.close_sidebar_overlay(cx)),
            )
            .on_action(cx.listener(|this, _: &OpenPermissions, _, cx| this.open_permissions(cx)))
            .on_action(
                cx.listener(|this, _: &OpenWorkspace, window, cx| this.open_workspace(window, cx)),
            )
            .on_action(cx.listener(|this, _: &UsePreviousWorktree, window, cx| {
                this.use_previous_worktree(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleDetails, _, cx| this.toggle_details(cx)))
            .on_action(cx.listener(|this, _: &OpenUsage, window, cx| {
                this.usage.update(cx, |usage, cx| usage.open(window, cx));
            }))
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleRightPanel, _, cx| this.toggle_right_panel(cx)))
            .on_action(
                cx.listener(|this, _: &ToggleTerminal, window, cx| {
                    this.toggle_terminal(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &SplitTerminal, window, cx| {
                this.add_terminal(Placement::Split { vertical: false }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SplitTerminalVertical, window, cx| {
                this.add_terminal(Placement::Split { vertical: true }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| {
                this.add_terminal(Placement::New, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseTerminal, window, cx| {
                let active = this.active_terminal().map(|(_, t)| t.active.clone());
                if let Some(active) = active {
                    this.request_close(active, window, cx)
                }
            }))
            .on_action(
                cx.listener(|this, _: &OpenFavoriteEditor, _, cx| this.open_favorite_editor(cx)),
            )
            .on_action(cx.listener(|this, _: &NewThread, _, cx| this.new_thread(cx)))
            .on_action(cx.listener(|this, _: &NewScratchThread, _, cx| this.new_scratch_thread(cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_back(cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go_forward(cx)))
            .when(docked, |root| {
                root.child(self.sidebar_surface(sidebar_width, cx))
            })
            .child(self.top_bar(narrow, sidebar_width, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .when(docked, |row| {
                        row.child(self.sidebar(sidebar_width, window, cx))
                    })
                    .child(self.main_area(f32::from(window.viewport_size().height), cx))
                    .children(panel.column),
            )
            .children(panel.rail)
            .children(panel.sheet)
            .when(docked, |root| {
                root.child(self.sidebar_rail(sidebar_width, cx))
            })
            .when(overlay, |root| {
                root.child(self.sidebar_drawer(overlay_width(width), window, cx))
            })
            .child(self.usage.clone())
            .child(self.add_to_machine.clone())
            .child(self.project_source.clone())
            .child(self.settings.clone())
            .child(self.welcome.clone())
            .children(close_confirm)
            .children(self.group_dialog_view(cx))
            .child(self.toasts.clone())
            .into_any_element()
    }
}

/// `dropdown-glass`'s `1px solid` edge: `--contrast-foreground` at 10%. GPUI has no backdrop blur,
/// so the fill takes the web's no-blur fallback, a solid `--popover` (index.css `@supports not`).
pub(crate) fn dropdown_glass_edge(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        gpui::white().opacity(0.1)
    } else {
        gpui::black().opacity(0.1)
    }
}

/// The web's `--chat-composer-outline`: white at 5% in dark, black at 8% in light.
fn composer_outline(dark: bool) -> Hsla {
    if dark {
        gpui::white().opacity(0.05)
    } else {
        gpui::black().opacity(0.08)
    }
}

/// The web's `--chat-composer-glass-surface` (`--surface-raised` in dark, neutral-950 mixed 97% with
/// white; `--card` in light), painted opaque as the web does where backdrop blur is unsupported,
/// since GPUI has no per-element backdrop blur and 80% over the timeline leaves text legible.
fn composer_surface(dark: bool) -> Hsla {
    if dark {
        gpui::rgb(0x111111).into()
    } else {
        gpui::white()
    }
}

fn sandbox_thread_url(base: &str, environment: &str, thread: &str) -> Option<url::Url> {
    let mut url = url::Url::parse(base).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    url.path_segments_mut()
        .ok()?
        .clear()
        .push(environment)
        .push(thread);
    Some(url)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::status::{RelatedThread, RelationshipKind, ThreadIssue};

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked_with_frame();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked_with_frame();
        draw(cx);
    }

    pub(super) fn view(
        cx: &mut gpui::TestAppContext,
        status: Status,
    ) -> (
        Entity<MainView>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(1100.), px(780.)));
            MainView::new(status, actions, window, cx)
        });
        (view, calls, cx)
    }

    pub(super) fn connected(shell: ShellView) -> Status {
        Status::Connected {
            label: "Primary".to_owned(),
            machine: MachineKind::Desktop,
            can_pin: true,
            environment_id: "primary-real".to_owned(),
            shell: Some(shell),
        }
    }

    fn preview_view(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<MainView>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        let mut first = row("first");
        first.worktree_path = Some("/synthetic/first".into());
        let mut second = row("second");
        second.worktree_path = Some("/synthetic/second".into());
        let (view, calls, mut cx) = view(
            cx,
            connected(ShellView {
                projects: 2,
                threads: 2,
                rows: vec![first, second],
                project_entries: vec![entry("first", false), entry("second", false)],
                ..ShellView::default()
            }),
        );
        cx.update(|_, cx| view.update(cx, |this, cx| this.open_thread(Some("first".into()), cx)));
        set_preview_preference(&view, &mut cx, true);
        (view, calls, cx)
    }

    fn set_preview_preference(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        enabled: bool,
    ) {
        let settings = crate::settings_browser::BrowserSettings::parse(
            &serde_json::json!({"browserAutoShowFloatingPreview": enabled}).to_string(),
        )
        .unwrap();
        cx.update(|_, cx| {
            view.read(cx)
                .settings
                .clone()
                .update(cx, |settings_view, cx| {
                    settings_view.set_browser_settings_for_test(settings, cx);
                })
        });
    }

    fn preview_status(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
        update: crate::preview::Update,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Preview {
                        environment: environment.into(),
                        update: Box::new(update),
                    },
                    cx,
                );
            })
        });
        draw(cx);
    }

    fn browser_event(
        revision: u64,
        reveal: &str,
        force: bool,
        idle: bool,
    ) -> crate::preview::Update {
        let nav = if idle {
            serde_json::json!({"_tag": "Idle"})
        } else {
            serde_json::json!({"_tag": "Success", "title": "Synthetic page", "url": "https://example.invalid"})
        };
        crate::preview::Update::BrowserEvent(serde_json::from_value(serde_json::json!({
            "type": "opened", "threadId": "first", "tabId": "tab-1",
            "revision": revision, "serverEpoch": "epoch-1",
            "snapshot": {
                "threadId": "first", "tabId": "tab-1", "runtime": "server",
                "reveal": true, "revealRequest": {"id": reveal, "force": force}, "navStatus": nav,
            }
        })).unwrap())
    }

    fn desktop_browser_event(revision: u64, reveal: &str) -> crate::preview::Update {
        crate::preview::Update::BrowserEvent(
            serde_json::from_value(serde_json::json!({
                "type": "opened", "threadId": "first", "tabId": "desktop-tab",
                "revision": revision, "serverEpoch": "epoch-desktop",
                "snapshot": {
                    "threadId": "first", "tabId": "desktop-tab", "runtime": "desktop",
                    "reveal": true, "revealRequest": {"id": reveal, "force": false},
                    "navStatus": {"_tag": "Success", "title": "Desktop page", "url": "http://localhost:4132/start"}
                }
            }))
            .unwrap(),
        )
    }

    fn browser_feed(
        calls: &async_channel::Receiver<Action>,
        environment: &str,
    ) -> crate::preview_stream::Feed {
        browser_subscription(calls, environment).0
    }

    fn browser_subscription(
        calls: &async_channel::Receiver<Action>,
        environment: &str,
    ) -> (crate::preview_stream::Feed, bool) {
        while let Ok(action) = calls.try_recv() {
            if let Action::ViewBrowserPreview {
                environment_id,
                thread_id,
                tab_id,
                interactive,
                feed,
            } = action
            {
                assert_eq!(environment_id, environment);
                assert_eq!(thread_id, "first");
                assert_eq!(tab_id, "tab-1");
                return (feed, interactive);
            }
        }
        panic!("expected a preview subscription on the owning connection");
    }

    fn device_feed(
        calls: &async_channel::Receiver<Action>,
        environment: &str,
    ) -> crate::preview_stream::Feed {
        while let Ok(action) = calls.try_recv() {
            if let Action::ViewDevicePreview {
                environment_id,
                device_id,
                feed,
                ..
            } = action
            {
                assert_eq!(environment_id, environment);
                assert_eq!(device_id, "device");
                return feed;
            }
        }
        panic!("expected a device preview subscription on the owning connection");
    }

    #[gpui::test]
    fn preview_browser_frames_follow_native_docking_and_the_owner(cx: &mut gpui::TestAppContext) {
        use crate::preview_stream::{View, synthetic_frame};

        let (view, calls, ref mut cx) = preview_view(cx);
        preview_status(
            &view,
            cx,
            "primary-real",
            browser_event(1, "primary", false, false),
        );
        let primary = browser_feed(&calls, "primary-real");
        primary.publish(synthetic_frame());
        draw(cx);
        assert!(cx.debug_bounds("floating-browser-frame").is_some());

        click(cx, "dock-floating-preview");
        assert!(cx.debug_bounds("floating-browser-frame").is_none());
        assert!(cx.debug_bounds("docked-browser-frame").is_some());
        assert!(
            !std::iter::from_fn(|| calls.try_recv().ok())
                .any(|call| matches!(call, Action::ViewBrowserPreview { .. }))
        );

        primary.publish(View::Ended("Browser preview access was denied."));
        draw(cx);
        assert!(cx.debug_bounds("docked-browser-frame").is_none());

        let (linked_sender, linked) = async_channel::unbounded();
        let environment = "linked-browser-frame-owner";
        crate::environments::set_sender_for_test(environment, Some(linked_sender));
        synthetic_linked(
            &view,
            cx,
            environment,
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target(environment, "first", window, cx)
            });
        });
        preview_status(
            &view,
            cx,
            environment,
            browser_event(1, "linked", false, false),
        );
        let owner = browser_feed(&linked, environment);
        assert!(
            !std::iter::from_fn(|| calls.try_recv().ok())
                .any(|call| matches!(call, Action::ViewBrowserPreview { .. }))
        );

        primary.publish(synthetic_frame());
        draw(cx);
        assert!(cx.debug_bounds("floating-browser-frame").is_none());
        assert!(cx.debug_bounds("docked-browser-frame").is_none());
        owner.publish(synthetic_frame());
        draw(cx);
        assert!(cx.debug_bounds("floating-browser-frame").is_some());

        drop(owner);
        draw(cx);
        assert!(cx.debug_bounds("floating-browser-frame").is_none());
        preview_status(&view, cx, environment, crate::preview::Update::BrowserReset);
        assert!(cx.debug_bounds("floating-preview").is_none());
        preview_status(
            &view,
            cx,
            environment,
            browser_event(1, "after-reconnect", false, false),
        );
        let owner = browser_feed(&linked, environment);
        owner.publish(synthetic_frame());
        draw(cx);
        assert!(cx.debug_bounds("floating-browser-frame").is_some());

        preview_status(
            &view,
            cx,
            environment,
            crate::preview::Update::BrowserEvent(
                serde_json::from_value(serde_json::json!({
                    "type": "closed", "threadId": "first", "tabId": "tab-1",
                    "revision": 2, "serverEpoch": "epoch-1"
                }))
                .unwrap(),
            ),
        );
        owner.publish(synthetic_frame());
        draw(cx);
        assert!(cx.debug_bounds("floating-browser-frame").is_none());
        crate::environments::set_sender_for_test(environment, None);
    }

    #[gpui::test]
    fn preview_browser_reveal_dismiss_dock_and_panel_close_use_the_native_controls(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, _, ref mut cx) = preview_view(cx);
        let event = |view: &_, cx: &mut _, revision, reveal| {
            preview_status(
                view,
                cx,
                "primary-real",
                browser_event(revision, reveal, false, false),
            )
        };
        event(&view, cx, 1, "reveal-1");
        assert!(cx.debug_bounds("floating-preview").is_some());
        click(cx, "close-floating-preview");
        event(&view, cx, 2, "reveal-1");
        assert!(cx.debug_bounds("floating-preview").is_none());
        event(&view, cx, 3, "reveal-2");
        click(cx, "dock-floating-preview");
        assert!(cx.debug_bounds("floating-preview").is_none());
        assert!(cx.debug_bounds("right-panel").is_some());
        click(cx, "toggle-right-panel");
        assert!(cx.debug_bounds("right-panel").is_none());
        click(cx, "dock-floating-preview");
        set_preview_preference(&view, cx, false);
        click(cx, "toggle-right-panel");
        assert!(cx.debug_bounds("floating-preview").is_none());
        assert!(cx.debug_bounds("right-panel").is_none());
        preview_status(
            &view,
            cx,
            "primary-real",
            browser_event(4, "forced", true, false),
        );
        assert!(cx.debug_bounds("right-panel").is_some());
    }

    #[gpui::test]
    fn preview_browser_idle_close_and_thread_environment_changes_do_not_leak_the_float(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, _calls, ref mut cx) = preview_view(cx);
        preview_status(
            &view,
            cx,
            "another",
            browser_event(1, "other", false, false),
        );
        assert!(cx.debug_bounds("floating-preview").is_none());
        preview_status(
            &view,
            cx,
            "primary-real",
            browser_event(1, "idle", false, true),
        );
        click(cx, "dock-floating-preview");
        click(cx, "toggle-right-panel");
        assert!(cx.debug_bounds("floating-preview").is_none());

        preview_status(
            &view,
            cx,
            "primary-real",
            browser_event(2, "loaded", false, false),
        );
        assert!(cx.debug_bounds("floating-preview").is_some());
        cx.update(|_, cx| view.update(cx, |this, cx| this.open_thread(Some("second".into()), cx)));
        draw(cx);
        assert!(cx.debug_bounds("floating-preview").is_none());
        cx.update(|_, cx| view.update(cx, |this, cx| this.open_thread(Some("first".into()), cx)));
        draw(cx);
        assert!(cx.debug_bounds("floating-preview").is_some());

        preview_status(
            &view,
            cx,
            "primary-real",
            crate::preview::Update::BrowserEvent(
                serde_json::from_value(serde_json::json!({
                    "type": "closed", "threadId": "first", "tabId": "tab-1",
                    "revision": 3, "serverEpoch": "epoch-1",
                }))
                .unwrap(),
            ),
        );
        assert!(cx.debug_bounds("floating-preview").is_none());
    }

    fn device_state(opened_at: Option<&str>) -> crate::preview::Update {
        let sessions: Vec<_> = opened_at.into_iter().map(|opened_at| serde_json::json!({
            "hostId": "host", "deviceId": "device", "threadId": "first", "openedAt": opened_at,
        })).collect();
        crate::preview::Update::Devices(
            serde_json::from_value(serde_json::json!({
                "devices": [{"hostId": "host", "id": "device", "name": "Synthetic device"}],
                "sessions": sessions,
            }))
            .unwrap(),
        )
    }

    #[gpui::test]
    fn preview_device_open_and_end_follow_snapshots_and_the_current_preference(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, _calls, ref mut cx) = preview_view(cx);
        preview_status(&view, cx, "primary-real", device_state(Some("baseline")));
        assert!(cx.debug_bounds("floating-preview").is_none());
        assert!(cx.debug_bounds("right-panel").is_none());

        preview_status(&view, cx, "primary-real", device_state(Some("first-open")));
        click(cx, "close-floating-preview");
        preview_status(&view, cx, "primary-real", device_state(Some("first-open")));
        assert!(cx.debug_bounds("floating-preview").is_none());

        preview_status(&view, cx, "primary-real", device_state(Some("reopen")));
        click(cx, "dock-floating-preview");
        click(cx, "toggle-right-panel");
        assert!(cx.debug_bounds("floating-preview").is_some());
        preview_status(&view, cx, "primary-real", device_state(None));
        assert!(cx.debug_bounds("floating-preview").is_none());

        set_preview_preference(&view, cx, false);
        preview_status(&view, cx, "primary-real", device_state(Some("panel")));
        assert!(cx.debug_bounds("right-panel").is_some());
        click(cx, "toggle-right-panel");
        assert!(cx.debug_bounds("floating-preview").is_none());
        assert!(cx.debug_bounds("right-panel").is_none());
    }

    #[gpui::test]
    fn preview_desktop_browser_reveal_is_a_native_surface_without_a_server_stream(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, calls, ref mut cx) = preview_view(cx);
        preview_status(
            &view,
            cx,
            "primary-real",
            desktop_browser_event(1, "desktop-reveal"),
        );
        assert!(cx.debug_bounds("floating-preview").is_some());
        assert!(cx.debug_bounds("floating-browser-frame").is_none());
        assert!(
            !std::iter::from_fn(|| calls.try_recv().ok())
                .any(|call| matches!(call, Action::ViewBrowserPreview { .. }))
        );
    }

    #[gpui::test]
    #[cfg(target_os = "macos")]
    fn preview_desktop_browser_managed_local_view_docks_and_closes_on_permission_loss(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, calls, ref mut cx) = preview_view(cx);
        cx.update(|_, cx| view.update(cx, |this, _| this.browser_views.managed_primary = true));
        grant_preview_operate(&view, cx, "primary-real");
        let event = serde_json::json!({
            "type": "opened", "threadId": "first", "tabId": "legacy",
            "revision": 1, "serverEpoch": "e",
            "snapshot": {
                "threadId": "first", "tabId": "legacy", "reveal": true,
                "navStatus": {"_tag": "Loading", "title": "Page", "url": "http://localhost:4132/start"}
            }
        });
        preview_status(
            &view,
            cx,
            "primary-real",
            crate::preview::Update::BrowserEvent(serde_json::from_value(event.clone()).unwrap()),
        );
        assert!(cx.debug_bounds("floating-desktop-open").is_some());
        click(cx, "floating-desktop-open");
        assert!(
            cx.debug_bounds("floating-desktop-webview")
                .unwrap()
                .size
                .height
                > px(0.)
        );
        click(cx, "dock-floating-preview");
        assert!(
            cx.debug_bounds("docked-desktop-webview")
                .unwrap()
                .size
                .height
                > px(0.)
        );
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.session_permissions.remove("primary-real");
                this.sync_preview_input_gates();
                cx.notify();
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("docked-desktop-webview").is_none());
        assert!(cx.debug_bounds("docked-desktop-open").is_none());
        grant_preview_operate(&view, cx, "primary-real");
        for (index, url) in [
            "file:///tmp/page",
            "https://user@example.invalid/",
            "javascript:void(0)",
            "https://example.invalid/\n",
        ]
        .iter()
        .enumerate()
        {
            let mut invalid = event.clone();
            invalid["revision"] = (index + 2).into();
            invalid["snapshot"]["navStatus"]["url"] = (*url).into();
            preview_status(
                &view,
                cx,
                "primary-real",
                crate::preview::Update::BrowserEvent(serde_json::from_value(invalid).unwrap()),
            );
            assert!(cx.debug_bounds("docked-desktop-open").is_none());
        }
        assert!(
            !std::iter::from_fn(|| calls.try_recv().ok()).any(|action| matches!(
                action,
                Action::ViewBrowserPreview { .. }
                    | Action::Call {
                        call: Call::OpenPreview,
                        ..
                    }
            ))
        );
    }

    #[cfg(unix)]
    #[gpui::test]
    fn preview_desktop_tunnel_requires_the_linked_owner_and_stops_on_revocation(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary, ref mut cx) = preview_view(cx);
        let owner = "desktop-tunnel-linked";
        let (sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test(owner, Some(sender));
        synthetic_linked(
            &view,
            cx,
            owner,
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target(owner, "first", window, cx)
            })
        });
        grant_preview_operate(&view, cx, owner);
        let configure = |enabled, terminal, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                view.update(cx, |this, cx| {
                    let mut grants = vec![
                        "orchestration:read".to_owned(),
                        "preview:operate".to_owned(),
                    ];
                    if terminal {
                        grants.push("terminal:operate".to_owned());
                    }
                    this.session_permissions.insert(
                        owner.into(),
                        PermissionState::Known(
                            crate::permissions::SessionGrants::from_permissions(grants),
                        ),
                    );
                    this.sync_preview_input_gates();
                    let catalog = Catalog::decode(serde_json::json!({
                        "environment":{"capabilities":{"previewTunnelSetting":true}},
                        "settings":{"enablePreviewTunnel":enabled}, "providers":[]
                    }))
                    .unwrap();
                    this.set_status(
                        Status::EnvironmentProviders {
                            environment: owner.into(),
                            catalog: Box::new(catalog),
                        },
                        cx,
                    );
                    cx.notify();
                })
            });
            draw(cx);
        };
        preview_status(&view, cx, owner, desktop_browser_event(1, "linked-tunnel"));
        configure(true, false, cx);
        assert!(cx.debug_bounds("floating-desktop-tunnel").is_none());
        configure(false, true, cx);
        assert!(cx.debug_bounds("floating-desktop-tunnel").is_none());
        configure(true, true, cx);
        drain(&linked);
        drain(&primary);
        assert!(cx.debug_bounds("floating-desktop-tunnel").is_some());
        click(cx, "floating-desktop-tunnel");
        assert!(primary.try_recv().is_err());
        let Action::ViewTunneledPreview {
            environment_id,
            thread_id,
            tab_id,
            page,
            feed,
        } = linked.try_recv().unwrap()
        else {
            panic!("expected the linked tunnel")
        };
        assert_eq!(environment_id, owner);
        assert_eq!(thread_id, "first");
        assert_eq!(tab_id, "desktop-tab");
        assert_eq!(
            page.validated().unwrap().as_str(),
            "http://localhost:4132/start"
        );
        feed.publish(crate::preview_stream::synthetic_frame());
        draw(cx);
        assert!(cx.debug_bounds("floating-browser-frame").is_some());
        click(cx, "dock-floating-preview");
        assert!(cx.debug_bounds("docked-browser-frame").is_some());
        assert!(linked.try_recv().is_err());
        feed.publish(crate::preview_stream::View::Ended("Tunnel unavailable."));
        draw(cx);
        click(cx, "docked-desktop-tunnel");
        let Action::ViewTunneledPreview { feed: retry, .. } = linked.try_recv().unwrap() else {
            panic!("expected retry")
        };
        retry.publish(crate::preview_stream::synthetic_frame());
        draw(cx);
        assert!(cx.debug_bounds("docked-browser-frame").is_some());
        configure(true, false, cx);
        assert!(cx.debug_bounds("docked-browser-frame").is_none());
        assert!(cx.debug_bounds("docked-desktop-tunnel").is_none());
        assert!(futures_util::FutureExt::now_or_never(retry.closed()).is_some());
        assert!(primary.try_recv().is_err());
        crate::environments::set_sender_for_test(owner, None);
    }

    #[gpui::test]
    fn preview_desktop_browser_remote_opens_only_on_its_own_server(cx: &mut gpui::TestAppContext) {
        let (view, primary, ref mut cx) = preview_view(cx);
        let owner = "desktop-linked";
        let (sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test(owner, Some(sender));
        synthetic_linked(
            &view,
            cx,
            owner,
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.browser_views.managed_primary = true;
                this.open_thread_target(owner, "first", window, cx);
            })
        });
        preview_status(&view, cx, owner, desktop_browser_event(1, "linked"));
        assert!(cx.debug_bounds("floating-desktop-open").is_none());
        grant_preview_operate(&view, cx, owner);
        draw(cx);
        assert!(cx.debug_bounds("floating-desktop-open").is_none());
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                let catalog = Catalog::decode(serde_json::json!({
                    "environment": {"capabilities": {"serverBrowser": true}}, "providers": []
                }))
                .unwrap();
                this.set_status(
                    Status::EnvironmentProviders {
                        environment: owner.into(),
                        catalog: Box::new(catalog),
                    },
                    cx,
                );
            })
        });
        draw(cx);
        drain(&linked);
        drain(&primary);
        assert!(cx.debug_bounds("floating-desktop-open").is_some());
        click(cx, "floating-desktop-open");
        let Action::Call {
            token,
            call: Call::OpenPreview,
            payload,
        } = linked.try_recv().unwrap()
        else {
            panic!("expected server preview")
        };
        assert_eq!(
            payload,
            serde_json::json!({"threadId":"first","url":"http://localhost:4132/start","runtime":"server"})
        );
        assert!(cx.debug_bounds("floating-desktop-webview").is_none());
        assert!(cx.debug_bounds("floating-desktop-open").is_none());
        let reply = CallEvent::Done(serde_json::json!({
            "threadId":"first", "tabId":"tab-1", "runtime":"server",
            "navStatus":{"_tag":"Loading","title":"Page"}
        }));
        click(cx, "close-floating-preview");
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Call {
                        token,
                        event: reply.clone(),
                    },
                    cx,
                )
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("right-panel").is_none());
        assert!(linked.try_recv().is_err());
        preview_status(&view, cx, owner, desktop_browser_event(2, "again"));
        click(cx, "floating-desktop-open");
        let Action::Call {
            token,
            call: Call::OpenPreview,
            ..
        } = linked.try_recv().unwrap()
        else {
            panic!("expected retry")
        };
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Call {
                        token,
                        event: reply,
                    },
                    cx,
                )
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("right-panel").is_some());
        assert!(cx.debug_bounds("floating-preview").is_none());
        let _feed = browser_feed(&linked, owner);
        assert!(primary.try_recv().is_err());
        crate::environments::set_sender_for_test(owner, None);
    }

    #[gpui::test]
    fn preview_device_video_frames_use_the_owning_environment_and_dock(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::preview_stream::synthetic_frame;

        let (view, calls, ref mut cx) = preview_view(cx);
        preview_status(&view, cx, "primary-real", device_state(Some("baseline")));
        preview_status(&view, cx, "primary-real", device_state(Some("video-open")));
        let feed = device_feed(&calls, "primary-real");
        feed.publish(synthetic_frame());
        draw(cx);
        assert!(cx.debug_bounds("floating-device-frame").is_some());
        click(cx, "dock-floating-preview");
        assert!(cx.debug_bounds("docked-device-frame").is_some());
    }

    #[gpui::test]
    fn preview_browser_control_requires_the_preview_operate_scope(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = preview_view(cx);
        let can_operate = cx.update(|_, cx| {
            let view = view.read(cx);
            view.browser_can_operate("primary-real")
        });
        assert!(!can_operate);
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.session_permissions.insert(
                    "primary-real".to_owned(),
                    PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
                        vec![
                            "orchestration:read".to_owned(),
                            "preview:operate".to_owned(),
                        ],
                    )),
                );
            });
        });
        let can_operate = cx.update(|_, cx| {
            let view = view.read(cx);
            view.browser_can_operate("primary-real")
        });
        assert!(can_operate);
        preview_status(
            &view,
            cx,
            "primary-real",
            browser_event(1, "operate", false, false),
        );
        let floating = cx.update(|_, cx| {
            let view = view.read(cx);
            view.current_previews()
                .and_then(crate::preview::ThreadPreviews::floating)
                .cloned()
        });
        assert!(matches!(floating, Some(crate::preview::Source::Browser(_))));
        let (_feed, interactive) = browser_subscription(&calls, "primary-real");
        assert!(interactive);
    }

    fn grant_preview_operate(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.session_permissions.insert(
                    environment.to_owned(),
                    PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
                        vec![
                            "orchestration:read".to_owned(),
                            "preview:operate".to_owned(),
                        ],
                    )),
                );
                cx.notify();
            });
        });
    }

    #[gpui::test]
    fn preview_browser_input_forwards_pointer_scroll_and_keys_in_both_surfaces(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::preview_stream::{
            Input, KeyAction, MouseAction, PreviewControl, PreviewViewport,
        };

        let (view, calls, ref mut cx) = preview_view(cx);
        grant_preview_operate(&view, cx, "primary-real");
        preview_status(
            &view,
            cx,
            "primary-real",
            browser_event(1, "input", false, false),
        );
        let (feed, interactive) = browser_subscription(&calls, "primary-real");
        assert!(interactive);
        feed.publish_control(PreviewControl {
            can_operate: true,
            controller: "you".into(),
            generation: 1,
        });
        feed.publish_viewport(PreviewViewport {
            width: 800,
            height: 600,
        });
        feed.publish(crate::preview_stream::synthetic_frame());
        let mut input = feed.take_input_receiver().unwrap();
        draw(cx);

        let floating = cx.debug_bounds("floating-browser-frame").unwrap();
        cx.simulate_event(gpui::MouseMoveEvent {
            position: floating.center(),
            pressed_button: None,
            modifiers: gpui::Modifiers::default(),
        });
        cx.simulate_click(floating.center(), gpui::Modifiers::default());
        cx.simulate_event(gpui::ScrollEvent {
            position: floating.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-40.))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        let sent: Vec<_> = std::iter::from_fn(|| input.try_recv().ok()).collect();
        assert_eq!(sent.len(), 4);
        assert!(matches!(
            sent[0].input,
            Input::Mouse {
                action: MouseAction::Move,
                ..
            }
        ));
        assert!(matches!(
            sent[1].input,
            Input::Mouse {
                action: MouseAction::Down,
                ..
            }
        ));
        assert!(matches!(
            sent[2].input,
            Input::Mouse {
                action: MouseAction::Up,
                ..
            }
        ));
        assert!(matches!(
            sent[3].input,
            Input::Wheel { delta_y, .. } if (delta_y - 40.).abs() < f64::EPSILON
        ));

        click(cx, "dock-floating-preview");
        let docked = cx.debug_bounds("docked-browser-frame").unwrap();
        cx.simulate_click(docked.center(), gpui::Modifiers::default());
        let docked_sent: Vec<_> = std::iter::from_fn(|| input.try_recv().ok()).collect();
        assert_eq!(docked_sent.len(), 2);
        let focused = cx.update(|window, cx| view.read(cx).focused_browser_target(window));
        assert!(
            focused.is_some(),
            "the docked frame should hold keyboard focus"
        );
        cx.simulate_keystrokes("a");
        let key = input.try_recv().expect("forwarded key down");
        assert!(matches!(
            key.input,
            Input::Key {
                action: KeyAction::Down,
                ref key,
                ref text,
                ..
            } if key == "a" && text.as_deref() == Some("a")
        ));
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("a").unwrap(),
        });
        let key = input.try_recv().expect("forwarded key up");
        assert!(matches!(
            key.input,
            Input::Key {
                action: KeyAction::Up,
                ..
            }
        ));

        // Control loss keeps the frame visible but stops all input, and the user can take it back.
        feed.publish_control(PreviewControl {
            can_operate: true,
            controller: "agent".into(),
            generation: 2,
        });
        draw(cx);
        let _: Vec<_> = std::iter::from_fn(|| input.try_recv().ok()).collect();
        let docked = cx.debug_bounds("docked-browser-frame").unwrap();
        cx.simulate_click(docked.center(), gpui::Modifiers::default());
        assert!(input.try_recv().is_err());
        click(cx, "docked-browser-control");
        assert_eq!(
            input.try_recv().expect("take control").input,
            Input::TakeControl
        );

        feed.publish_control(PreviewControl {
            can_operate: true,
            controller: "you".into(),
            generation: 3,
        });
        draw(cx);
        let docked = cx.debug_bounds("docked-browser-frame").unwrap();
        cx.simulate_click(docked.center(), gpui::Modifiers::default());
        let sent: Vec<_> = std::iter::from_fn(|| input.try_recv().ok()).collect();
        assert!(
            sent.iter()
                .any(|queued| matches!(queued.input, Input::Mouse { .. }))
        );
    }

    #[gpui::test]
    fn preview_browser_denial_and_permission_loss_drop_input_and_keep_view_only_fallback(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::preview_stream::{Input, PreviewControl, PreviewViewport};

        let (view, calls, ref mut cx) = preview_view(cx);
        preview_status(
            &view,
            cx,
            "primary-real",
            browser_event(1, "denied", false, false),
        );
        let (feed, interactive) = browser_subscription(&calls, "primary-real");
        assert!(!interactive);
        feed.publish_control(PreviewControl {
            can_operate: false,
            controller: "unclaimed".into(),
            generation: 0,
        });
        feed.publish_viewport(PreviewViewport {
            width: 800,
            height: 600,
        });
        feed.publish(crate::preview_stream::synthetic_frame());
        let mut input = feed.take_input_receiver().unwrap();
        draw(cx);
        let floating = cx.debug_bounds("floating-browser-frame").unwrap();
        cx.simulate_click(floating.center(), gpui::Modifiers::default());
        assert!(input.try_recv().is_err());

        // A late grant reconnects with interactive=true, and the old feed is deactivated.
        feed.set_permission(true);
        feed.publish_control(PreviewControl {
            can_operate: true,
            controller: "you".into(),
            generation: 4,
        });
        grant_preview_operate(&view, cx, "primary-real");
        draw(cx);
        let (granted, interactive) = browser_subscription(&calls, "primary-real");
        assert!(interactive);
        assert_ne!(feed, granted);
        assert!(feed.enqueue_input(Input::TakeControl).is_none());

        granted.publish_control(PreviewControl {
            can_operate: true,
            controller: "you".into(),
            generation: 1,
        });
        granted.publish_viewport(PreviewViewport {
            width: 800,
            height: 600,
        });
        granted.publish(crate::preview_stream::synthetic_frame());
        let mut granted_input = granted.take_input_receiver().unwrap();
        draw(cx);
        let floating = cx.debug_bounds("floating-browser-frame").unwrap();
        cx.simulate_click(floating.center(), gpui::Modifiers::default());
        assert!(granted_input.try_recv().is_ok());

        // Revoking the scope stops queued input immediately, then restores the view-only stream.
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.session_permissions.insert(
                    "primary-real".to_owned(),
                    PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
                        vec!["orchestration:read".to_owned()],
                    )),
                );
                this.sync_preview_input_gates();
                cx.notify();
            });
        });
        assert!(granted.enqueue_input(Input::TakeControl).is_none());
        let _: Vec<_> = std::iter::from_fn(|| granted_input.try_recv().ok()).collect();
        draw(cx);
        let (view_only, interactive) = browser_subscription(&calls, "primary-real");
        assert!(!interactive);
        assert_ne!(granted, view_only);
        view_only.publish_control(PreviewControl {
            can_operate: false,
            controller: "unclaimed".into(),
            generation: 0,
        });
        view_only.publish_viewport(PreviewViewport {
            width: 800,
            height: 600,
        });
        view_only.publish(crate::preview_stream::synthetic_frame());
        let mut view_only_input = view_only.take_input_receiver().unwrap();
        draw(cx);
        let floating = cx.debug_bounds("floating-browser-frame").unwrap();
        cx.simulate_click(floating.center(), gpui::Modifiers::default());
        assert!(view_only_input.try_recv().is_err());
    }

    #[gpui::test]
    fn preview_linked_thread_and_primary_thread_with_the_same_id_keep_their_own_float(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, _calls, ref mut cx) = preview_view(cx);
        preview_status(
            &view,
            cx,
            "primary-real",
            browser_event(1, "primary", false, false),
        );
        assert!(cx.debug_bounds("floating-preview").is_some());
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-preview", Some(linked_sender));
        synthetic_linked(
            &view,
            cx,
            "linked-preview",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        drain(&linked);
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-preview", "first", window, cx);
            })
        });
        assert_eq!(
            linked.try_recv().unwrap(),
            Action::SelectThread(Some("first".into()))
        );
        draw(cx);
        assert!(cx.debug_bounds("floating-preview").is_none());
        preview_status(
            &view,
            cx,
            "linked-preview",
            browser_event(1, "linked", false, false),
        );
        click(cx, "close-floating-preview");
        click(cx, "linked-thread-close");
        assert!(cx.debug_bounds("floating-preview").is_some());
        crate::environments::set_sender_for_test("linked-preview", None);
    }

    fn synthetic_linked(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
        connected: bool,
        permission: PermissionState,
    ) {
        synthetic_linked_environment(
            view,
            cx,
            environment,
            connected,
            Vec::new(),
            std::sync::Arc::new(HashMap::from([(
                "thread-linked".to_owned(),
                "Linked title".to_owned(),
            )])),
            Default::default(),
            Default::default(),
            permission,
        );
    }

    fn synthetic_linked_environment(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
        connected: bool,
        projects: Vec<ProjectEntry>,
        thread_titles: std::sync::Arc<HashMap<String, String>>,
        project_scripts: HashMap<String, Vec<Script>>,
        thread_scopes: HashMap<String, crate::projects::ThreadScope>,
        permission: PermissionState,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Environment(EnvironmentProjects {
                        id: environment.to_owned(),
                        label: "Linked".to_owned(),
                        url: "https://linked.example.invalid".to_owned(),
                        connected,
                        machine: MachineKind::Laptop,
                        projects,
                        thread_titles,
                        project_scripts,
                        thread_scopes,
                        notification_activities: Vec::new(),
                        relationships: Default::default(),
                        side_threads: Default::default(),
                        thread_groups: false,
                        thread_groups_supported: false,
                        rows: Vec::new(),
                        group_threads: Default::default(),
                    }),
                    cx,
                );
                this.set_status(
                    Status::Permissions {
                        environment_id: environment.to_owned(),
                        generation: 1,
                        state: PermissionState::Unknown,
                    },
                    cx,
                );
                this.set_status(
                    Status::Permissions {
                        environment_id: environment.to_owned(),
                        generation: 1,
                        state: permission,
                    },
                    cx,
                );
            });
        });
    }

    fn popout_operate_permission() -> PermissionState {
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
            "orchestration:read".to_owned(),
            "orchestration:operate".to_owned(),
        ]))
    }

    /// A connected linked environment with one sidebar row, used by the pop-out tests. The
    /// caller registers its action sender.
    fn synthetic_popout_environment(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
        thread_id: &str,
        title: &str,
        permission: PermissionState,
    ) {
        let mut thread = row("project");
        thread.id = thread_id.to_owned();
        thread.title = title.to_owned();
        let scope = crate::projects::ThreadScope {
            project_id: "project".to_owned(),
            worktree_path: None,
            provider_instance: String::new(),
            has_run: false,
            updated_at_ms: None,
        };
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Environment(EnvironmentProjects {
                        id: environment.to_owned(),
                        label: "Linked".to_owned(),
                        url: "https://linked.example.invalid".to_owned(),
                        connected: true,
                        machine: MachineKind::Laptop,
                        projects: vec![entry("project", false)],
                        thread_titles: std::sync::Arc::new(HashMap::from([(
                            thread_id.to_owned(),
                            title.to_owned(),
                        )])),
                        project_scripts: Default::default(),
                        thread_scopes: HashMap::from([(thread_id.to_owned(), scope)]),
                        notification_activities: Vec::new(),
                        relationships: Default::default(),
                        side_threads: Default::default(),
                        thread_groups: false,
                        thread_groups_supported: false,
                        rows: vec![thread],
                        group_threads: Default::default(),
                    }),
                    cx,
                );
                this.set_status(
                    Status::Permissions {
                        environment_id: environment.to_owned(),
                        generation: 1,
                        state: PermissionState::Unknown,
                    },
                    cx,
                );
                this.set_status(
                    Status::Permissions {
                        environment_id: environment.to_owned(),
                        generation: 1,
                        state: permission,
                    },
                    cx,
                );
            });
        });
    }

    fn synthetic_group_environment(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
        connected: bool,
        rows: Vec<ThreadRow>,
        group_threads: std::sync::Arc<[crate::settings_archive::Thread]>,
        thread_groups: bool,
        thread_groups_supported: bool,
        permission: PermissionState,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Environment(EnvironmentProjects {
                        id: environment.to_owned(),
                        label: "Linked".to_owned(),
                        url: "https://linked.example.invalid".to_owned(),
                        connected,
                        machine: MachineKind::Laptop,
                        projects: Vec::new(),
                        thread_titles: Default::default(),
                        project_scripts: Default::default(),
                        thread_scopes: Default::default(),
                        notification_activities: Vec::new(),
                        thread_groups,
                        thread_groups_supported,
                        rows,
                        group_threads,
                        relationships: Default::default(),
                        side_threads: Default::default(),
                    }),
                    cx,
                );
                this.set_status(
                    Status::Permissions {
                        environment_id: environment.to_owned(),
                        generation: 1,
                        state: PermissionState::Unknown,
                    },
                    cx,
                );
                this.set_status(
                    Status::Permissions {
                        environment_id: environment.to_owned(),
                        generation: 1,
                        state: permission,
                    },
                    cx,
                );
            });
        });
    }

    fn open_linked_threads_in_main(view: &Entity<MainView>, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.settings.update(cx, |settings, _| {
                    settings.set_side_thread_open_target_for_test(
                        crate::settings::SideThreadOpenTarget::Main,
                    );
                });
            });
        });
    }

    fn linked_snapshot_activity(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
        activities: Vec<thread_notifications::ThreadNotificationActivity>,
    ) {
        let status = linked_activity_snapshot(environment, activities);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(status, cx);
            });
        });
    }

    fn linked_activity_snapshot(
        environment: &str,
        activities: Vec<thread_notifications::ThreadNotificationActivity>,
    ) -> Status {
        Status::Environment(EnvironmentProjects {
            id: environment.to_owned(),
            label: "Linked".to_owned(),
            url: "https://linked.example.invalid".to_owned(),
            connected: true,
            machine: MachineKind::Laptop,
            projects: Vec::new(),
            thread_titles: Default::default(),
            notification_activities: activities,
            project_scripts: Default::default(),
            thread_scopes: Default::default(),
            relationships: Default::default(),
            thread_groups: false,
            thread_groups_supported: false,
            rows: Vec::new(),
            group_threads: Default::default(),
            side_threads: Default::default(),
        })
    }

    fn synthetic_linked_project(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
        thread_id: &str,
        project: ProjectEntry,
        scripts: Vec<Script>,
        permission: PermissionState,
    ) {
        let project_id = project.id.clone();
        synthetic_linked_environment(
            view,
            cx,
            environment,
            true,
            vec![project],
            std::sync::Arc::new(HashMap::from([(
                thread_id.to_owned(),
                "Linked title".to_owned(),
            )])),
            HashMap::from([(project_id.clone(), scripts)]),
            HashMap::from([(
                thread_id.to_owned(),
                crate::projects::ThreadScope {
                    project_id,
                    worktree_path: None,
                    provider_instance: String::new(),
                    has_run: false,
                    updated_at_ms: None,
                },
            )]),
            permission,
        );
    }

    fn linked_action_permission() -> PermissionState {
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
            ScopeRequirement::OrchestrationRead.as_str().to_owned(),
            ScopeRequirement::TerminalOperate.as_str().to_owned(),
        ]))
    }

    fn drain(receiver: &async_channel::Receiver<Action>) {
        while receiver.try_recv().is_ok() {}
    }

    fn recv_thread_action(receiver: &async_channel::Receiver<Action>) -> Option<Action> {
        while let Ok(action) = receiver.try_recv() {
            if !matches!(
                &action,
                Action::Call { payload, .. } if payload["type"] == "thread.visit"
            ) {
                return Some(action);
            }
        }
        None
    }

    fn project_source_call(
        calls: &async_channel::Receiver<Action>,
        wanted: Call,
    ) -> (u64, serde_json::Value) {
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call,
                payload,
            } = action
                && token >= project_source::TOKEN_BASE
                && call == wanted
            {
                return (token, payload);
            }
        }
        panic!("No {wanted:?} call");
    }

    fn project_source_reply(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        value: serde_json::Value,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_status(
                    Status::Call {
                        token,
                        event: crate::status::CallEvent::Done(value),
                    },
                    cx,
                );
            })
        });
        draw(cx);
    }

    fn project_source_discovery() -> serde_json::Value {
        serde_json::json!({"sourceControlProviders": [
            {"kind": "github", "label": "GitHub", "status": "available", "auth": {"status": "authenticated", "account": "octo"}},
            {"kind": "gitlab", "label": "GitLab", "status": "available", "auth": {"status": "authenticated", "account": "team"}},
            {"kind": "bitbucket", "label": "Bitbucket", "status": "missing", "auth": {"status": "unauthenticated"}}
        ]})
    }

    fn project_source_permissions(source_write: bool) -> PermissionState {
        let mut scopes = vec![
            "orchestration:read".to_owned(),
            "orchestration:operate".to_owned(),
        ];
        if source_write {
            scopes.push("source-control:write".to_owned());
        }
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(scopes))
    }

    fn project_source_primary(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        source_write: bool,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                if view.primary_environment_id.is_none() {
                    view.set_status(view.status.clone(), cx);
                    view.set_status(
                        Status::Permissions {
                            environment_id: "primary-real".into(),
                            generation: 1,
                            state: PermissionState::Unknown,
                        },
                        cx,
                    );
                }
                view.set_status(
                    Status::Permissions {
                        environment_id: "primary-real".into(),
                        generation: 1,
                        state: project_source_permissions(source_write),
                    },
                    cx,
                );
            })
        });
    }

    fn project_source_type(view: &Entity<MainView>, cx: &mut gpui::VisualTestContext, path: &str) {
        cx.update(|window, cx| {
            view.read(cx)
                .project_source
                .clone()
                .update(cx, |dialog, cx| {
                    dialog.set_repository_for_test(path, window, cx);
                });
        });
    }

    #[gpui::test]
    fn source_control_parity_add_project_uses_the_chosen_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary, ref mut cx) = view(
            cx,
            connected(ShellView {
                project_entries: vec![entry("project", false)],
                ..ShellView::default()
            }),
        );
        let id = "linked-source-project";
        let (sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test(id, Some(sender));
        project_source_primary(&view, cx, true);
        synthetic_linked(&view, cx, id, true, project_source_permissions(false));
        click(cx, "sidebar-add-project");
        let (config, _) = project_source_call(&primary, Call::GetConfig);
        let (discover, _) = project_source_call(&primary, Call::DiscoverSourceControl);
        project_source_reply(&view, cx, config, serde_json::json!({"settings": {}}));
        project_source_reply(&view, cx, discover, project_source_discovery());
        assert!(cx.debug_bounds("project-source-github").is_some());
        assert!(cx.debug_bounds("project-source-gitlab").is_none());

        click(cx, "project-source-environment-linked-source-project");
        let (config, _) = project_source_call(&linked, Call::GetConfig);
        let (discover, _) = project_source_call(&linked, Call::DiscoverSourceControl);
        project_source_reply(
            &view,
            cx,
            config,
            serde_json::json!({"settings": {
                "offeredSourceControlProviders": {"github": false, "gitlab": true},
                "addProjectBaseDirectory": "/dev"
            }}),
        );
        project_source_reply(&view, cx, discover, project_source_discovery());
        assert!(cx.debug_bounds("project-source-github").is_none());
        assert!(cx.debug_bounds("project-source-gitlab").is_some());
        click(cx, "project-source-gitlab");
        project_source_type(&view, cx, "team/tool");
        click(cx, "project-source-submit");
        assert!(
            !std::iter::from_fn(|| linked.try_recv().ok()).any(|action| matches!(
                action,
                Action::Call {
                    call: Call::StartProjectClone,
                    ..
                }
            ))
        );

        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_status(
                    Status::Permissions {
                        environment_id: id.into(),
                        generation: 1,
                        state: project_source_permissions(true),
                    },
                    cx,
                );
            })
        });
        click(cx, "project-source-submit");
        let (token, payload) = project_source_call(&linked, Call::StartProjectClone);
        assert_eq!(payload["provider"], "gitlab");
        assert_eq!(payload["repository"], "team/tool");
        assert_eq!(payload["destinationPath"], "/dev/tool");
        assert!(payload.get("remoteUrl").is_none());
        project_source_reply(&view, cx, token, serde_json::json!({"cwd": "/dev/tool"}));
        let (watch, _) = project_source_call(&linked, Call::WatchProjectClones);
        cx.update(|_, cx| view.update(cx, |view, cx| {
            view.set_status(Status::Call {
                token: watch,
                event: crate::status::CallEvent::Progress(serde_json::json!([
                    {"projectId": payload["projectId"], "phase": "failed", "error": "Synthetic failure"}
                ])),
            }, cx);
        }));
        click(cx, "project-source-submit");
        let (retry, retry_payload) = project_source_call(&linked, Call::RetryProjectClone);
        assert_eq!(
            retry_payload,
            serde_json::json!({"projectId": payload["projectId"]})
        );
        project_source_reply(&view, cx, retry, serde_json::json!({"applied": true}));
        let (watch, _) = project_source_call(&linked, Call::WatchProjectClones);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_status(
                    Status::Call {
                        token: watch,
                        event: crate::status::CallEvent::Progress(serde_json::json!([
                            {"projectId": payload["projectId"], "phase": "done"}
                        ])),
                    },
                    cx,
                );
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("project-source-dialog").is_none());
        assert!(
            !std::iter::from_fn(|| primary.try_recv().ok()).any(|action| matches!(
                action,
                Action::Call {
                    call: Call::StartProjectClone,
                    ..
                }
            ))
        );
        crate::environments::set_sender_for_test(id, None);
    }

    #[gpui::test]
    fn project_source_title_follows_the_runtime_language(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (view, _primary, ref mut cx) = view(
            cx,
            connected(ShellView {
                project_entries: vec![entry("project", false)],
                ..ShellView::default()
            }),
        );
        project_source_primary(&view, cx, true);
        click(cx, "sidebar-add-project");
        assert!(
            cx.debug_bounds("project-source-title-Add project")
                .is_some()
        );

        let _spanish = crate::localization::test_locale("es");
        cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        draw(cx);
        assert!(
            cx.debug_bounds("project-source-title-Añadir proyecto")
                .is_some()
        );
    }

    #[gpui::test]
    fn source_control_parity_publish_resets_a_disabled_host(cx: &mut gpui::TestAppContext) {
        let mut project = entry("project", false);
        project.root = "/work/project".into();
        let mut thread = row("project");
        thread.has_run = true;
        let (view, primary, ref mut cx) = view(
            cx,
            connected(ShellView {
                project_entries: vec![project],
                rows: vec![thread],
                ..ShellView::default()
            }),
        );
        cx.update(|window, cx| {
            window.resize(gpui::size(px(1670.), px(920.)));
            view.update(cx, |view, cx| {
                view.open_thread(Some("project".into()), cx);
                view.vcs.insert(
                    "/work/project".into(),
                    Some(details::VcsStatus {
                        local: details::Local {
                            is_repo: true,
                            is_default_ref: true,
                            ref_name: Some("main".into()),
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                );
            });
        });
        project_source_primary(&view, cx, false);
        click(cx, "git-quick-action");
        assert!(cx.debug_bounds("project-source-dialog").is_none());

        project_source_primary(&view, cx, true);
        click(cx, "git-quick-action");
        let (config, _) = project_source_call(&primary, Call::GetConfig);
        let (discover, _) = project_source_call(&primary, Call::DiscoverSourceControl);
        project_source_reply(
            &view,
            cx,
            config,
            serde_json::json!({"settings": {
                "offeredSourceControlProviders": {"gitlab": true, "bitbucket": true}
            }}),
        );
        project_source_reply(&view, cx, discover, project_source_discovery());
        click(cx, "project-source-bitbucket");
        click(cx, "project-source-gitlab");
        project_source_type(&view, cx, "team/old-name");
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let catalog = Catalog::decode(serde_json::json!({"providers": [], "settings": {
                    "offeredSourceControlProviders": {"gitlab": false, "bitbucket": true}
                }}))
                .unwrap();
                view.set_status(Status::Providers(Box::new(catalog)), cx);
            })
        });
        click(cx, "project-source-submit");
        assert!(cx.debug_bounds("project-source-gitlab").is_none());
        assert!(
            !std::iter::from_fn(|| primary.try_recv().ok()).any(|action| matches!(
                action,
                Action::Call {
                    call: Call::PublishRepository,
                    ..
                }
            ))
        );
        project_source_type(&view, cx, "octo/new-name");
        click(cx, "project-source-submit");
        let (token, payload) = project_source_call(&primary, Call::PublishRepository);
        assert_eq!(
            payload,
            serde_json::json!({
                "cwd": "/work/project", "provider": "github", "repository": "octo/new-name",
                "visibility": "private", "remoteName": "origin", "protocol": "ssh"
            })
        );
        project_source_reply(
            &view,
            cx,
            token,
            serde_json::json!({
                "repository": {"nameWithOwner": "octo/new-name"}, "status": "pushed"
            }),
        );
        assert!(
            std::iter::from_fn(|| primary.try_recv().ok()).any(|action| matches!(
                action,
                Action::Call {
                    call: Call::RefreshStatus,
                    ..
                }
            ))
        );
        click(cx, "project-source-close");
        assert!(cx.debug_bounds("project-source-dialog").is_none());
    }

    #[gpui::test]
    fn composer_uses_the_separate_prompt_size_in_a_new_thread(cx: &mut gpui::TestAppContext) {
        use crate::settings_typography::{Slot, TypographySettings};

        let shell = ShellView {
            project_entries: vec![entry("project", false)],
            rows: vec![row("project")],
            ..ShellView::default()
        };
        let (view, _, ref mut cx) = view(cx, connected(shell));
        let mut fonts = TypographySettings::default();
        fonts.separate = true;
        fonts.set_size(Slot::Prompt, 18);
        cx.update(|_, cx| {
            fonts.apply_to_theme(cx);
            view.update(cx, |view, cx| view.new_thread(cx));
        });
        draw(cx);
        assert!(cx.debug_bounds("composer-font-18").is_some());
        fonts.separate = false;
        cx.update(|_, cx| fonts.apply_to_theme(cx));
        draw(cx);
        assert!(cx.debug_bounds("composer-font-14").is_some());
    }

    #[gpui::test]
    fn composer_provider_settings_opens_the_missing_configured_instance(
        cx: &mut gpui::TestAppContext,
    ) {
        let shell = ShellView {
            project_entries: vec![entry("project", false)],
            rows: vec![row("project")],
            ..ShellView::default()
        };
        let (view, _, ref mut cx) = view(cx, connected(shell));
        let catalog = Catalog::decode(serde_json::json!({
            "providers": [],
            "settings": {"defaultModelSelection": {"instanceId": "removed-instance", "model": "model"}}
        }))
        .expect("provider catalog");
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_status(Status::Providers(Box::new(catalog)), cx);
                view.new_thread(cx);
            });
        });
        click(cx, "composer-open-provider-settings");
        assert!(cx.debug_bounds("provider-missing-target").is_some());
    }

    #[gpui::test]
    fn thread_targets_open_on_their_owning_environment(cx: &mut gpui::TestAppContext) {
        let shell = ShellView {
            project_entries: vec![entry("project", false)],
            rows: vec![row("project")],
            ..ShellView::default()
        };
        let (view, primary, ref mut cx) = view(cx, connected(shell));
        open_linked_threads_in_main(&view, cx);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-target", Some(linked_sender));
        synthetic_linked(
            &view,
            cx,
            "linked-target",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        drain(&primary);
        drain(&linked);

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("primary", "thread-primary", window, cx)
            })
        });
        let actions = std::iter::from_fn(|| primary.try_recv().ok()).collect::<Vec<_>>();
        assert!(actions.contains(&Action::SelectThread(Some("thread-primary".to_owned()))));
        assert!(linked.try_recv().is_err());
        assert!(cx.update(|_, cx| view.read(cx).linked_thread.is_none()));

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-target", "thread-linked", window, cx)
            })
        });
        assert_eq!(
            linked.try_recv().expect("linked thread selected"),
            Action::SelectThread(Some("thread-linked".to_owned()))
        );
        assert!(primary.try_recv().is_err());
        let linked_thread = cx.update(|_, cx| {
            view.read(cx)
                .linked_thread
                .clone()
                .expect("linked thread open")
        });
        assert_eq!(linked_thread.environment, "linked-target");
        assert_eq!(linked_thread.thread_id, "thread-linked");
        assert!(cx.platform().opened_url().is_none());
        crate::environments::set_sender_for_test("linked-target", None);
    }

    #[gpui::test]
    fn a_linked_target_does_not_borrow_a_same_id_primary_thread(cx: &mut gpui::TestAppContext) {
        let shell = ShellView {
            project_entries: vec![entry("project", false)],
            rows: vec![row("same-thread")],
            ..ShellView::default()
        };
        let (view, primary, ref mut cx) = view(cx, connected(shell));
        open_linked_threads_in_main(&view, cx);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-identity", Some(linked_sender));
        synthetic_linked(
            &view,
            cx,
            "linked-identity",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.selected_thread = Some("same-thread".to_owned());
            });
        });
        drain(&primary);
        drain(&linked);

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-identity", "same-thread", window, cx)
            })
        });

        assert_eq!(
            linked.try_recv().expect("linked thread selected"),
            Action::SelectThread(Some("same-thread".to_owned()))
        );
        assert!(primary.try_recv().is_err());
        let (selected_thread, linked_environment) = cx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.selected_thread.clone(),
                view.linked_thread
                    .as_ref()
                    .map(|linked| linked.environment.clone()),
            )
        });
        assert_eq!(selected_thread.as_deref(), Some("same-thread"));
        assert_eq!(linked_environment.as_deref(), Some("linked-identity"));
        assert!(cx.platform().opened_url().is_none());
        crate::environments::set_sender_for_test("linked-identity", None);
    }

    fn attached_side_thread_view(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<MainView>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        attached_side_thread_view_with_kinds(cx, HashMap::new())
    }

    fn attached_side_thread_view_with_kinds(
        cx: &mut gpui::TestAppContext,
        side_threads: HashMap<String, crate::side_thread::Kind>,
    ) -> (
        Entity<MainView>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        let mut parent = row("project");
        parent.id = "parent".to_owned();
        parent.title = "Parent".to_owned();
        parent.worktree_path = Some("/synthetic/parent".to_owned());
        let (view, calls, mut cx) = view(
            cx,
            connected(ShellView {
                project_entries: vec![entry("project", false)],
                rows: vec![parent],
                side_threads,
                ..ShellView::default()
            }),
        );
        cx.update(|_, cx| {
            view.read(cx).settings.clone().update(cx, |settings, _| {
                settings.set_side_thread_open_target_for_test(
                    crate::settings::SideThreadOpenTarget::Panel,
                );
            });
        });
        cx.update(|_, cx| view.update(cx, |this, cx| this.open_thread(Some("parent".into()), cx)));
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.primary_environment_id = Some("primary-real".to_owned());
            });
        });
        (view, calls, cx)
    }

    #[gpui::test]
    fn attached_side_threads_open_in_the_panel_and_keep_their_own_subscription(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary, ref mut cx) = attached_side_thread_view(cx);
        drain(&primary);

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_side_thread_target(
                    "primary-real",
                    "child",
                    "Child",
                    crate::settings::SideThreadOpenIntent::Primary,
                    window,
                    cx,
                )
            });
        });

        let host = crate::preview::Thread {
            environment: "primary-real".to_owned(),
            id: "parent".to_owned(),
        };
        assert!(cx.update(|_, cx| {
            let view = view.read(cx);
            view.panel_panes.contains_key("child")
                && view.right_panel_thread_tabs.get(&host) == Some(&vec!["child".to_owned()])
                && view.active_surface() == Some(right_panel::Active::Thread("child".to_owned()))
        }));
        assert!(
            std::iter::from_fn(|| primary.try_recv().ok()).any(|action| {
                action
                    == Action::WatchThread {
                        thread_id: "child".to_owned(),
                        watch: true,
                    }
            })
        );

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::ThreadWatch {
                        id: "child".to_owned(),
                        transcript: Ok(vec![Entry {
                            id: "entry-1".to_owned(),
                            kind: Kind::Assistant,
                            text: "child answer".into(),
                        }]),
                    },
                    cx,
                )
            });
        });
        let answer = cx.update(|_, cx| {
            view.read(cx).panel_panes["child"]
                .read(cx)
                .entries_for_test()[0]
                .text
                .to_string()
        });
        assert_eq!(answer, "child answer");
    }

    #[gpui::test]
    fn linked_details_read_every_row_from_the_owning_environment(cx: &mut gpui::TestAppContext) {
        let environment = "linked-details";
        let mut project = entry("linked-project", false);
        project.root = "/work/linked".to_owned();
        let (view, _primary, ref mut cx) = view(cx, connected(ShellView::default()));
        let (linked_sender, _linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test(environment, Some(linked_sender.clone()));
        synthetic_linked_project(
            &view,
            cx,
            environment,
            "thread-linked",
            project,
            Vec::new(),
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let catalog = Catalog::decode(serde_json::json!({
            "providers": [{
                "instanceId": "codex_work",
                "driver": "codex",
                "status": "ready",
                "usageLimits": {
                    "windows": [{
                        "id": "session",
                        "kind": "session",
                        "label": "Session",
                        "usedPercent": 12
                    }]
                }
            }]
        }))
        .expect("linked catalog");
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                let environment_entry = this
                    .environments
                    .iter_mut()
                    .find(|entry| entry.id == environment)
                    .expect("linked environment");
                let scope = environment_entry
                    .thread_scopes
                    .get_mut("thread-linked")
                    .expect("thread scope");
                scope.provider_instance = "codex_work".to_owned();
                scope.has_run = true;
                environment_entry.side_threads.insert(
                    "thread-linked".to_owned(),
                    crate::side_thread::Kind::ProviderSubagent,
                );
                environment_entry.relationships.insert(
                    "thread-linked".to_owned(),
                    vec![RelatedThread {
                        id: "linked-side".to_owned(),
                        project_id: "linked-project".to_owned(),
                        title: "Linked side chat".to_owned(),
                        kind: RelationshipKind::SideChat,
                        active: false,
                        failed: false,
                    }],
                );
                this.linked_thread = Some(LinkedThread {
                    environment: environment.to_owned(),
                    thread_id: "thread-linked".to_owned(),
                    transcript: None,
                });
                this.set_status(
                    Status::EnvironmentProviders {
                        environment: environment.to_owned(),
                        catalog: Box::new(catalog),
                    },
                    cx,
                );
                this.set_status(
                    Status::EnvironmentVcs {
                        environment: environment.to_owned(),
                        cwd: "/work/linked".to_owned(),
                        status: Some(VcsStatus {
                            local: details::Local {
                                is_repo: true,
                                ref_name: Some("main".to_owned()),
                                ..Default::default()
                            },
                            ..Default::default()
                        }),
                    },
                    cx,
                );
                this.set_status(
                    Status::EnvironmentThreadDetails {
                        environment: environment.to_owned(),
                        thread_id: "thread-linked".to_owned(),
                        details: crate::thread::ThreadDetails {
                            tasks: None,
                            context: Some(crate::thread::ContextUsage {
                                used_tokens: 42_000,
                                max_tokens: Some(128_000),
                                used_percentage: Some(32.8125),
                                auto_compact_threshold: None,
                                updated_at: "2026-12-15T00:00:00Z".to_owned(),
                            }),
                        },
                    },
                    cx,
                );
            });
        });

        let props = cx.update(|_, cx| {
            let view = view.read(cx);
            view.linked_details_props(900.).expect("linked details")
        });
        assert!(props.sender.same_channel(&linked_sender));
        assert_eq!(props.environment_id, environment);
        assert_eq!(props.environment_label, "Linked");
        assert!(!props.environment_is_local);
        assert_eq!(props.thread_id.as_deref(), Some("thread-linked"));
        assert_eq!(props.project_id.as_deref(), Some("linked-project"));
        assert!(props.has_run);
        assert!(props.limits.is_some());
        assert!(!props.can_open_servers);
        assert_eq!(props.repositories[0].path, "/work/linked");
        assert_eq!(props.repositories[0].branch.as_deref(), Some("main"));
        assert_eq!(props.relationships[0].id, "linked-side");
        assert_eq!(
            props
                .thread_details
                .context
                .as_ref()
                .map(|context| context.used_tokens),
            Some(42_000)
        );
        assert_eq!(
            cx.update(|_, cx| view.read(cx).details_key()),
            Some(format!("linked:{environment}:thread-linked"))
        );
        cx.update(|window, _| window.resize(gpui::size(px(1670.), px(920.))));
        draw(cx);
        assert!(cx.debug_bounds("provider-subagent-bar").is_some());
        assert!(cx.debug_bounds("thread-details-card").is_some());
        assert!(cx.debug_bounds("details-environment").is_some());
        assert!(cx.debug_bounds("details-repository-/work/linked").is_some());
        crate::environments::set_sender_for_test(environment, None);
    }

    #[gpui::test]
    fn linked_server_open_requires_preview_scope_and_server_browser(cx: &mut gpui::TestAppContext) {
        let environment = "linked-preview-open";
        let mut project = entry("linked-project", false);
        project.root = "/work/linked".to_owned();
        let second_project = project.clone();
        let (view, _primary, ref mut cx) = view(cx, connected(ShellView::default()));
        let (linked_sender, _linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test(environment, Some(linked_sender.clone()));
        let permission = |scopes: &[&str]| {
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
                scopes.iter().map(|scope| (*scope).to_owned()).collect(),
            ))
        };
        synthetic_linked_project(
            &view,
            cx,
            environment,
            "thread-linked",
            project,
            Vec::new(),
            permission(&["orchestration:read", "preview:operate"]),
        );
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.linked_thread = Some(LinkedThread {
                    environment: environment.to_owned(),
                    thread_id: "thread-linked".to_owned(),
                    transcript: None,
                });
            });
        });
        let set_catalog =
            |view: &Entity<MainView>, cx: &mut gpui::VisualTestContext, browser: bool| {
                cx.update(|_, cx| {
                    view.update(cx, |this, cx| {
                        let catalog = Catalog::decode(serde_json::json!({
                            "environment": {"capabilities": {"serverBrowser": browser}},
                            "providers": [],
                        }))
                        .expect("linked catalog");
                        this.set_status(
                            Status::EnvironmentProviders {
                                environment: environment.to_owned(),
                                catalog: Box::new(catalog),
                            },
                            cx,
                        );
                    });
                });
            };

        set_catalog(&view, cx, true);
        let props = cx.update(|_, cx| {
            view.read(cx)
                .linked_details_props(900.)
                .expect("linked details")
        });
        assert!(props.can_open_servers);

        set_preview_preference(&view, cx, false);
        cx.update(|_, cx| {
            let card = view.read(cx).card.clone();
            card.update(cx, |_, cx| {
                cx.emit(crate::details_card::ServerPreviewOpened {
                    owner: crate::preview::Thread { environment: environment.to_owned(), id: "thread-linked".to_owned() },
                    snapshot: serde_json::from_value(serde_json::json!({
                        "threadId": "thread-linked", "tabId": "linked-server-tab", "runtime": "server",
                        "navStatus": {"_tag": "Loading", "title": "Linked server"}
                    })).unwrap(),
                });
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| {
            let main = view.read(cx);
            main.right_panel_is_open()
                && main.active_surface()
                    == Some(right_panel::Active::Preview(
                        crate::preview::Source::Browser("linked-server-tab".to_owned()),
                    ))
        }));

        set_catalog(&view, cx, false);
        let props = cx.update(|_, cx| {
            view.read(cx)
                .linked_details_props(900.)
                .expect("linked details")
        });
        assert!(!props.can_open_servers);

        synthetic_linked_project(
            &view,
            cx,
            environment,
            "thread-linked",
            second_project,
            Vec::new(),
            permission(&["orchestration:read"]),
        );
        set_catalog(&view, cx, true);
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.linked_thread = Some(LinkedThread {
                    environment: environment.to_owned(),
                    thread_id: "thread-linked".to_owned(),
                    transcript: None,
                });
            });
        });
        let props = cx.update(|_, cx| {
            view.read(cx)
                .linked_details_props(900.)
                .expect("linked details")
        });
        assert!(!props.can_open_servers);
        crate::environments::set_sender_for_test(environment, None);
    }

    #[gpui::test]
    fn attached_side_threads_follow_main_preference_and_fall_back_without_a_host(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary, ref mut cx) = attached_side_thread_view(cx);
        drain(&primary);
        cx.update(|_, cx| {
            view.read(cx).settings.clone().update(cx, |settings, _| {
                settings.set_side_thread_open_target_for_test(
                    crate::settings::SideThreadOpenTarget::Main,
                );
            });
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_side_thread_target(
                    "primary-real",
                    "child",
                    "Child",
                    crate::settings::SideThreadOpenIntent::Primary,
                    window,
                    cx,
                )
            });
        });
        assert!(cx.update(|_, cx| {
            let view = view.read(cx);
            view.selected_thread.as_deref() == Some("child") && view.panel_panes.is_empty()
        }));
        assert!(
            !std::iter::from_fn(|| primary.try_recv().ok())
                .any(|action| matches!(action, Action::WatchThread { .. }))
        );

        // With no host thread, the panel preference resolves to the main view, as on web.
        cx.update(|_, cx| {
            view.read(cx).settings.clone().update(cx, |settings, _| {
                settings.set_side_thread_open_target_for_test(
                    crate::settings::SideThreadOpenTarget::Panel,
                );
            });
        });
        cx.update(|_, cx| {
            view.update(cx, |this, _| this.selected_thread = None);
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_side_thread_target(
                    "primary-real",
                    "another",
                    "Another",
                    crate::settings::SideThreadOpenIntent::Primary,
                    window,
                    cx,
                )
            });
        });
        assert_eq!(
            cx.update(|_, cx| view.read(cx).selected_thread.clone()),
            Some("another".to_owned())
        );
    }

    #[gpui::test]
    fn provider_native_subagents_are_read_only_on_every_attached_surface(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary, ref mut cx) = attached_side_thread_view_with_kinds(
            cx,
            HashMap::from([(
                "child".to_owned(),
                crate::side_thread::Kind::ProviderSubagent,
            )]),
        );
        drain(&primary);

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_side_thread_target(
                    "primary-real",
                    "child",
                    "Child",
                    crate::settings::SideThreadOpenIntent::Primary,
                    window,
                    cx,
                )
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| {
            view.read(cx).panel_panes["child"]
                .read(cx)
                .read_only_for_test()
        }));
        assert!(cx.debug_bounds("thread-pane-provider-subagent").is_some());
        assert!(cx.debug_bounds("thread-pane-send").is_none());
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.panel_panes["child"].update(cx, |pane, cx| {
                    pane.set_composer_for_test("hello", window, cx);
                    pane.submit_for_test(cx);
                });
            });
        });
        assert!(
            !std::iter::from_fn(|| primary.try_recv().ok())
                .any(|action| matches!(action, Action::Call { payload, .. }
                    if payload["type"] == "message.dispatch"))
        );

        cx.update(|_, cx| {
            view.read(cx).settings.clone().update(cx, |settings, _| {
                settings.set_side_thread_open_target_for_test(
                    crate::settings::SideThreadOpenTarget::Main,
                );
            });
        });
        cx.update(|_, cx| view.update(cx, |this, cx| this.open_thread(Some("child".into()), cx)));
        draw(cx);
        assert!(cx.debug_bounds("provider-subagent-bar").is_some());
        assert!(cx.debug_bounds("composer-box").is_none());
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.set_value("hello", window, cx));
                this.submit(cx);
            });
        });
        assert!(
            !std::iter::from_fn(|| primary.try_recv().ok())
                .any(|action| matches!(action, Action::Call { payload, .. }
                    if payload["type"] == "message.dispatch"))
        );

        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.popout_windows_enabled = true;
                this.open_thread_popout("primary-real".into(), "child".into(), window, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.popouts[0].composer.update(cx, |composer, cx| {
                    composer.set_value("hello", window, cx);
                });
                this.popout_send(this.popouts[0].key, cx);
            });
        });
        assert!(
            !std::iter::from_fn(|| primary.try_recv().ok())
                .any(|action| matches!(action, Action::Call { payload, .. }
                    if payload["type"] == "message.dispatch"))
        );
    }

    #[gpui::test]
    fn app_side_chats_keep_their_composer_and_send(cx: &mut gpui::TestAppContext) {
        let (view, primary, ref mut cx) = attached_side_thread_view_with_kinds(
            cx,
            HashMap::from([("side".to_owned(), crate::side_thread::Kind::SideChat)]),
        );
        drain(&primary);

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_side_thread_target(
                    "primary-real",
                    "side",
                    "Side chat",
                    crate::settings::SideThreadOpenIntent::Primary,
                    window,
                    cx,
                )
            });
        });
        draw(cx);
        assert!(!cx.update(|_, cx| {
            view.read(cx).panel_panes["side"]
                .read(cx)
                .read_only_for_test()
        }));
        assert!(cx.debug_bounds("thread-pane-send").is_some());
        assert!(cx.debug_bounds("thread-pane-provider-subagent").is_none());
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.panel_panes["side"].update(cx, |pane, cx| {
                    pane.set_composer_for_test("hello", window, cx);
                    pane.submit_for_test(cx);
                });
            });
        });
        assert!(
            std::iter::from_fn(|| primary.try_recv().ok()).any(|action| matches!(
                action,
                Action::Call { call: Call::DispatchCommand, payload, .. }
                    if payload["type"] == "message.dispatch" && payload["threadId"] == "side"
            ))
        );

        cx.update(|_, cx| {
            view.read(cx).settings.clone().update(cx, |settings, _| {
                settings.set_side_thread_open_target_for_test(
                    crate::settings::SideThreadOpenTarget::Main,
                );
            });
        });
        cx.update(|_, cx| view.update(cx, |this, cx| this.open_thread(Some("side".into()), cx)));
        draw(cx);
        assert!(cx.debug_bounds("composer-box").is_some());
        assert!(cx.debug_bounds("provider-subagent-bar").is_none());
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.set_value("hello", window, cx));
                this.submit(cx);
            });
        });
        assert!(
            std::iter::from_fn(|| primary.try_recv().ok()).any(|action| matches!(
                action,
                Action::Call { call: Call::DispatchCommand, payload, .. }
                    if payload["type"] == "message.dispatch" && payload["threadId"] == "side"
            ))
        );
    }

    #[gpui::test]
    fn linked_thread_links_follow_the_chat_open_target(cx: &mut gpui::TestAppContext) {
        let shell = ShellView {
            project_entries: vec![entry("project", false)],
            rows: vec![row("same")],
            ..ShellView::default()
        };
        let (view, primary, ref mut cx) = view(cx, connected(shell));
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-panel", Some(linked_sender));
        synthetic_linked(
            &view,
            cx,
            "linked-panel",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.selected_thread = Some("same".to_owned());
            });
        });
        drain(&primary);
        drain(&linked);

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-panel", "thread-linked", window, cx)
            })
        });
        assert_eq!(
            linked.try_recv().expect("linked thread selected"),
            Action::SelectThread(Some("thread-linked".to_owned()))
        );
        let (panel, main, active) = cx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.panel_linked_thread.clone(),
                view.linked_thread.clone(),
                view.active_surface(),
            )
        });
        assert!(main.is_none());
        let panel = panel.expect("linked thread in the side panel");
        assert_eq!(panel.environment, "linked-panel");
        assert_eq!(panel.thread_id, "thread-linked");
        assert!(matches!(
            active,
            Some(right_panel::Active::LinkedThread { environment, thread_id })
                if environment == "linked-panel" && thread_id == "thread-linked"
        ));

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.settings.update(cx, |settings, _| {
                    settings.set_side_thread_open_target_for_test(
                        crate::settings::SideThreadOpenTarget::Main,
                    );
                });
            });
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-panel", "thread-linked", window, cx)
            })
        });
        assert_eq!(
            recv_thread_action(&linked).expect("panel subscription released"),
            Action::SelectThread(None)
        );
        assert_eq!(
            recv_thread_action(&linked).expect("main linked thread selected"),
            Action::SelectThread(Some("thread-linked".to_owned()))
        );
        let (panel, main) = cx.update(|_, cx| {
            let view = view.read(cx);
            (view.panel_linked_thread.clone(), view.linked_thread.clone())
        });
        assert!(panel.is_none());
        let main = main.expect("linked thread in the main view");
        assert_eq!(main.environment, "linked-panel");
        assert_eq!(main.thread_id, "thread-linked");
        assert!(cx.platform().opened_url().is_none());
        crate::environments::set_sender_for_test("linked-panel", None);
    }

    #[gpui::test]
    fn a_linked_target_requires_the_linked_sessions_read_permission(cx: &mut gpui::TestAppContext) {
        let (view, primary, ref mut cx) = view(cx, Status::NotConnected);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-permission", Some(linked_sender));
        synthetic_linked(
            &view,
            cx,
            "linked-permission",
            true,
            PermissionState::denied(),
        );
        drain(&primary);
        drain(&linked);

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-permission", "thread-linked", window, cx)
            })
        });

        assert!(linked.try_recv().is_err());
        assert!(primary.try_recv().is_err());
        assert!(cx.update(|_, cx| view.read(cx).linked_thread.is_none()));
        assert!(cx.platform().opened_url().is_none());
        crate::environments::set_sender_for_test("linked-permission", None);
    }

    #[gpui::test]
    fn a_linked_target_without_a_live_sender_uses_its_environment_web_route(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, _primary, ref mut cx) = view(cx, Status::NotConnected);
        crate::environments::set_sender_for_test("linked-fallback", None);
        synthetic_linked(
            &view,
            cx,
            "linked-fallback",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-fallback", "thread-linked", window, cx)
            })
        });

        assert!(cx.update(|_, cx| view.read(cx).linked_thread.is_none()));
        assert_eq!(
            cx.platform().opened_url().as_deref(),
            Some("https://linked.example.invalid/linked-fallback/thread-linked")
        );
    }

    #[gpui::test]
    fn a_linked_transcript_only_updates_its_open_target(cx: &mut gpui::TestAppContext) {
        let (view, _primary, ref mut cx) = view(cx, Status::NotConnected);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-transcript", Some(linked_sender));
        synthetic_linked(
            &view,
            cx,
            "linked-transcript",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        drain(&linked);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-transcript", "thread-linked", window, cx)
            })
        });

        let publish = |view: &Entity<MainView>,
                       cx: &mut gpui::VisualTestContext,
                       environment: &str,
                       thread_id: &str,
                       text: &str| {
            let entry = Entry {
                id: text.to_owned(),
                kind: Kind::Assistant,
                text: text.to_owned().into(),
            };
            cx.update(|_, cx| {
                view.update(cx, |this, cx| {
                    this.set_status(
                        Status::EnvironmentThread {
                            key: 0,
                            environment: environment.to_owned(),
                            thread_id: thread_id.to_owned(),
                            transcript: Ok(vec![entry]),
                        },
                        cx,
                    );
                });
            });
        };
        publish(&view, cx, "linked-transcript", "thread-linked", "hello");
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-transcript", "thread-linked", window, cx)
            })
        });
        publish(
            &view,
            cx,
            "linked-transcript",
            "other-thread",
            "wrong thread",
        );
        publish(&view, cx, "other", "thread-linked", "wrong environment");
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Thread {
                        key: 0,
                        id: "thread-linked".to_owned(),
                        transcript: Ok(Vec::new()),
                    },
                    cx,
                );
            });
        });

        let transcript = cx.update(|_, cx| {
            view.read(cx)
                .linked_thread
                .as_ref()
                .and_then(|linked| linked.transcript.clone())
                .expect("linked transcript")
                .expect("transcript rows")
        });
        assert_eq!(transcript.len(), 1);
        assert_eq!(transcript[0].text.as_ref(), "hello");
        assert!(matches!(
            linked.try_recv(),
            Ok(Action::SelectThread(Some(id))) if id == "thread-linked"
        ));

        let (second_sender, second) = async_channel::unbounded();
        let next_environment = "linked-transcript-next";
        crate::environments::set_sender_for_test(next_environment, Some(second_sender));
        synthetic_linked(
            &view,
            cx,
            next_environment,
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        drain(&second);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target(next_environment, "thread-linked", window, cx);
            });
        });
        assert!(matches!(
            recv_thread_action(&linked),
            Some(Action::SelectThread(None))
        ));
        assert!(matches!(
            recv_thread_action(&second),
            Some(Action::SelectThread(Some(id))) if id == "thread-linked"
        ));
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Permissions {
                        environment_id: next_environment.to_owned(),
                        generation: 1,
                        state: PermissionState::denied(),
                    },
                    cx,
                );
            });
        });
        assert!(matches!(
            recv_thread_action(&second),
            Some(Action::SelectThread(None))
        ));
        publish(&view, cx, next_environment, "thread-linked", "stale data");
        assert!(cx.update(|_, cx| view.read(cx).linked_thread.is_none()));
        crate::environments::set_sender_for_test("linked-transcript", None);
        crate::environments::set_sender_for_test(next_environment, None);
    }

    #[gpui::test]
    fn sidebar_footer_follows_the_navigation_entry_settings(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, _calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(1100.), px(780.)));
            MainView::new(Status::NotConnected, actions, window, cx)
        });
        draw(cx);
        assert!(cx.debug_bounds("sidebar-settings").is_some());
        assert!(cx.debug_bounds("sidebar-pull-requests").is_some());
        assert!(cx.debug_bounds("sidebar-usage").is_some());
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.issue_capabilities
                    .insert("primary-real".to_owned(), true);
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("sidebar-issues").is_some());

        cx.update(|window, cx| view.update(cx, |this, cx| this.open_settings(window, cx)));
        click(cx, "settings-navigation-entries");
        click(cx, "settings-navigation-entry-pullRequests");
        click(cx, "settings-navigation-entry-issues");
        let navigation = cx.update(|_, cx| view.read(cx).navigation_entries);
        assert!(navigation.is_hidden(NavigationEntry::PullRequests));
        assert!(navigation.is_hidden(NavigationEntry::Issues));
        assert!(navigation.is_visible(NavigationEntry::Usage));

        let settings = cx.update(|_, cx| view.read(cx).settings.clone());
        cx.update(|window, cx| settings.update(cx, |settings, cx| settings.close(window, cx)));
        draw(cx);
        assert!(cx.debug_bounds("sidebar-settings").is_some());
        assert!(cx.debug_bounds("sidebar-pull-requests").is_none());
        assert!(cx.debug_bounds("sidebar-issues").is_none());
        assert!(cx.debug_bounds("sidebar-usage").is_some());

        let mut hidden = navigation;
        hidden.set_hidden(NavigationEntry::Issues, true);
        hidden.set_hidden(NavigationEntry::Usage, true);
        cx.update(|_, cx| view.update(cx, |this, cx| this.set_navigation_entries(hidden, cx)));
        draw(cx);
        assert!(cx.debug_bounds("sidebar-settings").is_some());
        assert!(cx.debug_bounds("sidebar-pull-requests").is_none());
        assert!(cx.debug_bounds("sidebar-issues").is_none());
        assert!(cx.debug_bounds("sidebar-usage").is_none());

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_navigation_entries(NavigationEntries::default(), cx)
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("sidebar-pull-requests").is_some());
        assert!(cx.debug_bounds("sidebar-issues").is_some());
        assert!(cx.debug_bounds("sidebar-usage").is_some());
    }

    fn issue_list_value() -> serde_json::Value {
        serde_json::json!({
            "viewers": {},
            "trackers": [{
                "tracker": "github", "host": "github.com", "projectCount": 1,
                "capabilities": null, "configured": true, "detail": null
            }],
            "entries": [{
                "tracker": "github", "host": "github.com", "scope": "owner/repo", "key": "7",
                "displayKey": "#7", "title": "A native bug", "url": "https://github.com/owner/repo/issues/7",
                "author": {"login": "octocat", "name": null, "avatarUrl": null},
                "state": {"category": "open", "name": "Open"},
                "createdAt": "2026-12-14T10:00:00.000Z",
                "updatedAt": "2026-12-14T11:00:00.000Z", "closedAt": null,
                "assignees": [], "labels": [], "commentCount": 0,
                "projectId": "project-1", "projectTitle": "Native"
            }],
            "errors": [], "nextCursors": {},
            "scopes": [{"projectId": "project-1", "tracker": "github", "host": "github.com", "scope": "owner/repo"}]
        })
    }

    fn issue_detail_value() -> serde_json::Value {
        serde_json::json!({
            "tracker": "github", "host": "github.com", "scope": "owner/repo", "key": "7",
            "displayKey": "#7", "title": "A native bug",
            "url": "https://github.com/owner/repo/issues/7", "author": null,
            "state": {"category": "open", "name": "Open"},
            "createdAt": "2026-12-14T10:00:00.000Z",
            "updatedAt": "2026-12-14T11:00:00.000Z", "closedAt": null,
            "assignees": [], "labels": [], "commentCount": 0,
            "projectId": "project-1", "projectTitle": "Native", "writable": false,
            "capabilities": {"create": false}, "viewerPermissions": {}, "states": [],
            "viewer": null, "body": "Reproduce it", "comments": [], "events": [],
            "linkedPullRequests": []
        })
    }

    fn issue_call(
        calls: &async_channel::Receiver<Action>,
        wanted: Call,
    ) -> (u64, serde_json::Value) {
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
        panic!("No {wanted:?} call");
    }

    fn issue_reply(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        event: CallEvent,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(Status::Call { token, event }, cx);
            })
        });
        draw(cx);
    }

    fn issue_access(view: &Entity<MainView>, cx: &mut gpui::VisualTestContext, connected: bool) {
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.issue_capabilities
                    .insert("primary-real".to_owned(), true);
                this.session_permissions.insert(
                    "primary-real".to_owned(),
                    if connected {
                        PermissionState::granted(ScopeRequirement::OrchestrationRead)
                    } else {
                        PermissionState::denied()
                    },
                );
            })
        });
    }

    #[gpui::test]
    fn issues_destination_lists_detail_and_retries(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = view(cx, connected(ShellView::default()));
        issue_access(&view, cx, true);
        draw(cx);
        assert!(cx.debug_bounds("sidebar-issues").is_some());
        click(cx, "sidebar-issues");
        assert!(cx.update(|_, cx| view.read(cx).issues_open));
        let (list_token, payload) = issue_call(&calls, Call::IssuesList);
        assert_eq!(payload, serde_json::json!({"state": "open", "limit": 100}));
        issue_reply(&view, cx, list_token, CallEvent::Done(issue_list_value()));
        assert!(cx.debug_bounds("issue-row-0").is_some());

        click(cx, "issue-row-0");
        let (detail_token, payload) = issue_call(&calls, Call::IssuesDetail);
        assert_eq!(
            payload,
            serde_json::json!({
                "projectId": "project-1", "tracker": "github", "host": "github.com",
                "scope": "owner/repo", "key": "7"
            })
        );
        issue_reply(
            &view,
            cx,
            detail_token,
            CallEvent::Done(issue_detail_value()),
        );
        assert!(cx.debug_bounds("issues-detail-open").is_some());

        click(cx, "refresh-issues");
        let (retry_token, _) = issue_call(&calls, Call::IssuesList);
        issue_reply(
            &view,
            cx,
            retry_token,
            CallEvent::Failed("tracker offline".to_owned()),
        );
        assert!(cx.debug_bounds("issues-retry").is_some());
        click(cx, "issues-retry");
        let (empty_token, payload) = issue_call(&calls, Call::IssuesList);
        assert_eq!(payload["state"], "open");
        issue_reply(
            &view,
            cx,
            empty_token,
            CallEvent::Done(serde_json::json!({
                "viewers": {},
                "trackers": [{
                    "tracker": "linear", "host": "linear.app", "projectCount": 1,
                    "capabilities": null, "configured": true, "detail": null
                }],
                "entries": [], "errors": [], "nextCursors": {},
                "scopes": [{"projectId": "project-1", "tracker": "linear", "scope": "ENG"}]
            })),
        );
        assert!(cx.debug_bounds("issues-group-empty").is_some());

        click(cx, "refresh-issues");
        let (empty_token, _) = issue_call(&calls, Call::IssuesList);
        issue_reply(
            &view,
            cx,
            empty_token,
            CallEvent::Done(serde_json::json!({
                "viewers": {}, "trackers": [], "entries": [], "errors": [], "nextCursors": {}
            })),
        );
        assert!(cx.debug_bounds("issues-empty").is_some());
    }

    #[gpui::test]
    fn issues_permission_denial_sends_nothing_and_a_grant_retries(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = view(cx, connected(ShellView::default()));
        issue_access(&view, cx, false);
        draw(cx);
        click(cx, "sidebar-issues");
        assert!(cx.debug_bounds("issues-permission").is_some());
        assert!(
            std::iter::from_fn(|| calls.try_recv().ok()).all(|action| !matches!(
                action,
                Action::Call {
                    call: Call::IssuesList,
                    ..
                }
            ))
        );

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Permissions {
                        environment_id: "primary-real".to_owned(),
                        generation: 1,
                        state: PermissionState::Unknown,
                    },
                    cx,
                );
                this.set_status(
                    Status::Permissions {
                        environment_id: "primary-real".to_owned(),
                        generation: 1,
                        state: PermissionState::granted(ScopeRequirement::OrchestrationRead),
                    },
                    cx,
                );
            })
        });
        draw(cx);
        let (_, payload) = issue_call(&calls, Call::IssuesList);
        assert_eq!(payload["state"], "open");
    }

    #[gpui::test]
    fn issues_open_through_the_environment_that_owns_the_project(cx: &mut gpui::TestAppContext) {
        let environment = "issues-linked-test";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(environment, Some(linked_actions));
        let (view, primary_calls, ref mut cx) = view(cx, connected(ShellView::default()));
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.issue_capabilities
                    .insert("primary-real".to_owned(), true);
                this.issue_capabilities.insert(environment.to_owned(), true);
                this.session_permissions.insert(
                    "primary-real".to_owned(),
                    PermissionState::granted(ScopeRequirement::OrchestrationRead),
                );
                this.session_permissions.insert(
                    environment.to_owned(),
                    PermissionState::granted(ScopeRequirement::OrchestrationRead),
                );
                this.environments.push(EnvironmentProjects {
                    id: environment.to_owned(),
                    label: "Linked".to_owned(),
                    url: "https://linked.example.invalid".to_owned(),
                    connected: true,
                    machine: MachineKind::Server,
                    projects: Vec::new(),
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
                });
            })
        });
        draw(cx);
        click(cx, "sidebar-issues");
        let (primary_token, _) = issue_call(&primary_calls, Call::IssuesList);
        let (linked_token, _) = issue_call(&linked_calls, Call::IssuesList);
        let mut linked_list = issue_list_value();
        linked_list["entries"][0]["projectId"] = serde_json::json!("linked-project");
        linked_list["entries"][0]["projectTitle"] = serde_json::json!("Linked project");
        issue_reply(
            &view,
            cx,
            primary_token,
            CallEvent::Done(serde_json::json!({
                "viewers": {}, "trackers": [], "entries": [], "errors": [], "nextCursors": {}
            })),
        );
        issue_reply(&view, cx, linked_token, CallEvent::Done(linked_list));
        click(cx, "issue-row-0");
        let (_, payload) = issue_call(&linked_calls, Call::IssuesDetail);
        assert_eq!(payload["projectId"], "linked-project");
        crate::environments::set_sender_for_test(environment, None);
    }

    #[test]
    fn sandbox_thread_links_scope_and_encode_both_route_segments() {
        let url = sandbox_thread_url(
            "https://linked.example.invalid/path?view=old#settings",
            "linked/env",
            "thread?detail",
        )
        .unwrap();
        assert_eq!(
            url.as_str(),
            "https://linked.example.invalid/linked%2Fenv/thread%3Fdetail"
        );
        assert!(sandbox_thread_url("file:///workspace", "linked", "thread").is_none());
    }

    fn rooted(id: &str) -> ProjectEntry {
        ProjectEntry {
            root: "/work/app".into(),
            ..entry(id, false)
        }
    }

    pub(super) fn action_thread() -> ThreadRow {
        let mut row = row("project");
        row.id = "thread-1".into();
        row
    }

    fn attached_scope(id: &str) -> TerminalScope {
        TerminalScope {
            owner: TerminalOwner::Attached,
            id: id.to_owned(),
        }
    }

    fn linked_scope(environment: &str, id: &str) -> TerminalScope {
        TerminalScope {
            owner: TerminalOwner::Linked(environment.to_owned()),
            id: id.to_owned(),
        }
    }

    fn build_action(close_on_success: bool) -> Script {
        Script {
            id: "build".to_owned(),
            name: "Build".to_owned(),
            command: "bun run build".to_owned(),
            close_on_success,
            ..Script::blank()
        }
    }

    fn action_shell(close_on_success: bool, root: bool) -> ShellView {
        let mut project = if root {
            rooted("project")
        } else {
            entry("project", false)
        };
        if !root {
            project.root.clear();
        }
        ShellView {
            project_entries: vec![project],
            rows: vec![action_thread()],
            project_scripts: HashMap::from([(
                "project".to_owned(),
                vec![build_action(close_on_success)],
            )]),
            ..ShellView::default()
        }
    }

    fn open_action_shell(
        cx: &mut gpui::TestAppContext,
        shell: ShellView,
    ) -> (
        Entity<MainView>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        let (view, calls, mut cx) = view(cx, Status::NotConnected);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(connected(shell), cx);
                this.selected_thread = Some("thread-1".to_owned());
            });
        });
        (view, calls, cx)
    }

    fn grant_terminal(view: &Entity<MainView>, cx: &mut gpui::VisualTestContext, allow: bool) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                let environment_id = this
                    .primary_environment_id
                    .clone()
                    .expect("primary environment");
                let state = if allow {
                    PermissionState::granted(ScopeRequirement::TerminalOperate)
                } else {
                    PermissionState::denied()
                };
                this.set_status(
                    Status::Permissions {
                        environment_id: environment_id.clone(),
                        generation: 1,
                        state: PermissionState::Unknown,
                    },
                    cx,
                );
                this.set_status(
                    Status::Permissions {
                        environment_id,
                        generation: 1,
                        state,
                    },
                    cx,
                );
            });
        });
    }

    fn taken(receiver: &async_channel::Receiver<Action>) -> Vec<Action> {
        std::iter::from_fn(|| receiver.try_recv().ok()).collect()
    }

    fn attached_terminal(actions: &[Action]) -> (String, String) {
        actions
            .iter()
            .find_map(|action| match action {
                Action::AttachTerminals(targets) => targets
                    .last()
                    .map(|target| (target.thread_id.clone(), target.terminal_id.clone())),
                _ => None,
            })
            .expect("terminal attach")
    }

    fn publish_terminal(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        thread_id: &str,
        terminal_id: &str,
        event: TerminalEvent,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Terminal {
                        thread_id: thread_id.to_owned(),
                        terminal_id: terminal_id.to_owned(),
                        event,
                    },
                    cx,
                );
            });
        });
    }

    fn publish_linked_terminal(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        environment: &str,
        thread_id: &str,
        terminal_id: &str,
        event: TerminalEvent,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::EnvironmentTerminal {
                        environment: environment.to_owned(),
                        thread_id: thread_id.to_owned(),
                        terminal_id: terminal_id.to_owned(),
                        event,
                    },
                    cx,
                );
            });
        });
    }

    #[gpui::test]
    fn a_successful_project_action_closes_the_terminal_it_opened(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        drain(&calls);
        click(cx, "project-action-run");
        let launched = taken(&calls);
        let (thread_id, terminal_id) = attached_terminal(&launched);
        assert_eq!(thread_id, "thread-1");
        assert!(launched.iter().any(|action| matches!(
            action,
            Action::AttachTerminals(targets)
                if targets.iter().any(|target| target.project_root == "/work/app"
                    && target.thread_id == "thread-1")
        )));
        publish_terminal(
            &view,
            cx,
            &thread_id,
            &terminal_id,
            TerminalEvent::Snapshot {
                history: String::new(),
                grid: None,
                exited: false,
            },
        );
        let writes = taken(&calls);
        assert!(writes.iter().any(|action| matches!(
            action,
            Action::TerminalWrite { thread_id, terminal_id: id, data }
                if thread_id == "thread-1"
                    && id == &terminal_id
                    && data == " bun run build && exit\r"
        )));
        publish_terminal(&view, cx, &thread_id, &terminal_id, TerminalEvent::Exited);
        let closed = taken(&calls);
        assert!(closed.iter().any(|action| matches!(
            action,
            Action::TerminalClose { thread_id, terminal_id: id }
                if thread_id == "thread-1" && id == &terminal_id
        )));
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .terminals
                .get(&attached_scope("thread-1"))
                .is_none_or(|terminals| !terminals.ids().any(|id| id == terminal_id))
        }));
    }

    #[gpui::test]
    fn a_failing_project_action_keeps_its_terminal(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        drain(&calls);
        click(cx, "project-action-run");
        let (thread_id, terminal_id) = attached_terminal(&taken(&calls));
        publish_terminal(
            &view,
            cx,
            &thread_id,
            &terminal_id,
            TerminalEvent::Snapshot {
                history: String::new(),
                grid: None,
                exited: false,
            },
        );
        drain(&calls);
        publish_terminal(
            &view,
            cx,
            &thread_id,
            &terminal_id,
            TerminalEvent::Output("error: build failed\r\n".to_owned()),
        );
        assert!(
            taken(&calls)
                .iter()
                .all(|action| !matches!(action, Action::TerminalClose { .. }))
        );
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .terminals
                .get(&attached_scope("thread-1"))
                .is_some_and(|terminals| terminals.ids().any(|id| id == terminal_id))
        }));
    }

    #[gpui::test]
    fn a_pending_project_action_keeps_the_terminal_it_captured(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(false, true));
        grant_terminal(&view, cx, true);
        drain(&calls);
        click(cx, "project-action-run");
        let (thread_id, terminal_id) = attached_terminal(&taken(&calls));
        let project_id = cx.update(|_, cx| {
            view.read(cx).pending_project_actions
                [&(attached_scope(&thread_id), terminal_id.clone())]
                .project_id
                .clone()
        });
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.selected_thread = Some("thread-other".to_owned());
                this.selected_project = Some("other-project".to_owned());
            });
        });
        publish_terminal(
            &view,
            cx,
            &thread_id,
            &terminal_id,
            TerminalEvent::Snapshot {
                history: String::new(),
                grid: None,
                exited: false,
            },
        );
        let writes = taken(&calls);
        assert!(writes.iter().any(|action| matches!(
            action,
            Action::TerminalWrite { thread_id, terminal_id: id, data }
                if thread_id == "thread-1"
                    && id == &terminal_id
                    && data == " bun run build\r"
        )));
        assert_eq!(project_id, "project");
        assert!(
            cx.update(|_, cx| { view.read(cx).selected_thread.as_deref() == Some("thread-other") })
        );
    }

    #[gpui::test]
    fn a_pending_project_action_does_not_follow_a_replaced_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        drain(&calls);
        click(cx, "project-action-run");
        let (thread_id, terminal_id) = attached_terminal(&taken(&calls));
        let mut replacement = connected(action_shell(true, true));
        if let Status::Connected { environment_id, .. } = &mut replacement {
            *environment_id = "replacement".to_owned();
        }
        cx.update(|_, cx| view.update(cx, |this, cx| this.set_status(replacement, cx)));
        grant_terminal(&view, cx, true);
        publish_terminal(
            &view,
            cx,
            &thread_id,
            &terminal_id,
            TerminalEvent::Snapshot {
                history: String::new(),
                grid: None,
                exited: false,
            },
        );
        assert!(
            taken(&calls)
                .iter()
                .all(|action| !matches!(action, Action::TerminalWrite { .. }))
        );
        assert!(cx.update(|_, cx| view.read(cx).pending_project_actions.is_empty()));
    }

    #[gpui::test]
    fn a_project_action_stays_disabled_without_terminal_permission(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, false);
        drain(&calls);
        draw(cx);
        assert!(cx.debug_bounds("project-action-disabled").is_some());
        assert!(cx.debug_bounds("project-action-run").is_none());
        click(cx, "project-action-disabled");
        assert!(taken(&calls).iter().all(|action| {
            !matches!(
                action,
                Action::AttachTerminals(_) | Action::TerminalWrite { .. }
            )
        }));
        let launched = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.launch_project_action("build", window, cx)
            })
        });
        assert!(!launched);
    }

    #[gpui::test]
    fn a_project_action_outside_the_thread_scope_does_not_run(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, false));
        grant_terminal(&view, cx, true);
        drain(&calls);
        draw(cx);
        assert!(cx.debug_bounds("project-action-out-of-scope").is_some());
        click(cx, "project-action-out-of-scope");
        assert!(taken(&calls).is_empty());
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        drain(&calls);
        let launched = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.launch_project_action("not-this-project", window, cx)
            })
        });
        assert!(!launched);
        assert!(taken(&calls).iter().all(|action| !matches!(
            action,
            Action::AttachTerminals(_) | Action::TerminalWrite { .. }
        )));
    }

    #[gpui::test]
    fn a_linked_transcript_without_a_terminal_runtime_is_unavailable(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        open_linked_threads_in_main(&view, cx);
        grant_terminal(&view, cx, true);
        let (linked_sender, _linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-actions", Some(linked_sender));
        synthetic_linked(
            &view,
            cx,
            "linked-actions",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        drain(&calls);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-actions", "thread-linked", window, cx);
            });
        });
        assert!(cx.update(|_, cx| view.read(cx).linked_thread.is_some()));
        drain(&calls);
        draw(cx);
        assert!(cx.debug_bounds("project-action-unavailable").is_some());
        assert!(cx.debug_bounds("project-action-run").is_none());
        click(cx, "project-action-unavailable");
        assert!(taken(&calls).iter().all(|action| {
            !matches!(
                action,
                Action::AttachTerminals(_) | Action::TerminalWrite { .. }
            )
        }));
        crate::environments::set_sender_for_test("linked-actions", None);
    }

    #[gpui::test]
    fn a_linked_project_action_runs_on_its_owning_environment_and_closes_on_success(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-actions-success", Some(linked_sender));
        synthetic_linked_project(
            &view,
            cx,
            "linked-actions-success",
            "thread-1",
            rooted("linked-project"),
            vec![build_action(true)],
            linked_action_permission(),
        );
        drain(&calls);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let project = &mut this.environments[0].projects[0];
                project.members.push(crate::projects::Member {
                    id: project.id.clone(),
                    root: "/work/linked-member".to_owned(),
                    ..Default::default()
                });
                project.id = "representative".to_owned();
                project.member_ids.push(project.id.clone());
                this.open_thread_target("linked-actions-success", "thread-1", window, cx);
            });
        });
        draw(cx);
        click(cx, "linked-panel-open-in-main");
        drain(&calls);
        draw(cx);
        assert!(cx.debug_bounds("project-action-run").is_some());

        // The real Run entry point must send the action to the linked connection only.
        click(cx, "project-action-run");
        let launched = taken(&linked);
        let (thread_id, terminal_id) = attached_terminal(&launched);
        assert_eq!(thread_id, "thread-1");
        assert!(launched.iter().any(|action| matches!(
            action,
            Action::AttachTerminals(targets)
                if targets.iter().any(|target| target.thread_id == "thread-1"
                    && target.project_root == "/work/linked-member")
        )));
        assert!(taken(&calls).iter().all(|action| !matches!(
            action,
            Action::AttachTerminals(_)
                | Action::TerminalWrite { .. }
                | Action::TerminalClose { .. }
        )));

        // Moving the attached selection must not retarget the captured linked terminal.
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.selected_thread = Some("thread-other".to_owned());
            });
        });
        publish_linked_terminal(
            &view,
            cx,
            "linked-actions-success",
            &thread_id,
            &terminal_id,
            TerminalEvent::Snapshot {
                history: String::new(),
                grid: None,
                exited: false,
            },
        );
        let writes = taken(&linked);
        assert!(writes.iter().any(|action| matches!(
            action,
            Action::TerminalWrite { thread_id, terminal_id: id, data }
                if thread_id == "thread-1"
                    && id == &terminal_id
                    && data == " bun run build && exit\r"
        )));

        publish_linked_terminal(
            &view,
            cx,
            "linked-actions-success",
            &thread_id,
            &terminal_id,
            TerminalEvent::Exited,
        );
        let closed = taken(&linked);
        assert!(closed.iter().any(|action| matches!(
            action,
            Action::TerminalClose { thread_id, terminal_id: id }
                if thread_id == "thread-1" && id == &terminal_id
        )));
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .terminals
                .get(&linked_scope("linked-actions-success", "thread-1"))
                .is_none_or(|terminals| !terminals.ids().any(|id| id == terminal_id))
        }));
        assert!(taken(&calls).iter().all(|action| !matches!(
            action,
            Action::AttachTerminals(_)
                | Action::TerminalWrite { .. }
                | Action::TerminalClose { .. }
        )));
        crate::environments::set_sender_for_test("linked-actions-success", None);
    }

    #[gpui::test]
    fn a_linked_project_action_requires_terminal_permission(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-actions-permission", Some(linked_sender));
        synthetic_linked_project(
            &view,
            cx,
            "linked-actions-permission",
            "thread-1",
            rooted("linked-project"),
            vec![build_action(true)],
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        drain(&calls);
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-actions-permission", "thread-1", window, cx);
            });
        });
        drain(&calls);
        drain(&linked);
        draw(cx);
        assert!(cx.debug_bounds("project-action-disabled").is_some());
        assert!(cx.debug_bounds("project-action-run").is_none());
        let assert_no_terminal_actions = || {
            assert!(!taken(&linked).iter().any(|action| matches!(
                action,
                Action::AttachTerminals(_)
                    | Action::TerminalWrite { .. }
                    | Action::TerminalClose { .. }
            )));
        };
        click(cx, "project-action-disabled");
        assert_no_terminal_actions();
        let launched = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.launch_project_action("build", window, cx)
            })
        });
        assert!(!launched);
        assert_no_terminal_actions();
        crate::environments::set_sender_for_test("linked-actions-permission", None);
    }

    #[gpui::test]
    fn terminal_events_stay_with_the_environment_that_owns_the_same_thread_id(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        drain(&calls);

        // The attached environment opens its own action terminal for thread-1.
        click(cx, "project-action-run");
        let (primary_thread, primary_terminal) = attached_terminal(&taken(&calls));
        assert_eq!(primary_thread, "thread-1");

        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-actions-isolation", Some(linked_sender));
        synthetic_linked_project(
            &view,
            cx,
            "linked-actions-isolation",
            "thread-1",
            rooted("linked-project"),
            vec![build_action(true)],
            linked_action_permission(),
        );
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-actions-isolation", "thread-1", window, cx);
            });
        });
        drain(&calls);
        draw(cx);
        click(cx, "project-action-run");
        let (linked_thread, linked_terminal) = attached_terminal(&taken(&linked));
        assert_eq!(linked_thread, "thread-1");
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .terminals
                .get(&attached_scope("thread-1"))
                .is_some_and(|terminals| terminals.ids().any(|id| id == primary_terminal))
        }));
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .terminals
                .get(&linked_scope("linked-actions-isolation", "thread-1"))
                .is_some_and(|terminals| terminals.ids().any(|id| id == linked_terminal))
        }));

        // Exiting the attached terminal must not close the linked environment's terminal.
        publish_terminal(
            &view,
            cx,
            &primary_thread,
            &primary_terminal,
            TerminalEvent::Exited,
        );
        assert!(taken(&calls).iter().any(|action| matches!(
            action,
            Action::TerminalClose { terminal_id, .. } if terminal_id == &primary_terminal
        )));
        assert!(
            taken(&linked)
                .iter()
                .all(|action| !matches!(action, Action::TerminalClose { .. }))
        );
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .terminals
                .get(&linked_scope("linked-actions-isolation", "thread-1"))
                .is_some_and(|terminals| terminals.ids().any(|id| id == linked_terminal))
        }));

        publish_linked_terminal(
            &view,
            cx,
            "linked-actions-isolation",
            &linked_thread,
            &linked_terminal,
            TerminalEvent::Exited,
        );
        assert!(taken(&linked).iter().any(|action| matches!(
            action,
            Action::TerminalClose { terminal_id, .. } if terminal_id == &linked_terminal
        )));
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .terminals
                .get(&linked_scope("linked-actions-isolation", "thread-1"))
                .is_none_or(|terminals| !terminals.ids().any(|id| id == linked_terminal))
        }));
        crate::environments::set_sender_for_test("linked-actions-isolation", None);
    }

    #[gpui::test]
    fn a_linked_project_action_outside_its_owning_scope_does_not_run(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-actions-scope", Some(linked_sender));
        synthetic_linked_project(
            &view,
            cx,
            "linked-actions-scope",
            "thread-1",
            entry("linked-project", false),
            vec![build_action(true)],
            linked_action_permission(),
        );
        drain(&calls);
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-actions-scope", "thread-1", window, cx);
            });
        });
        drain(&calls);
        drain(&linked);
        draw(cx);
        assert!(cx.debug_bounds("project-action-out-of-scope").is_some());
        assert!(cx.debug_bounds("project-action-run").is_none());
        click(cx, "project-action-out-of-scope");
        assert!(taken(&linked).is_empty());
        let launched = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.launch_project_action("build", window, cx)
            })
        });
        assert!(!launched);
        assert!(taken(&linked).is_empty());
        crate::environments::set_sender_for_test("linked-actions-scope", None);
    }

    #[gpui::test]
    fn a_failing_linked_project_action_keeps_its_terminal_and_output(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-actions-failure", Some(linked_sender));
        synthetic_linked_project(
            &view,
            cx,
            "linked-actions-failure",
            "thread-1",
            rooted("linked-project"),
            vec![build_action(true)],
            linked_action_permission(),
        );
        drain(&calls);
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-actions-failure", "thread-1", window, cx);
            });
        });
        drain(&calls);
        click(cx, "project-action-run");
        let (thread_id, terminal_id) = attached_terminal(&taken(&linked));
        publish_linked_terminal(
            &view,
            cx,
            "linked-actions-failure",
            &thread_id,
            &terminal_id,
            TerminalEvent::Snapshot {
                history: String::new(),
                grid: None,
                exited: false,
            },
        );
        drain(&linked);
        publish_linked_terminal(
            &view,
            cx,
            "linked-actions-failure",
            &thread_id,
            &terminal_id,
            TerminalEvent::Output("error: build failed\r\n".to_owned()),
        );
        assert!(
            taken(&linked)
                .iter()
                .all(|action| !matches!(action, Action::TerminalClose { .. }))
        );
        let terminal = cx
            .update(|_, cx| {
                view.read(cx)
                    .terminal_views
                    .get(&(
                        linked_scope("linked-actions-failure", "thread-1"),
                        terminal_id.clone(),
                    ))
                    .cloned()
            })
            .expect("linked terminal view");
        let text = cx.update(|_, cx| terminal.read(cx).screen_text());
        assert!(text.iter().any(|line| line.contains("error: build failed")));
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .terminals
                .get(&linked_scope("linked-actions-failure", "thread-1"))
                .is_some_and(|terminals| terminals.ids().any(|id| id == terminal_id))
        }));
        crate::environments::set_sender_for_test("linked-actions-failure", None);
    }

    #[gpui::test]
    fn a_linked_project_action_is_cancelled_when_its_thread_closes(cx: &mut gpui::TestAppContext) {
        let (view, calls, ref mut cx) = open_action_shell(cx, action_shell(true, true));
        grant_terminal(&view, cx, true);
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-actions-cancel", Some(linked_sender));
        synthetic_linked_project(
            &view,
            cx,
            "linked-actions-cancel",
            "thread-1",
            rooted("linked-project"),
            vec![build_action(true)],
            linked_action_permission(),
        );
        drain(&calls);
        open_linked_threads_in_main(&view, cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_target("linked-actions-cancel", "thread-1", window, cx);
            });
        });
        drain(&calls);
        click(cx, "project-action-run");
        let (thread_id, terminal_id) = attached_terminal(&taken(&linked));
        assert!(!cx.update(|_, cx| view.read(cx).pending_project_actions.is_empty()));

        click(cx, "linked-thread-close");
        assert!(cx.update(|_, cx| view.read(cx).pending_project_actions.is_empty()));
        drain(&linked);
        publish_linked_terminal(
            &view,
            cx,
            "linked-actions-cancel",
            &thread_id,
            &terminal_id,
            TerminalEvent::Snapshot {
                history: String::new(),
                grid: None,
                exited: false,
            },
        );
        assert!(
            taken(&linked)
                .iter()
                .all(|action| !matches!(action, Action::TerminalWrite { .. }))
        );
        crate::environments::set_sender_for_test("linked-actions-cancel", None);
    }

    #[test]
    fn the_sidebar_overlays_at_the_webs_breakpoint() {
        assert!(is_narrow(767.));
        assert!(!is_narrow(768.));
        assert_eq!(overlay_width(583.), 448.);
        assert_eq!(overlay_width(400.), 352.);
    }

    #[test]
    fn the_sidebar_width_stays_between_the_minimum_and_what_the_content_leaves() {
        assert_eq!(clamp_sidebar_width(100., 0., 1200.), 208.);
        assert_eq!(clamp_sidebar_width(300., 0., 1200.), 300.);
        assert_eq!(clamp_sidebar_width(900., 0., 1200.), 560.);
        assert_eq!(clamp_sidebar_width(300., 0., 800.), 208.);
        assert_eq!(clamp_sidebar_width(200., 251.4, 1200.), 252.);
        assert_eq!(clamp_sidebar_width(300., 251.4, 800.), 252.);
    }

    #[test]
    fn toggling_flips_only_the_state_for_the_viewport() {
        assert_eq!(toggled(true, true, false), (true, true));
        assert_eq!(toggled(true, false, true), (false, false));
        assert_eq!(toggled(false, true, false), (false, false));
        assert_eq!(toggled(false, true, true), (false, true));
    }

    fn entry(id: &str, scratch: bool) -> ProjectEntry {
        ProjectEntry {
            key: id.to_owned(),
            id: id.to_owned(),
            member_ids: vec![id.to_owned()],
            title: id.to_owned(),
            icon: crate::projects::ProjectIcon::for_title(""),
            pinned: false,
            scratch,
            root: String::new(),
            logical_key: None,
            remote: Vec::new(),
            members: Vec::new(),
            archived: false,
            repository: None,
        }
    }

    fn row(project_id: &str) -> ThreadRow {
        ThreadRow {
            environment: String::new(),
            id: project_id.to_owned(),
            project_id: project_id.to_owned(),
            project: project_id.to_owned(),
            title: String::new(),
            group: None,
            branch: None,
            worktree: false,
            provider_instance: String::new(),
            top: None,
            pr: None,
            section: Section::Active,
            model: String::new(),
            instance_history: Vec::new(),
            pr_lines: Vec::new(),
            last_error: None,
            worktree_path: None,
            has_run: false,
            updated_at_ms: None,
            unread: false,
            issues: Vec::new(),
            running_subagents: 0,
        }
    }

    #[test]
    fn the_card_names_its_project_from_the_group_or_the_row() {
        let mut thread = row("t");
        thread.project = "own".to_owned();
        assert_eq!(project_name(&thread, Some(&entry("group", false))), "group");
        assert_eq!(project_name(&thread, None), "own");
    }

    #[gpui::test]
    fn sidebar_rows_show_terminal_issue_subagent_and_unread_content(cx: &mut gpui::TestAppContext) {
        let mut thread = row("project");
        thread.id = "thread-1".into();
        thread.title = "Native content".into();
        thread.updated_at_ms = Some(1_700_000_000_000);
        thread.unread = true;
        thread.running_subagents = 3;
        thread.issues = vec![ThreadIssue {
            key: "#7".into(),
            title: "Native bug".into(),
            url: "https://example.invalid/issues/7".into(),
        }];
        let shell = ShellView {
            rows: vec![thread],
            project_entries: vec![entry("project", false)],
            ..ShellView::default()
        };
        let (view, calls, ref mut cx) = view(cx, connected(shell));
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::TerminalMetadata {
                        environment: "primary-real".into(),
                        running_by_thread: std::collections::BTreeMap::from([(
                            "thread-1".into(),
                            2,
                        )]),
                    },
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("row-terminals-thread-1").is_some());
        assert!(cx.debug_bounds("row-issues-thread-1").is_some());
        assert!(cx.debug_bounds("row-subagents-thread-1").is_some());
        assert!(cx.debug_bounds("row-unread-thread-1").is_some());

        click(cx, "thread-1");
        assert!(cx.debug_bounds("row-unread-thread-1").is_none());
        let actions = std::iter::from_fn(|| calls.try_recv().ok()).collect::<Vec<_>>();
        let visit = actions
            .iter()
            .find_map(|action| match action {
                Action::Call { payload, .. } if payload["type"] == "thread.visit" => Some(payload),
                _ => None,
            })
            .expect("opening the row records the visit");
        assert_eq!(visit["threadId"], "thread-1");
        assert_eq!(
            visit["visitedAt"],
            crate::connection_diagnosis::iso(1_700_000_000_000)
        );
    }

    #[gpui::test]
    fn a_group_heading_starts_a_draft_in_that_group(cx: &mut gpui::TestAppContext) {
        let group = ThreadGroup {
            id: "launch".to_owned(),
            name: "Launch week".to_owned(),
        };
        let mut first = row("project");
        first.id = "thread-1".to_owned();
        first.title = "First".to_owned();
        first.group = Some(group.clone());
        let mut second = row("project");
        second.id = "thread-2".to_owned();
        second.title = "Second".to_owned();
        second.group = Some(group.clone());
        let shell = ShellView {
            project_entries: vec![entry("project", false)],
            rows: vec![first, second],
            ..ShellView::default()
        };
        let (view, _calls, ref mut cx) = view(cx, connected(shell));
        cx.update(|_, cx| {
            view.update(cx, |view, _| {
                view.providers = Some(
                    Catalog::decode(serde_json::json!({
                        "settings": {"threadGroupsEnabled": true},
                        "environment": {"capabilities": {"threadGroups": true}}
                    }))
                    .unwrap(),
                );
                view.session_permissions.insert(
                    "primary-real".to_owned(),
                    PermissionState::granted(ScopeRequirement::OrchestrationOperate),
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("thread-group-1-launch").is_some());

        click(cx, "thread-group-new-1-launch");
        let (draft_group, selected_thread, selected_project) = cx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.draft_group.clone(),
                view.selected_thread.clone(),
                view.selected_project.clone(),
            )
        });
        assert_eq!(draft_group, Some(group));
        assert_eq!(selected_thread, None);
        assert_eq!(selected_project.as_deref(), Some("project"));
        assert!(cx.update(|_, cx| view.read(cx).collapsed_groups.is_empty()));
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.open_thread(Some("thread-1".to_owned()), cx)
            })
        });
        cx.update(|_, cx| view.update(cx, |view, cx| view.go_back(cx)));
        assert!(cx.update(|_, cx| view.read(cx).draft_group.is_none()));

        cx.update(|_, cx| {
            view.update(cx, |view, _| {
                view.providers = Some(
                    Catalog::decode(serde_json::json!({
                        "settings": {"threadGroupsEnabled": false},
                        "environment": {"capabilities": {"threadGroups": true}}
                    }))
                    .unwrap(),
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("thread-group-1-launch").is_none());
    }

    fn group(id: &str, name: &str) -> ThreadGroup {
        ThreadGroup {
            id: id.to_owned(),
            name: name.to_owned(),
        }
    }

    fn grouped_row(id: &str, project_id: &str, group: ThreadGroup, section: Section) -> ThreadRow {
        let mut thread = row(project_id);
        thread.id = id.to_owned();
        thread.title = id.to_owned();
        thread.group = Some(group);
        thread.section = section;
        thread
    }

    fn grouped_shell(groups: &[ThreadGroup]) -> ShellView {
        let launch = &groups[0];
        let mut rows = vec![
            grouped_row("thread-1", "project", launch.clone(), Section::Active),
            grouped_row("thread-2", "other", launch.clone(), Section::Active),
        ];
        for (index, extra) in groups.iter().skip(1).enumerate() {
            rows.push(grouped_row(
                &format!("extra-{index}"),
                "project",
                extra.clone(),
                Section::Active,
            ));
        }
        // The archive list must not be swept into group writes.
        let archive_threads = vec![crate::settings_archive::Thread {
            id: "archived-1".to_owned(),
            project_id: "other".to_owned(),
            title: "Archived".to_owned(),
            ..Default::default()
        }];
        ShellView {
            projects: 2,
            threads: rows.len() + archive_threads.len(),
            rows,
            project_entries: vec![entry("project", false), entry("other", false)],
            archive_threads: archive_threads.into(),
            ..Default::default()
        }
    }

    fn enable_thread_groups(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        enabled: bool,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |view, _| {
                view.providers = Some(
                    Catalog::decode(serde_json::json!({
                        "settings": {"threadGroupsEnabled": enabled},
                        "environment": {"capabilities": {"threadGroups": true}}
                    }))
                    .unwrap(),
                );
            });
        });
    }

    fn set_thread_groups_capability(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        supported: bool,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |view, _| {
                view.providers = Some(
                    Catalog::decode(serde_json::json!({
                        "settings": {"threadGroupsEnabled": true},
                        "environment": {"capabilities": {"threadGroups": supported}}
                    }))
                    .unwrap(),
                );
            });
        });
    }

    fn grant_group_permission(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        state: PermissionState,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |view, _| {
                view.session_permissions
                    .insert("primary-real".to_owned(), state);
            });
        });
    }

    fn right_click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_mouse_down(point, gpui::MouseButton::Right, gpui::Modifiers::default());
        cx.simulate_mouse_up(point, gpui::MouseButton::Right, gpui::Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn group_calls(calls: &async_channel::Receiver<Action>) -> Vec<(u64, serde_json::Value)> {
        std::iter::from_fn(|| calls.try_recv().ok())
            .filter_map(|action| match action {
                Action::Call {
                    token,
                    call: Call::DispatchCommand,
                    payload,
                } if payload["type"] == "thread.group.set" => Some((token, payload)),
                _ => None,
            })
            .collect()
    }

    fn set_group_dialog_name(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        name: &str,
    ) {
        let input = cx
            .update(|_, cx| view.read(cx).group_dialog_input())
            .unwrap();
        cx.update(|window, cx| {
            input.update(cx, |input, cx| input.set_value(name, window, cx));
        });
        draw(cx);
    }

    fn reply_group(
        view: &Entity<MainView>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        event: CallEvent,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_status(Status::Call { token, event }, cx);
            });
        });
        draw(cx);
    }

    #[gpui::test]
    fn group_heading_clicks_cover_rename_ungroup_and_partial_failures(
        cx: &mut gpui::TestAppContext,
    ) {
        let launch = group("launch", "Launch week");
        let (view, calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        draw(cx);
        assert!(cx.debug_bounds("thread-group-new-1-launch").is_some());

        right_click(cx, "thread-group-1-launch");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).group_dialog_request()),
            Some(group_menu::Request::Rename)
        );
        click(cx, "thread-group-cancel");
        assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_none()));
        assert!(group_calls(&calls).is_empty());

        right_click(cx, "thread-group-1-launch");
        cx.simulate_keystrokes("down down enter");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).group_dialog_request()),
            Some(group_menu::Request::Dissolve)
        );
        click(cx, "thread-group-confirm");
        let calls = group_calls(&calls);
        assert_eq!(calls.len(), 2, "archived threads are left alone");
        let expected = serde_json::json!({"id": "launch", "name": "Launch week"});
        for (_, payload) in &calls {
            assert_eq!(payload["group"], serde_json::Value::Null);
            assert_eq!(payload["expectedGroup"], expected);
        }
        let mut ids: Vec<_> = calls
            .iter()
            .map(|(_, payload)| payload["threadId"].as_str().unwrap())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, ["thread-1", "thread-2"]);

        reply_group(
            &view,
            cx,
            calls[0].0,
            CallEvent::Done(serde_json::json!({})),
        );
        assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_some()));
        reply_group(
            &view,
            cx,
            calls[1].0,
            CallEvent::Failed("expectedGroup mismatch".to_owned()),
        );
        assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_none()));
        assert!(cx.update(|_, cx| view.read(cx).group_operation.is_none()));
        assert!(cx.update(|_, cx| view.read(cx).group_calls.is_empty()));
        assert!(
            cx.update(|_, cx| view.read(cx).shell().unwrap().rows[0].group.is_some()),
            "the failed member stays unchanged; successful writes arrive from the shell"
        );
    }

    #[gpui::test]
    fn row_menu_creates_a_group_and_cancel_sends_nothing(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        draw(cx);

        right_click(cx, "thread-1");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).group_dialog_request()),
            Some(group_menu::Request::Add)
        );
        click(cx, "thread-group-cancel");
        assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_none()));
        assert!(group_calls(&calls).is_empty());

        let design = group("design", "Design");
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_status(connected(grouped_shell(&[launch, design])), cx);
            });
        });
        draw(cx);
        right_click(cx, "thread-1");
        cx.simulate_keystrokes("down enter down enter");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).group_dialog_request()),
            Some(group_menu::Request::Add)
        );
        set_group_dialog_name(&view, cx, "Fresh group");
        click(cx, "thread-group-confirm");
        let calls = group_calls(&calls);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1["threadId"], "thread-1");
        assert_eq!(calls[0].1["group"]["name"], "Fresh group");
        assert_ne!(calls[0].1["group"]["id"], "launch");
        assert_ne!(calls[0].1["group"]["id"], "design");
        assert_eq!(
            calls[0].1["expectedGroup"],
            serde_json::json!({"id": "launch", "name": "Launch week"})
        );
    }

    #[gpui::test]
    fn group_management_is_gated_by_permission_capability_and_connection(
        cx: &mut gpui::TestAppContext,
    ) {
        let launch = group("launch", "Launch week");
        let (view, calls, ref mut cx) = view(cx, connected(grouped_shell(&[launch])));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(&view, cx, PermissionState::denied());
        draw(cx);
        assert!(cx.debug_bounds("thread-group-1-launch").is_some());
        assert!(cx.debug_bounds("thread-group-new-1-launch").is_none());
        assert!(!cx.update(|_, cx| view.read(cx).can_manage_thread_groups()));
        right_click(cx, "thread-group-1-launch");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_none()));
        assert!(group_calls(&calls).is_empty());

        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        enable_thread_groups(&view, cx, false);
        draw(cx);
        assert!(!cx.update(|_, cx| view.read(cx).thread_group_menu_available()));
        assert!(cx.debug_bounds("thread-group-1-launch").is_none());

        set_thread_groups_capability(&view, cx, false);
        draw(cx);
        assert!(!cx.update(|_, cx| view.read(cx).thread_group_menu_available()));
        assert!(!cx.update(|_, cx| view.read(cx).can_manage_thread_groups()));

        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        cx.update(|_, cx| view.update(cx, |view, cx| view.set_status(Status::NotConnected, cx)));
        draw(cx);
        assert!(!cx.update(|_, cx| view.read(cx).can_manage_thread_groups()));
        assert!(group_calls(&calls).is_empty());
    }

    #[gpui::test]
    fn rename_and_remove_use_the_group_each_thread_observed(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let design = group("design", "Design");
        let (view, calls, ref mut cx) =
            view(cx, connected(grouped_shell(&[launch.clone(), design])));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        draw(cx);

        right_click(cx, "thread-group-1-launch");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).group_dialog_request()),
            Some(group_menu::Request::Rename)
        );
        set_group_dialog_name(&view, cx, "Launch");
        click(cx, "thread-group-confirm");
        let sent = group_calls(&calls);
        assert_eq!(sent.len(), 2);
        for (_, payload) in &sent {
            assert_eq!(
                payload["group"],
                serde_json::json!({"id": "launch", "name": "Launch"})
            );
            assert_eq!(
                payload["expectedGroup"],
                serde_json::json!({"id": "launch", "name": "Launch week"})
            );
        }
        for (token, _) in sent {
            reply_group(&view, cx, token, CallEvent::Done(serde_json::json!({})));
        }
        assert!(cx.update(|_, cx| view.read(cx).group_operation.is_none()));

        right_click(cx, "thread-1");
        cx.simulate_keystrokes("down down enter");
        let sent = group_calls(&calls);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1["threadId"], "thread-1");
        assert_eq!(sent[0].1["group"], serde_json::Value::Null);
        assert_eq!(
            sent[0].1["expectedGroup"],
            serde_json::json!({"id": "launch", "name": "Launch week"})
        );
    }

    #[gpui::test]
    fn group_rename_reaches_each_environment_and_skips_archived(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        let mut linked_one = grouped_row(
            "thread-1",
            "linked-project",
            launch.clone(),
            Section::Active,
        );
        linked_one.environment = "group-reach-linked".to_owned();
        let mut linked_two = grouped_row(
            "linked-2",
            "linked-project",
            launch.clone(),
            Section::Active,
        );
        linked_two.environment = "group-reach-linked".to_owned();
        let hidden = crate::settings_archive::Thread {
            id: "linked-hidden".to_owned(),
            project_id: "linked-project".to_owned(),
            group: Some(launch.clone()),
            ..Default::default()
        };
        let archived = crate::settings_archive::Thread {
            id: "archived-linked".to_owned(),
            project_id: "linked-project".to_owned(),
            group: Some(launch.clone()),
            archived_at: Some("2026-01-01T00:00:00Z".to_owned()),
            ..Default::default()
        };
        synthetic_group_environment(
            &view,
            cx,
            "group-reach-linked",
            true,
            vec![linked_one, linked_two],
            std::sync::Arc::from(vec![hidden, archived]),
            true,
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        let (linked_sender, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("group-reach-linked", Some(linked_sender));
        draw(cx);

        right_click(cx, "thread-group-1-launch");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).group_dialog_request()),
            Some(group_menu::Request::Rename)
        );
        set_group_dialog_name(&view, cx, "Launch");
        click(cx, "thread-group-confirm");

        let local = group_calls(&calls);
        let mut local_ids: Vec<_> = local
            .iter()
            .map(|(_, payload)| payload["threadId"].as_str().unwrap())
            .collect();
        local_ids.sort_unstable();
        assert_eq!(local_ids, ["thread-1", "thread-2"]);

        let remote = group_calls(&linked_calls);
        let mut remote_ids: Vec<_> = remote
            .iter()
            .map(|(_, payload)| payload["threadId"].as_str().unwrap())
            .collect();
        remote_ids.sort_unstable();
        assert_eq!(remote_ids, ["linked-2", "linked-hidden", "thread-1"]);
        for (_, payload) in local.iter().chain(&remote) {
            assert_eq!(
                payload["group"],
                serde_json::json!({"id": "launch", "name": "Launch"})
            );
            assert_eq!(
                payload["expectedGroup"],
                serde_json::json!({"id": "launch", "name": "Launch week"})
            );
        }
        crate::environments::set_sender_for_test("group-reach-linked", None);
    }

    #[gpui::test]
    fn group_menus_follow_each_environments_toggle_and_permission(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, _calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        let mut linked = grouped_row("linked-1", "linked-project", launch, Section::Active);
        linked.environment = "group-toggle-linked".to_owned();
        synthetic_group_environment(
            &view,
            cx,
            "group-toggle-linked",
            true,
            vec![linked],
            Default::default(),
            false,
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        draw(cx);

        let targets = cx.update(|_, cx| view.read(cx).group_targets_for_group("launch"));
        assert!(
            targets
                .iter()
                .all(|target| target.environment != "group-toggle-linked")
        );
        let target = cx
            .update(|_, cx| {
                view.read(cx)
                    .group_target_for_thread("group-toggle-linked", "linked-1")
            })
            .unwrap();
        let (available, enabled, _) = cx.update(|_, cx| view.read(cx).thread_menu_state(&target));
        assert!(!available);
        assert!(!enabled);

        synthetic_group_environment(
            &view,
            cx,
            "group-toggle-linked",
            true,
            vec![{
                let mut row = grouped_row(
                    "linked-1",
                    "linked-project",
                    group("launch", "Launch week"),
                    Section::Active,
                );
                row.environment = "group-toggle-linked".to_owned();
                row
            }],
            Default::default(),
            true,
            true,
            PermissionState::denied(),
        );
        let (available, enabled, _) = cx.update(|_, cx| view.read(cx).thread_menu_state(&target));
        assert!(available);
        assert!(!enabled);
    }

    fn linked_group_row(environment: &str, id: &str, group: &ThreadGroup) -> ThreadRow {
        let mut row = grouped_row(id, "linked-project", group.clone(), Section::Active);
        row.environment = environment.to_owned();
        row
    }

    #[gpui::test]
    fn group_rename_settles_when_one_environment_rejects(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        synthetic_group_environment(
            &view,
            cx,
            "group-reject-linked",
            true,
            vec![linked_group_row("group-reject-linked", "linked-1", &launch)],
            Default::default(),
            true,
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        let (linked_sender, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("group-reject-linked", Some(linked_sender));
        draw(cx);
        let targets = cx.update(|_, cx| view.read(cx).group_targets_for_group("launch"));
        assert!(
            targets
                .iter()
                .any(|target| target.environment == "group-reject-linked"),
            "{targets:?}"
        );
        right_click(cx, "thread-group-1-launch");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        set_group_dialog_name(&view, cx, "Launch");
        click(cx, "thread-group-confirm");

        let local = group_calls(&calls);
        let remote = group_calls(&linked_calls);
        assert_eq!(local.len(), 2);
        assert_eq!(remote.len(), 1);
        for (token, _) in local {
            reply_group(&view, cx, token, CallEvent::Done(serde_json::json!({})));
        }
        reply_group(
            &view,
            cx,
            remote[0].0,
            CallEvent::Failed("expectedGroup mismatch".to_owned()),
        );
        assert!(cx.update(|_, cx| view.read(cx).group_operation.is_none()));
        assert!(cx.update(|_, cx| view.read(cx).group_calls.is_empty()));
        crate::environments::set_sender_for_test("group-reject-linked", None);
    }

    #[gpui::test]
    fn group_rename_reports_an_offline_member_without_writing_it(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        synthetic_group_environment(
            &view,
            cx,
            "group-offline-linked",
            false,
            vec![linked_group_row(
                "group-offline-linked",
                "linked-1",
                &launch,
            )],
            Default::default(),
            true,
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        let (linked_sender, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("group-offline-linked", Some(linked_sender));
        draw(cx);
        right_click(cx, "thread-group-1-launch");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        set_group_dialog_name(&view, cx, "Launch");
        click(cx, "thread-group-confirm");

        let local = group_calls(&calls);
        assert_eq!(local.len(), 2);
        assert!(group_calls(&linked_calls).is_empty());
        for (token, _) in local {
            reply_group(&view, cx, token, CallEvent::Done(serde_json::json!({})));
        }
        assert!(cx.update(|_, cx| view.read(cx).group_operation.is_none()));
        crate::environments::set_sender_for_test("group-offline-linked", None);
    }

    #[gpui::test]
    fn popout_windows_restore_their_thread_to_the_main_window(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, _calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        draw(cx);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.open_thread(Some("thread-1".to_owned()), cx)
            })
        });
        draw(cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "primary-real".to_owned(),
                    "thread-1".to_owned(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        draw(cx);
        assert_eq!(cx.update(|_, cx| view.read(cx).popouts.len()), 1);
        assert!(cx.update(|_, cx| cx.windows().len() >= 2));
        assert!(cx.debug_bounds("popout-placeholder").is_some());

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.close_thread_popout("primary-real", "thread-1", cx)
            })
        });
        cx.run_until_parked();
        draw(cx);
        assert!(cx.update(|_, cx| view.read(cx).popouts.is_empty()));
        assert_eq!(cx.update(|_, cx| cx.windows().len()), 1);
        assert!(cx.debug_bounds("popout-placeholder").is_none());
    }

    #[gpui::test]
    fn popout_send_dispatches_and_restores_the_composer(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        draw(cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "primary-real".to_owned(),
                    "thread-1".to_owned(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        let composer = cx.update(|_, cx| view.read(cx).popouts[0].composer.clone());
        cx.update(|window, cx| {
            composer.update(cx, |composer, cx| composer.set_value("hello", window, cx))
        });
        cx.update(|_, cx| view.update(cx, |this, cx| this.popout_send(this.popouts[0].key, cx)));
        let (token, payload) = std::iter::from_fn(|| calls.try_recv().ok())
            .find_map(|action| match action {
                Action::Call {
                    token,
                    call: Call::DispatchCommand,
                    payload,
                } if popout::owns(token) => Some((token, payload)),
                _ => None,
            })
            .expect("the pop-out dispatches its message");
        assert_eq!(payload["type"], "message.dispatch");
        assert_eq!(payload["threadId"], "thread-1");
        assert_eq!(payload["text"], "hello");
        assert!(cx.update(|_, cx| view.read(cx).popouts[0].sending));

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Call {
                        token,
                        event: CallEvent::Done(serde_json::json!({})),
                    },
                    cx,
                );
            })
        });
        cx.run_until_parked();
        let (sending, value) = cx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.popouts[0].sending,
                view.popouts[0].composer.read(cx).value(),
            )
        });
        assert!(!sending);
        assert!(value.is_empty());
    }

    #[gpui::test]
    fn popout_transcript_uses_its_own_subscription(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, _calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        draw(cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "primary-real".to_owned(),
                    "thread-1".to_owned(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        let key = cx.update(|_, cx| view.read(cx).popouts[0].key);
        let entry = Entry {
            id: "entry-1".to_owned(),
            kind: Kind::User,
            text: Arc::from("hello"),
        };
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Thread {
                        key,
                        id: "thread-1".to_owned(),
                        transcript: Ok(vec![entry]),
                    },
                    cx,
                );
            })
        });
        let (popout, main) = cx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.popouts[0].transcript.clone(),
                view.transcript
                    .as_ref()
                    .map(|transcript| transcript.id.clone()),
            )
        });
        assert_eq!(popout.unwrap().unwrap()[0].text.as_ref(), "hello");
        assert!(main.is_none(), "the main window's subscription is separate");
    }

    #[gpui::test]
    fn popout_windows_close_with_the_main_window(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, _calls, ref mut cx) =
            view(cx, connected(grouped_shell(std::slice::from_ref(&launch))));
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        draw(cx);
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "primary-real".to_owned(),
                    "thread-1".to_owned(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| view.read(cx).popouts.len()), 1);
        let main = cx.update(|_, cx| view.read(cx).notification_window.window_id());
        cx.update(|_, cx| view.update(cx, |this, cx| this.on_popout_window_closed(main, cx)));
        assert!(cx.update(|_, cx| view.read(cx).popouts.is_empty()));
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| cx.windows().len()), 1);
    }

    #[gpui::test]
    fn popout_menu_requires_the_labs_switch_and_the_attached_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, _calls, ref mut cx) = view(cx, connected(ShellView::default()));
        assert!(!cx.update(|_, cx| {
            view.read(cx)
                .thread_popout_menu_available_for("primary-real")
        }));
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .thread_popout_menu_available_for("primary-real")
        }));
        assert!(!cx.update(|_, cx| { view.read(cx).thread_popout_menu_available_for("linked-a") }));
    }

    #[gpui::test]
    fn linked_popouts_are_keyed_by_environment_and_thread(cx: &mut gpui::TestAppContext) {
        let mut primary_row = row("project");
        primary_row.id = "same".into();
        primary_row.title = "Primary title".into();
        let shell = ShellView {
            project_entries: vec![entry("project", false)],
            rows: vec![primary_row],
            ..ShellView::default()
        };
        let (view, primary, ref mut cx) = view(cx, connected(shell));
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-popout-a", Some(linked_sender));
        synthetic_popout_environment(
            &view,
            cx,
            "linked-popout-a",
            "same",
            "Linked title",
            popout_operate_permission(),
        );
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout("primary-real".into(), "same".into(), window, cx);
                this.open_thread_popout("linked-popout-a".into(), "same".into(), window, cx);
            })
        });
        cx.run_until_parked();
        let (primary_key, linked_key) = cx.update(|_, cx| {
            let view = view.read(cx);
            assert_eq!(view.popouts.len(), 2);
            let primary = view
                .popouts
                .iter()
                .find(|popout| popout.environment == "primary-real")
                .expect("primary pop-out");
            let linked = view
                .popouts
                .iter()
                .find(|popout| popout.environment == "linked-popout-a")
                .expect("linked pop-out");
            assert_eq!(primary.thread_id, "same");
            assert_eq!(linked.thread_id, "same");
            assert_ne!(primary.key, linked.key);
            (primary.key, linked.key)
        });
        drain(&primary);
        drain(&linked);
        let entry = |id: &str, text: &str| Entry {
            id: id.to_owned(),
            kind: Kind::Assistant,
            text: Arc::from(text),
        };
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Thread {
                        key: primary_key,
                        id: "same".to_owned(),
                        transcript: Ok(vec![entry("primary-entry", "from primary")]),
                    },
                    cx,
                );
                this.set_status(
                    Status::EnvironmentThread {
                        key: linked_key,
                        environment: "linked-popout-a".to_owned(),
                        thread_id: "same".to_owned(),
                        transcript: Ok(vec![entry("linked-entry", "from linked")]),
                    },
                    cx,
                );
            });
        });
        let (primary_text, linked_text, main_transcript) = cx.update(|_, cx| {
            let view = view.read(cx);
            let text = |environment: &str| {
                view.popouts
                    .iter()
                    .find(|popout| popout.environment == environment)
                    .and_then(|popout| popout.transcript.clone())
                    .and_then(Result::ok)
                    .map(|entries| entries[0].text.to_string())
            };
            (
                text("primary-real"),
                text("linked-popout-a"),
                view.transcript.is_some(),
            )
        });
        assert_eq!(primary_text.as_deref(), Some("from primary"));
        assert_eq!(linked_text.as_deref(), Some("from linked"));
        assert!(
            !main_transcript,
            "secondary subscriptions stay out of the main route"
        );

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.close_thread_popout("primary-real", "same", cx)
            })
        });
        cx.run_until_parked();
        drain(&primary);
        let composer = cx.update(|_, cx| view.read(cx).popouts[0].composer.clone());
        cx.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.set_value("hello linked", window, cx)
            })
        });
        cx.update(|_, cx| view.update(cx, |this, cx| this.popout_send(primary_key, cx)));
        assert!(
            linked.try_recv().is_err(),
            "a closed pop-out cannot send another window's draft"
        );
        cx.update(|_, cx| view.update(cx, |this, cx| this.popout_send(linked_key, cx)));
        let (token, payload) = std::iter::from_fn(|| linked.try_recv().ok())
            .find_map(|action| match action {
                Action::Call {
                    token,
                    call: Call::DispatchCommand,
                    payload,
                } if popout::owns(token) => Some((token, payload)),
                _ => None,
            })
            .expect("the linked pop-out dispatches on its owning connection");
        assert_eq!(payload["type"], "message.dispatch");
        assert_eq!(payload["threadId"], "same");
        assert_eq!(payload["text"], "hello linked");
        assert!(
            primary.try_recv().is_err(),
            "the primary connection is untouched"
        );
        assert!(cx.update(|_, cx| view.read(cx).popouts[0].sending));

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Call {
                        token,
                        event: CallEvent::Done(serde_json::json!({})),
                    },
                    cx,
                );
            });
        });
        cx.run_until_parked();
        let (sending, value) = cx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.popouts[0].sending,
                view.popouts[0].composer.read(cx).value(),
            )
        });
        assert!(!sending);
        assert!(value.is_empty());
        crate::environments::set_sender_for_test("linked-popout-a", None);
    }

    #[gpui::test]
    fn linked_popout_opens_from_the_row_menu_and_returns_to_the_linked_main_route(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary, ref mut cx) = view(cx, connected(ShellView::default()));
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-popout-menu", Some(linked_sender));
        synthetic_popout_environment(
            &view,
            cx,
            "linked-popout-menu",
            "thread-linked",
            "Linked title",
            popout_operate_permission(),
        );
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        draw(cx);
        right_click(cx, "linked-popout-menu:thread-linked");
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        draw(cx);
        let popout_window = cx.update(|_, cx| {
            let view = view.read(cx);
            assert_eq!(view.popouts.len(), 1);
            assert_eq!(view.popouts[0].environment, "linked-popout-menu");
            assert_eq!(view.popouts[0].thread_id, "thread-linked");
            assert_eq!(view.popouts[0].title, "Linked title");
            view.popouts[0].window
        });
        assert!(cx.update(|_, cx| cx.windows().len() >= 2));
        drain(&linked);

        let mut popout_cx = gpui::VisualTestContext::from_window(popout_window, &cx.cx);
        popout_cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        popout_cx.run_until_parked();
        let point = popout_cx
            .debug_bounds("popout-return")
            .expect("the linked pop-out has a return action")
            .center();
        popout_cx.simulate_click(point, gpui::Modifiers::default());
        popout_cx.run_until_parked();
        cx.run_until_parked();
        draw(cx);

        assert!(cx.update(|_, cx| view.read(cx).popouts.is_empty()));
        let linked_thread = cx
            .update(|_, cx| view.read(cx).linked_thread.clone())
            .expect("the linked thread returns to the main route");
        assert_eq!(linked_thread.environment, "linked-popout-menu");
        assert_eq!(linked_thread.thread_id, "thread-linked");
        assert!(cx.debug_bounds("linked-thread-close").is_some());
        let actions: Vec<_> = std::iter::from_fn(|| recv_thread_action(&linked)).collect();
        assert!(actions.iter().any(|action| matches!(
            action,
            Action::SubscribeThread {
                thread_id: None,
                ..
            }
        )));
        assert!(actions.iter().any(|action| matches!(
            action,
            Action::SelectThread(Some(id)) if id == "thread-linked"
        )));
        assert!(primary.try_recv().is_err());
        crate::environments::set_sender_for_test("linked-popout-menu", None);
    }

    #[gpui::test]
    fn linked_popout_send_requires_the_owning_environments_permission(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary, ref mut cx) = view(cx, connected(ShellView::default()));
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-popout-read", Some(linked_sender));
        synthetic_popout_environment(
            &view,
            cx,
            "linked-popout-read",
            "thread-linked",
            "Linked title",
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "linked-popout-read".into(),
                    "thread-linked".into(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| view.read(cx).popouts.len()), 1);
        drain(&linked);
        let composer = cx.update(|_, cx| view.read(cx).popouts[0].composer.clone());
        cx.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.set_value("not allowed", window, cx)
            })
        });
        cx.update(|_, cx| view.update(cx, |this, cx| this.popout_send(this.popouts[0].key, cx)));
        assert!(linked.try_recv().is_err());
        assert!(primary.try_recv().is_err());
        assert!(!cx.update(|_, cx| view.read(cx).popouts[0].sending));

        let (denied_sender, denied) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-popout-denied", Some(denied_sender));
        synthetic_popout_environment(
            &view,
            cx,
            "linked-popout-denied",
            "thread-linked",
            "Linked title",
            PermissionState::denied(),
        );
        assert!(!cx.update(|_, cx| {
            view.read(cx)
                .thread_popout_menu_available_for("linked-popout-denied")
        }));
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "linked-popout-denied".into(),
                    "thread-linked".into(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| view.read(cx).popouts.len()), 1);
        assert!(
            denied.try_recv().is_err(),
            "read permission is required to open"
        );
        crate::environments::set_sender_for_test("linked-popout-read", None);
        crate::environments::set_sender_for_test("linked-popout-denied", None);
    }

    #[gpui::test]
    fn linked_popout_close_and_disconnect_release_the_owning_subscription(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary, ref mut cx) = view(cx, connected(ShellView::default()));
        let (linked_sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-popout-close", Some(linked_sender));
        synthetic_popout_environment(
            &view,
            cx,
            "linked-popout-close",
            "thread-linked",
            "Linked title",
            popout_operate_permission(),
        );
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "linked-popout-close".into(),
                    "thread-linked".into(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        let key = cx.update(|_, cx| view.read(cx).popouts[0].key);
        drain(&primary);
        drain(&linked);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.close_thread_popout("linked-popout-close", "thread-linked", cx)
            })
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).popouts.is_empty()));
        assert!(matches!(
            recv_thread_action(&linked),
            Some(Action::SubscribeThread { key: released, thread_id: None }) if released == key
        ));
        assert!(primary.try_recv().is_err());

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "linked-popout-close".into(),
                    "thread-linked".into(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        let key = cx.update(|_, cx| view.read(cx).popouts[0].key);
        drain(&linked);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Environment(EnvironmentProjects {
                        id: "linked-popout-close".to_owned(),
                        label: "Linked".to_owned(),
                        url: "https://linked.example.invalid".to_owned(),
                        connected: false,
                        machine: MachineKind::Laptop,
                        projects: Vec::new(),
                        thread_titles: Default::default(),
                        project_scripts: Default::default(),
                        thread_scopes: Default::default(),
                        notification_activities: Vec::new(),
                        relationships: Default::default(),
                        side_threads: Default::default(),
                        thread_groups: false,
                        thread_groups_supported: false,
                        rows: Vec::new(),
                        group_threads: Default::default(),
                    }),
                    cx,
                );
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).popouts.is_empty()));
        assert!(matches!(
            recv_thread_action(&linked),
            Some(Action::SubscribeThread { key: released, thread_id: None }) if released == key
        ));
        assert!(primary.try_recv().is_err());
        crate::environments::set_sender_for_test("linked-popout-close", None);
    }

    #[gpui::test]
    fn a_primary_reconnect_does_not_clear_a_linked_popouts_send(cx: &mut gpui::TestAppContext) {
        let mut primary_row = row("project");
        primary_row.id = "same".into();
        primary_row.title = "Primary title".into();
        let shell = ShellView {
            project_entries: vec![entry("project", false)],
            rows: vec![primary_row],
            ..ShellView::default()
        };
        let (view, _primary, ref mut cx) = view(cx, connected(shell));
        let (linked_sender, _linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-popout-reconnect", Some(linked_sender));
        synthetic_popout_environment(
            &view,
            cx,
            "linked-popout-reconnect",
            "same",
            "Linked title",
            popout_operate_permission(),
        );
        cx.update(|_, cx| view.update(cx, |this, _| this.popout_windows_enabled = true));
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout("primary-real".into(), "same".into(), window, cx);
                this.open_thread_popout(
                    "linked-popout-reconnect".into(),
                    "same".into(),
                    window,
                    cx,
                );
            })
        });
        cx.run_until_parked();
        let (primary_index, linked_index) = cx.update(|_, cx| {
            let view = view.read(cx);
            (
                view.popouts
                    .iter()
                    .position(|popout| popout.environment == "primary-real")
                    .expect("primary pop-out"),
                view.popouts
                    .iter()
                    .position(|popout| popout.environment == "linked-popout-reconnect")
                    .expect("linked pop-out"),
            )
        });
        let primary_token = (1_u64 << 30) + 900;
        let linked_token = (1_u64 << 30) + 901;
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.popouts[primary_index].sending = true;
                this.popouts[primary_index].send_token = Some(primary_token);
                this.popouts[linked_index].sending = true;
                this.popouts[linked_index].send_token = Some(linked_token);
            });
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(Status::Failed("primary offline".to_owned()), cx)
            });
        });
        let (primary_send, linked_send) = cx.update(|_, cx| {
            let view = view.read(cx);
            (
                (
                    view.popouts[primary_index].sending,
                    view.popouts[primary_index].send_token,
                ),
                (
                    view.popouts[linked_index].sending,
                    view.popouts[linked_index].send_token,
                ),
            )
        });
        assert_eq!(primary_send, (false, None));
        assert_eq!(linked_send, (true, Some(linked_token)));
        crate::environments::set_sender_for_test("linked-popout-reconnect", None);
    }

    #[gpui::test]
    fn linked_provider_subagent_popouts_stay_read_only(cx: &mut gpui::TestAppContext) {
        let (view, _primary, ref mut cx) = view(cx, connected(ShellView::default()));
        let (linked_sender, _linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-popout-subagent", Some(linked_sender));
        synthetic_popout_environment(
            &view,
            cx,
            "linked-popout-subagent",
            "thread-linked",
            "Linked title",
            popout_operate_permission(),
        );
        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                if let Some(environment) = this
                    .environments
                    .iter_mut()
                    .find(|environment| environment.id == "linked-popout-subagent")
                {
                    environment.side_threads.insert(
                        "thread-linked".to_owned(),
                        crate::side_thread::Kind::ProviderSubagent,
                    );
                }
                this.popout_windows_enabled = true;
            });
        });
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.open_thread_popout(
                    "linked-popout-subagent".into(),
                    "thread-linked".into(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
        let popout_window = cx.update(|_, cx| view.read(cx).popouts[0].window);
        let mut popout_cx = gpui::VisualTestContext::from_window(popout_window, &cx.cx);
        popout_cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        popout_cx.run_until_parked();
        assert!(popout_cx.debug_bounds("provider-subagent-bar").is_some());
        assert!(popout_cx.debug_bounds("popout-send").is_none());
        crate::environments::set_sender_for_test("linked-popout-subagent", None);
    }

    #[gpui::test]
    fn an_environment_change_cancels_an_in_flight_group_write(cx: &mut gpui::TestAppContext) {
        let launch = group("launch", "Launch week");
        let (view, calls, ref mut cx) = view(cx, connected(grouped_shell(&[launch])));
        enable_thread_groups(&view, cx, true);
        grant_group_permission(
            &view,
            cx,
            PermissionState::granted(ScopeRequirement::OrchestrationOperate),
        );
        draw(cx);

        right_click(cx, "thread-1");
        cx.simulate_keystrokes("down enter");
        draw(cx);
        set_group_dialog_name(&view, cx, "Fresh group");
        click(cx, "thread-group-confirm");
        let sent = group_calls(&calls);
        assert_eq!(sent.len(), 1);
        assert!(cx.update(|_, cx| view.read(cx).group_operation.is_some()));

        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_status(
                    Status::Connected {
                        label: "Other".to_owned(),
                        machine: MachineKind::Desktop,
                        can_pin: true,
                        environment_id: "other-environment".to_owned(),
                        shell: Some(ShellView::default()),
                    },
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| view.read(cx).group_operation.is_none()));
        assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_none()));
        assert!(cx.update(|_, cx| view.read(cx).group_calls.is_empty()));

        reply_group(&view, cx, sent[0].0, CallEvent::Done(serde_json::json!({})));
        assert!(cx.update(|_, cx| view.read(cx).group_operation.is_none()));
        assert!(group_calls(&calls).is_empty());
    }

    #[test]
    fn long_branches_lose_their_middle() {
        assert_eq!(middle_truncate("main", 10), "main");
        assert_eq!(
            middle_truncate("yordis/t3/token-security-comprison", 12),
            "yordis\u{2026}rison"
        );
        assert_eq!(middle_truncate("abcdefgh", 2), "abcdefgh");
        let badge = PrBadge {
            state: PrState::Open,
            stack: false,
            text: "19".to_owned(),
            url: None,
            opens_list: false,
            repository: None,
        };
        let plain = branch_budget(300., true, None, true);
        assert!(branch_budget(300., true, Some(&badge), true) < plain);
        assert!(branch_budget(448., true, None, true) > plain);
    }

    #[test]
    fn shelves_list_only_what_the_web_does() {
        let in_section = |id: &str, section| ThreadRow { section, ..row(id) };
        let rows = vec![
            in_section("p", Section::Pinned),
            in_section("a", Section::Active),
            in_section("w", Section::Working),
            in_section("s", Section::Settled),
        ];
        let shelf = |section, expanded| Shelf {
            section,
            count: 1,
            expanded,
        };
        assert_eq!(top_rows(&rows), [0, 1]);
        assert_eq!(
            shelves(&rows, [false; 3]),
            [
                shelf(Section::Working, false),
                shelf(Section::Settled, false)
            ]
        );
        assert_eq!(
            shelves(&rows, [true, false, true]),
            [shelf(Section::Working, true), shelf(Section::Settled, true)]
        );
        assert_eq!(shelf_rows(&rows, Section::Settled, true, None), [3]);
        assert!(shelf_rows(&rows, Section::Settled, false, None).is_empty());
        assert!(shelf_rows(&rows, Section::Settled, false, Some(("", "w"))).is_empty());
        assert_eq!(
            shelf_rows(&rows, Section::Settled, false, Some(("", "s"))),
            [3]
        );
        assert!(shelves(&[], [true; 3]).is_empty());

        let settled: Vec<ThreadRow> = (0..40)
            .map(|i| in_section(&format!("s{i}"), Section::Settled))
            .collect();
        let all = shelf_rows(&settled, Section::Settled, true, None);
        let first = settled_window(&all, &settled, 10, None);
        assert_eq!((first.rows.len(), first.more), (10, 25));
        let open = settled_window(&all, &settled, 10, Some(("", "s30")));
        assert_eq!((open.rows.len(), open.rows[10], open.more), (11, 30, 25));
        let last = settled_window(&all, &settled, 35, None);
        assert_eq!((last.rows.len(), last.more), (35, 5));
        assert_eq!(settled_window(&all, &settled, 40, None).more, 0);
    }

    #[test]
    fn scratch_reads_as_no_project_and_is_found_in_the_entries() {
        let mut none = entry("none", true);
        none.title = "Whatever the server titled it".to_owned();
        assert_eq!(project_label(Some(&none)), "No project");
        assert_eq!(project_label(Some(&entry("alpha", false))), "alpha");
        assert_eq!(project_label(None), "");
        let entries = [entry("alpha", false), none];
        assert_eq!(scratch_entry(&entries).map(|e| e.id.as_str()), Some("none"));
        assert!(scratch_entry(&entries[..1]).is_none());
        assert_eq!(
            ProjectTrigger::new("alpha", true, Rc::default()).name,
            "No project"
        );
        assert_eq!(
            ProjectTrigger::new("alpha", false, Rc::default()).name,
            "alpha"
        );
    }

    fn notification_activity(thread_id: &str) -> thread_notifications::ThreadNotificationActivity {
        thread_notifications::ThreadNotificationActivity {
            thread_id: thread_id.to_owned(),
            title: format!("Thread {thread_id}"),
            attention: None,
            settled: false,
            completed_at_ms: None,
            background_wake: false,
            stop_requested: false,
            archived: false,
            snoozed: false,
            last_visited_at_ms: None,
        }
    }

    fn completed_activity(thread_id: &str) -> thread_notifications::ThreadNotificationActivity {
        thread_notifications::ThreadNotificationActivity {
            settled: true,
            completed_at_ms: Some(100),
            ..notification_activity(thread_id)
        }
    }

    fn notification_status(
        environment_id: &str,
        activities: Vec<thread_notifications::ThreadNotificationActivity>,
    ) -> Status {
        Status::Connected {
            label: "Primary".to_owned(),
            machine: MachineKind::Desktop,
            can_pin: true,
            environment_id: environment_id.to_owned(),
            shell: Some(ShellView {
                notification_activities: activities,
                ..ShellView::default()
            }),
        }
    }

    fn notification_view(
        cx: &mut gpui::TestAppContext,
        platform: std::sync::Arc<thread_notifications::testing::MockNotificationPlatform>,
    ) -> (
        Entity<MainView>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (view, mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(1100.), px(780.)));
            MainView::new_with_notification_platform(
                Status::NotConnected,
                actions,
                platform,
                window,
                cx,
            )
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_notification_preferences(
                    crate::settings::NotificationMode::Notifications,
                    false,
                    cx,
                )
            })
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    notification_status("primary-real", vec![notification_activity("thread-1")]),
                    cx,
                )
            })
        });
        cx.run_until_parked();
        cx.deactivate_window();
        (view, calls, cx)
    }

    #[gpui::test]
    fn desktop_delivery_waits_for_background_permission_and_badges_the_dock(
        cx: &mut gpui::TestAppContext,
    ) {
        let platform =
            std::sync::Arc::new(thread_notifications::testing::MockNotificationPlatform::new());
        platform.set_permission_script([Ok(NotificationPermission::Granted)]);
        let (view, _calls, ref mut cx) = notification_view(cx, platform.clone());

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    notification_status("primary-real", vec![completed_activity("thread-1")]),
                    cx,
                )
            })
        });
        cx.run_until_parked();

        let deliveries = platform.deliveries();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].environment_id, "primary-real");
        assert_eq!(deliveries[0].thread_id, "thread-1");
        assert_eq!(platform.badges(), [1]);
        assert_eq!(platform.permission_calls(), 2, "the grant is confirmed");
    }

    #[gpui::test]
    fn denied_permission_does_not_deliver_or_badge(cx: &mut gpui::TestAppContext) {
        let platform =
            std::sync::Arc::new(thread_notifications::testing::MockNotificationPlatform::new());
        platform.set_permission_script([Ok(NotificationPermission::Denied)]);
        let (view, _calls, ref mut cx) = notification_view(cx, platform.clone());

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    notification_status("primary-real", vec![completed_activity("thread-1")]),
                    cx,
                )
            })
        });
        cx.run_until_parked();

        assert!(platform.deliveries().is_empty());
        assert!(platform.badges().is_empty());
        assert_eq!(platform.permission_calls(), 1);
    }

    #[gpui::test]
    fn revocation_between_permission_reads_does_not_deliver(cx: &mut gpui::TestAppContext) {
        let platform =
            std::sync::Arc::new(thread_notifications::testing::MockNotificationPlatform::new());
        platform.set_permission_script([
            Ok(NotificationPermission::Granted),
            Ok(NotificationPermission::Denied),
        ]);
        let (view, _calls, ref mut cx) = notification_view(cx, platform.clone());

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    notification_status("primary-real", vec![completed_activity("thread-1")]),
                    cx,
                )
            })
        });
        cx.run_until_parked();

        assert!(platform.deliveries().is_empty());
        assert!(platform.badges().is_empty());
        assert_eq!(platform.permission_calls(), 2);
    }

    #[gpui::test]
    fn late_permission_replies_are_fenced_by_focus_mode_and_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let platform =
            std::sync::Arc::new(thread_notifications::testing::MockNotificationPlatform::new());
        let (view, _calls, ref mut cx) = notification_view(cx, platform.clone());
        let event = || thread_notifications::ObservedNotification {
            environment_id: "primary-real".to_owned(),
            activity: completed_activity("thread-1"),
            kind: thread_notifications::ThreadNotificationKind::Completion,
        };
        let fence = |view: &Entity<MainView>, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let view = view.read(cx);
                NotificationDeliveryFence {
                    generation: view
                        .notification_delivery_generation
                        .load(Ordering::Relaxed),
                    environment_id: "primary-real".to_owned(),
                    settings: NotificationSettingsSnapshot {
                        mode: view.notification_mode,
                        in_app: view.in_app_notifications,
                    },
                }
            })
        };

        let focused = fence(&view, cx);
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.apply_notification_permission(
                    NotificationPermissionResult {
                        fence: focused,
                        events: vec![event()],
                        permission: Ok(NotificationPermission::Granted),
                    },
                    cx,
                )
            })
        });
        assert!(platform.deliveries().is_empty(), "focus changed");

        cx.deactivate_window();
        let changed_mode = fence(&view, cx);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_notification_preferences(crate::settings::NotificationMode::Off, false, cx)
            })
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.apply_notification_permission(
                    NotificationPermissionResult {
                        fence: changed_mode,
                        events: vec![event()],
                        permission: Ok(NotificationPermission::Granted),
                    },
                    cx,
                )
            })
        });
        assert!(platform.deliveries().is_empty(), "mode changed");

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_notification_preferences(
                    crate::settings::NotificationMode::Notifications,
                    false,
                    cx,
                )
            })
        });
        let changed_environment = fence(&view, cx);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    notification_status(
                        "other-environment",
                        vec![notification_activity("thread-1")],
                    ),
                    cx,
                )
            })
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.apply_notification_permission(
                    NotificationPermissionResult {
                        fence: changed_environment,
                        events: vec![event()],
                        permission: Ok(NotificationPermission::Granted),
                    },
                    cx,
                )
            })
        });
        assert!(platform.deliveries().is_empty(), "environment changed");
    }

    #[gpui::test]
    fn clicking_a_native_notification_uses_common_thread_navigation(cx: &mut gpui::TestAppContext) {
        let platform =
            std::sync::Arc::new(thread_notifications::testing::MockNotificationPlatform::new());
        platform.set_permission_script([Ok(NotificationPermission::Granted)]);
        let (view, calls, ref mut cx) = notification_view(cx, platform.clone());

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    notification_status("primary-real", vec![completed_activity("thread-1")]),
                    cx,
                )
            })
        });
        cx.run_until_parked();
        let notification = platform.deliveries().pop().expect("delivered");
        while calls.try_recv().is_ok() {}

        platform.activate(&notification.id);
        cx.run_until_parked();

        let actions = std::iter::from_fn(|| calls.try_recv().ok()).collect::<Vec<_>>();
        assert!(
            actions.contains(&Action::SelectThread(Some("thread-1".to_owned()))),
            "{actions:?}"
        );
        assert_eq!(platform.badges(), [1, 0]);
    }

    #[gpui::test]
    fn linked_notifications_keep_primary_and_linked_same_thread_ids_separate(
        cx: &mut gpui::TestAppContext,
    ) {
        let platform =
            std::sync::Arc::new(thread_notifications::testing::MockNotificationPlatform::new());
        platform.set_permission_script([
            Ok(NotificationPermission::Granted),
            Ok(NotificationPermission::Granted),
            Ok(NotificationPermission::Granted),
            Ok(NotificationPermission::Granted),
        ]);
        let (view, _calls, ref mut cx) = notification_view(cx, platform.clone());
        synthetic_linked(
            &view,
            cx,
            "linked-activity",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        let baseline = |view: &Entity<MainView>, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                view.update(cx, |this, cx| {
                    this.set_status(
                        notification_status(
                            "primary-real",
                            vec![
                                notification_activity("thread-1"),
                                notification_activity("same"),
                            ],
                        ),
                        cx,
                    );
                    this.set_status(
                        linked_activity_snapshot(
                            "linked-activity",
                            vec![notification_activity("same")],
                        ),
                        cx,
                    );
                });
            });
            cx.run_until_parked();
        };
        baseline(&view, cx);
        assert!(platform.deliveries().is_empty());

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    notification_status(
                        "primary-real",
                        vec![
                            notification_activity("thread-1"),
                            completed_activity("same"),
                        ],
                    ),
                    cx,
                );
                this.set_status(
                    linked_activity_snapshot("linked-activity", vec![completed_activity("same")]),
                    cx,
                );
            });
        });
        cx.run_until_parked();

        let deliveries = platform.deliveries();
        let mut ids = deliveries
            .iter()
            .map(|notification| notification.id.as_str())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        assert_eq!(ids, ["linked-activity:same", "primary-real:same"]);
        assert!(platform.badges().contains(&2));

        baseline(&view, cx);
        assert_eq!(
            platform.deliveries().len(),
            2,
            "an unchanged snapshot is not announced twice"
        );

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Permissions {
                        environment_id: "linked-activity".to_owned(),
                        generation: 1,
                        state: PermissionState::denied(),
                    },
                    cx,
                );
            });
        });
        cx.run_until_parked();
        assert_eq!(
            platform.badges().last(),
            Some(&1),
            "the linked notification leaves the badge when read permission is lost"
        );

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    linked_activity_snapshot(
                        "linked-activity",
                        vec![thread_notifications::ThreadNotificationActivity {
                            settled: true,
                            completed_at_ms: Some(200),
                            ..completed_activity("same")
                        }],
                    ),
                    cx,
                );
            });
        });
        cx.run_until_parked();
        assert_eq!(platform.deliveries().len(), 2);

        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_status(
                    Status::Permissions {
                        environment_id: "linked-activity".to_owned(),
                        generation: 1,
                        state: PermissionState::granted(ScopeRequirement::OrchestrationRead),
                    },
                    cx,
                );
            });
        });
        cx.run_until_parked();
        assert_eq!(
            platform.deliveries().len(),
            2,
            "activity observed while access was lost is not announced on re-grant"
        );
    }

    #[gpui::test]
    fn linked_environment_snapshots_feed_notifications(cx: &mut gpui::TestAppContext) {
        let platform =
            std::sync::Arc::new(thread_notifications::testing::MockNotificationPlatform::new());
        let (view, primary, ref mut cx) = notification_view(cx, platform.clone());
        let (sender, linked) = async_channel::unbounded();
        crate::environments::set_sender_for_test("linked-snapshot", Some(sender));
        synthetic_linked(
            &view,
            cx,
            "linked-snapshot",
            true,
            PermissionState::granted(ScopeRequirement::OrchestrationRead),
        );
        linked_snapshot_activity(
            &view,
            cx,
            "linked-snapshot",
            vec![notification_activity("same")],
        );
        cx.run_until_parked();
        assert!(platform.deliveries().is_empty());

        linked_snapshot_activity(
            &view,
            cx,
            "linked-snapshot",
            vec![completed_activity("same")],
        );
        cx.run_until_parked();

        let deliveries = platform.deliveries();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].id, "linked-snapshot:same");
        assert_eq!(platform.badges().last(), Some(&1));
        drain(&primary);
        drain(&linked);
        platform.activate(&deliveries[0].id);
        cx.run_until_parked();
        assert_eq!(
            linked.try_recv().unwrap(),
            Action::SelectThread(Some("same".into()))
        );
        assert!(
            !std::iter::from_fn(|| primary.try_recv().ok())
                .any(|action| matches!(action, Action::SelectThread(Some(_))))
        );
        assert_eq!(platform.badges().last(), Some(&0));
        assert!(cx.platform().opened_url().is_none());
        crate::environments::set_sender_for_test("linked-snapshot", None);
    }

    #[test]
    fn active_project_prefers_a_live_pick_then_the_newest_real_project() {
        let shell = ShellView {
            project_entries: vec![
                entry("alpha", false),
                entry("none", true),
                entry("beta", false),
            ],
            rows: vec![row("none"), row("gone"), row("beta")],
            ..ShellView::default()
        };
        let id = |selected| active_project(selected, &shell).map(|e| e.id.as_str());
        assert_eq!(id(Some("alpha")), Some("alpha"));
        assert_eq!(id(Some("gone")), Some("beta"));
        assert_eq!(id(None), Some("beta"));
        let empty = ShellView {
            project_entries: vec![entry("none", true), entry("alpha", false)],
            ..ShellView::default()
        };
        assert_eq!(
            active_project(None, &empty).map(|e| e.id.as_str()),
            Some("alpha")
        );
    }

    #[gpui::test]
    fn composer_dictation_button_starts_finishes_and_inserts(cx: &mut gpui::TestAppContext) {
        let (view, _calls, ref mut cx) = view(cx, connected(ShellView::default()));
        let audio_state = Rc::new(RefCell::new(
            crate::dictation::testing::FakeAudioState::default(),
        ));
        let audio = Box::new(crate::dictation::testing::FakeAudio {
            state: audio_state.clone(),
        });
        let (sender, actions) = async_channel::unbounded();
        let settings = crate::settings_voice::VoiceSettings {
            speech_streaming: true,
            ..crate::settings_voice::VoiceSettings::default()
        };
        let status = crate::voice_input::TranscriptionStatus {
            supported: true,
            reason: String::new(),
            supports_streaming: true,
            supports_buffered_streaming: false,
            supports_translation: false,
            supports_language_detection: true,
            languages: vec!["en".to_owned()],
        };
        view.update(cx, |view, cx| {
            view.set_dictation_audio_for_test(audio);
            view.start_dictation_for_test(
                crate::settings_voice::Destination::Environment {
                    id: "primary".to_owned(),
                },
                Some(sender),
                Some(status),
                settings,
                cx,
            );
        });
        draw(cx);
        assert!(cx.read(|app| view.read(app).dictation.active()));
        assert!(matches!(
            actions.try_recv().unwrap(),
            Action::VoiceStream {
                command: crate::connection::VoiceStreamCommand::Start { .. },
                ..
            }
        ));
        assert!(cx.debug_bounds("composer-dictation").is_some());

        click(cx, "composer-dictation");
        assert_eq!(
            cx.read(|app| view.read(app).dictation.phase),
            crate::dictation::Phase::Finishing
        );
        assert!(matches!(
            actions.try_recv().unwrap(),
            Action::VoiceStream {
                command: crate::connection::VoiceStreamCommand::Finish,
                ..
            }
        ));

        let token = cx.read(|app| view.read(app).dictation.token.unwrap());
        view.update(cx, |view, cx| {
            view.set_status(
                Status::Call {
                    token,
                    event: CallEvent::Done(serde_json::json!({"text": "dictated words"})),
                },
                cx,
            );
        });
        cx.advance_clock(Duration::from_millis(40));
        cx.run_until_parked();
        draw(cx);
        let text = cx.read(|app| view.read(app).composer.read(app).value().to_string());
        assert!(text.contains("dictated words"));
    }

    #[gpui::test]
    fn composer_copy_follows_the_runtime_language(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let mut project = entry("project", false);
        project.root = "/work/app".to_owned();
        let shell = ShellView {
            projects: 1,
            project_entries: vec![project],
            ..ShellView::default()
        };
        let (view, _calls, ref mut cx) = view(cx, connected(shell));
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.env_modes
                    .insert("project".to_owned(), EnvMode::Worktree);
                this.branches.insert(
                    "/work/app".to_owned(),
                    Some(Branch {
                        name: Some("main".to_owned()),
                        is_remote: Some(false),
                    }),
                );
                cx.notify();
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("branch-From main (remote)").is_some());
        assert!(cx.debug_bounds("workspace-New worktree").is_some());
        assert!(cx.debug_bounds("permissions-Full access").is_some());

        let _spanish = crate::localization::test_locale("es");
        cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
        draw(cx);
        assert!(cx.debug_bounds("branch-Desde main (remota)").is_some());
        assert!(cx.debug_bounds("workspace-Nuevo worktree").is_some());
        assert!(cx.debug_bounds("permissions-Acceso completo").is_some());
    }
}
