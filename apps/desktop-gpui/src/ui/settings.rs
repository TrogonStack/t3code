//! The web's Settings route (`_chat.settings.tsx`) as an `AppRouteModal`, with its section
//! navigation (`SettingsSidebarNav.tsx`) and the General tab (`GeneralSettingsPanel`).

mod about_panel;
mod access_devices_panel;
mod access_panel;
mod appearance_panel;
mod appearance_themes;
mod appearance_typography;
mod archive_panel;
mod broker_sandboxes_panel;
mod components;
pub(crate) mod confirm_dialog;
mod connections_panel;
mod devices_panel;
mod diagnostics_panel;
mod diffs_panel;
mod keybindings_panel;
mod labs_panel;
mod maintenance_panel;
mod mcp_server_dialog;
mod mcp_sign_in_dialog;
mod model_chips;
mod open_source_licenses;
mod projects_panel;
mod providers_panel;
mod resource_monitor_panel;
mod sandboxes_panel;
mod scheduled_tasks_panel;
mod scope_inheritance;
mod scope_pickers;
mod scoped_panel;
mod secret_field;
mod secrets_panel;
mod sidebar_layout_drag;
mod sidebar_row_preview;
mod snapshot_panel;
mod source_control_panel;
mod telemetry_export_panel;
#[cfg(test)]
mod test_support;
mod theme_dialogs;
pub(crate) mod tokens;
mod tools_panel;
mod wizard;

use super::add_to_machine::Notice;
use super::*;
use crate::assets::SNAP_SHOT;
use crate::localization::settings_text as tr;
use crate::settings::{
    self as model, DeviceSettings, FollowUp, GroupingMode, Language, NAV_GROUPS, NavigationEntry,
    NotificationMode, QuitMode, SearchItem, Section, SendShortcut, SortOrder, TimeFormat,
};
use crate::thread_notifications::{
    DEFAULT_NOTIFICATION_DESCRIPTION, NotificationModeChoice, NotificationPermissionUi,
    SharedThreadNotificationPlatform,
};
use access_panel::AccessPanel;
use appearance_panel::AppearancePanel;
use appearance_typography::AppearanceTypography;
use archive_panel::ArchivePanel;
use components::{
    HoverHandler, KeyHandler, Menu, PickHandler, SelectTrigger, close_button, disclosure,
    ghost_button, group, popup_shell, reset_button, reset_button_labeled, row, section,
    select_menu, select_menu_checked, switch,
};
use confirm_dialog::{ConfirmSpec, confirm_dialog};
pub(crate) use connections_panel::owns as owns_connections_call;
use connections_panel::{ConnectionsEvent, ConnectionsPanel};
use devices_panel::DevicesPanel;
use diagnostics_panel::DiagnosticsPanel;
use diffs_panel::DiffsPanel;
use gpui::{ClickEvent, FocusHandle, KeyBinding, KeyDownEvent, ScrollHandle, Subscription};
use keybindings_panel::KeybindingsPanel;
use labs_panel::{LabsEvent, LabsPanel};
use maintenance_panel::{MaintenanceEvent, MaintenancePanel};
pub use projects_panel::ProjectsData;
use projects_panel::{ProjectsEvent, ProjectsPanel};
use providers_panel::ProvidersPanel;
use resource_monitor_panel::ResourceMonitorPanel;
use sandboxes_panel::{SandboxesEvent, SandboxesPanel};
use scheduled_tasks_panel::{ScheduledTasksEvent, ScheduledTasksPanel};
use scope_pickers::ScopeBar;
use scoped_panel::{Page, ScopedPanel};
use secrets_panel::SecretsPanel;
use snapshot_panel::SnapShotPanel;
use source_control_panel::SourceControlPanel;
use std::collections::HashMap;
use std::rc::Rc;
use tokens::Tokens;
use tools_panel::{ToolsEvent, ToolsPanel};

const CONTEXT: &str = "SettingsPage";

fn sync_placeholder(input: &Entity<InputState>, source: &str, window: &mut Window, cx: &mut App) {
    let translated = tr(source);
    if input.read(cx).presentation().placeholder().as_ref() != translated.as_str() {
        input.update(cx, |state, cx| {
            state.set_placeholder(translated, window, cx)
        });
    }
}

fn enabled_count(enabled: usize, total: usize) -> String {
    crate::localization::format_slots(
        "7d79f3ae32610465",
        &[&enabled.to_string(), &total.to_string()],
    )
    .unwrap_or_else(|| format!("{enabled} of {total} on"))
}
/// `SettingsSidebarNav`'s `w-60`.
const NAV_WIDTH: f32 = 240.;
/// `SettingsRow` switches to two columns from a `32rem` container.
const ROW_WIDE: f32 = 512.;
/// `WorkspacePageContainer` `max-w-4xl`.
const CONTENT_MAX: f32 = 896.;

actions!(settings, [CloseSettings, FocusSettingsSearch]);

/// Escape closes the modal; `cmd-f` is the nav's "focus search" shortcut.
pub fn bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("escape", CloseSettings, Some(CONTEXT)),
        KeyBinding::new("cmd-f", FocusSettingsSearch, Some(CONTEXT)),
    ]
}

/// Whether the primary modifier prints as the Command symbol (`isMacPlatform`).
const MAC: bool = cfg!(target_os = "macos");

fn chat_row(
    title: &'static str,
    description: impl IntoElement,
    reset: Option<AnyElement>,
    control: AnyElement,
    wide: bool,
    cx: &App,
) -> gpui::Div {
    let title = tr(title);
    let selector = format!("chat-row-{title}");
    row(title, description, reset, control, wide, cx).debug_selector(move || selector.clone())
}

fn chat_section(title: &'static str, group: impl IntoElement) -> gpui::Div {
    let title = tr(title);
    let selector = format!("chat-section-{title}");
    section(title, group).debug_selector(move || selector.clone())
}

/// The selects of the General and Chat tabs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Notifications,
    Navigation,
    ProjectOrder,
    Quit,
    Language,
    Time,
    SendShortcut,
    FollowUp,
    SideThreadOpenTarget,
    ToolCalls,
    ScreenReaderAnnouncements,
}

impl Pick {
    fn id(self) -> &'static str {
        match self {
            Self::Notifications => "settings-thread-notifications",
            Self::Navigation => "settings-navigation-entries",
            Self::ProjectOrder => "settings-project-order",
            Self::Quit => "settings-quit-shortcut",
            Self::Language => "settings-language",
            Self::Time => "settings-time-format",
            Self::SendShortcut => "settings-send-shortcut",
            Self::FollowUp => "settings-follow-up-behavior",
            Self::SideThreadOpenTarget => "settings-side-thread-open-target",
            Self::ToolCalls => "settings-tool-call-visibility",
            Self::ScreenReaderAnnouncements => "settings-screen-reader-announcements",
        }
    }

    /// `w-full sm:w-56`, `sm:w-44`, `sm:w-40`, `sm:w-40`, `sm:w-40`, `sm:w-48`.
    fn width(self) -> f32 {
        match self {
            Self::Notifications => 224.,
            Self::Navigation => 176.,
            Self::ProjectOrder => 176.,
            Self::Quit | Self::Language | Self::Time | Self::ToolCalls => 160.,
            Self::ScreenReaderAnnouncements => 192.,
            Self::SendShortcut | Self::FollowUp | Self::SideThreadOpenTarget => 0.,
        }
    }

    /// `w-auto min-w-0` (SettingsPanels.tsx Chat tab): sized by the label.
    fn auto_width(self) -> bool {
        matches!(
            self,
            Self::SendShortcut | Self::FollowUp | Self::SideThreadOpenTarget
        )
    }

    fn labels(self) -> Vec<String> {
        match self {
            Self::Notifications => NotificationMode::ALL
                .iter()
                .map(|m| tr(m.label()))
                .collect(),
            Self::Navigation => NavigationEntry::NATIVE
                .iter()
                .map(|entry| tr(entry.label()))
                .collect(),
            Self::ProjectOrder => SortOrder::ALL.iter().map(|m| tr(m.label())).collect(),
            Self::Quit => QuitMode::ALL.iter().map(|m| tr(m.label())).collect(),
            Self::Language => Language::menu_labels(),
            Self::Time => TimeFormat::ALL.iter().map(|m| tr(m.label())).collect(),
            Self::SendShortcut => SendShortcut::ALL
                .iter()
                .map(|mode| match mode {
                    SendShortcut::Enter => tr("Enter"),
                    SendShortcut::ModEnterMultiline => crate::localization::format(
                        "76fe26bbd888a7eb",
                        &[("modifierLabel", crate::settings::mod_label(MAC))],
                    )
                    .unwrap_or_else(|| mode.menu_label(MAC).to_owned()),
                    SendShortcut::ModEnter => crate::localization::format(
                        "1c1ab7ec5097e10c",
                        &[("modifierLabel", crate::settings::mod_label(MAC))],
                    )
                    .unwrap_or_else(|| mode.menu_label(MAC).to_owned()),
                })
                .collect(),
            Self::FollowUp => FollowUp::ALL
                .iter()
                .map(|mode| match mode {
                    FollowUp::Steer => {
                        crate::localization::key_or_text("e8b66ff2206124b3", "Steer")
                    }
                    _ => tr(mode.label()),
                })
                .collect(),
            Self::SideThreadOpenTarget => model::SideThreadOpenTarget::ALL
                .iter()
                .map(|m| tr(m.label()))
                .collect(),
            Self::ToolCalls => model::ToolCalls::ALL
                .iter()
                .map(|m| tr(m.label()))
                .collect(),
            Self::ScreenReaderAnnouncements => model::ScreenReaderAnnouncements::ALL
                .iter()
                .map(|m| tr(m.label()))
                .collect(),
        }
    }

    fn selected(self, settings: &DeviceSettings) -> usize {
        let index = match self {
            Self::Language => Some(settings.language.menu_index()),
            Self::Notifications => NotificationMode::ALL
                .iter()
                .position(|m| *m == settings.notification_mode),
            Self::Navigation => Some(0),
            Self::ProjectOrder => SortOrder::ALL
                .iter()
                .position(|m| *m == settings.project_order),
            Self::Quit => QuitMode::ALL
                .iter()
                .position(|m| *m == settings.confirm_quit),
            Self::Time => TimeFormat::ALL
                .iter()
                .position(|m| *m == settings.time_format),
            Self::SendShortcut => SendShortcut::ALL
                .iter()
                .position(|m| *m == settings.send_shortcut),
            Self::FollowUp => FollowUp::ALL.iter().position(|m| *m == settings.follow_up),
            Self::SideThreadOpenTarget => model::SideThreadOpenTarget::ALL
                .iter()
                .position(|m| *m == settings.side_thread_open_target),
            Self::ToolCalls => model::ToolCalls::ALL
                .iter()
                .position(|m| *m == settings.tool_calls),
            Self::ScreenReaderAnnouncements => model::ScreenReaderAnnouncements::ALL
                .iter()
                .position(|m| *m == settings.screen_reader_announcements),
        };
        index.unwrap_or(0)
    }

    fn apply(self, settings: &mut DeviceSettings, index: usize) {
        match self {
            Self::Notifications => settings.notification_mode = NotificationMode::ALL[index],
            Self::Navigation => settings
                .navigation_entries
                .toggle(NavigationEntry::NATIVE[index]),
            Self::ProjectOrder => settings.project_order = SortOrder::ALL[index],
            Self::Quit => settings.confirm_quit = QuitMode::ALL[index],
            Self::Language => settings.language = Language::from_menu_index(index),
            Self::Time => settings.time_format = TimeFormat::ALL[index],
            Self::SendShortcut => settings.send_shortcut = SendShortcut::ALL[index],
            Self::FollowUp => settings.follow_up = FollowUp::ALL[index],
            Self::SideThreadOpenTarget => {
                settings.side_thread_open_target = model::SideThreadOpenTarget::ALL[index]
            }
            Self::ToolCalls => settings.tool_calls = model::ToolCalls::ALL[index],
            Self::ScreenReaderAnnouncements => {
                settings.screen_reader_announcements = model::ScreenReaderAnnouncements::ALL[index]
            }
        }
    }

    const ALL: [Self; 11] = [
        Self::Notifications,
        Self::Navigation,
        Self::ProjectOrder,
        Self::Quit,
        Self::Language,
        Self::Time,
        Self::SendShortcut,
        Self::FollowUp,
        Self::SideThreadOpenTarget,
        Self::ToolCalls,
        Self::ScreenReaderAnnouncements,
    ];
}

pub struct SettingsDialog {
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    open: bool,
    settings: DeviceSettings,
    section: Section,
    last_grouping: GroupingMode,
    search: Entity<InputState>,
    active_result: usize,
    /// "/" moved focus to the search; its character must not land in the field.
    swallow_slash: bool,
    menu: Option<(Pick, usize)>,
    triggers: [FocusHandle; Pick::ALL.len()],
    notification_platform: SharedThreadNotificationPlatform,
    notification_ui: NotificationPermissionUi,
    /// `AdvancedSettings`' local `open` state: not persisted, closed again on leaving the tab.
    advanced_open: bool,
    about: Entity<about_panel::AboutPanel>,
    diffs: Entity<DiffsPanel>,
    appearance: Entity<AppearancePanel>,
    typography: Entity<AppearanceTypography>,
    labs: Entity<LabsPanel>,
    maintenance: Entity<MaintenancePanel>,
    diagnostics: Entity<DiagnosticsPanel>,
    resource_monitor: Entity<ResourceMonitorPanel>,
    devices: Entity<DevicesPanel>,
    source_control: Entity<SourceControlPanel>,
    threads: Entity<ScopedPanel>,
    worktrees: Entity<ScopedPanel>,
    voice: Entity<ScopedPanel>,
    browser: Entity<ScopedPanel>,
    secrets: Entity<SecretsPanel>,
    access: Entity<AccessPanel>,
    connections: Entity<ConnectionsPanel>,
    scheduled_tasks: Entity<ScheduledTasksPanel>,
    providers: Entity<ProvidersPanel>,
    projects: Entity<ProjectsPanel>,
    keybindings: Entity<KeybindingsPanel>,
    snapshot: Entity<SnapShotPanel>,
    archive: Entity<ArchivePanel>,
    sandboxes: Entity<SandboxesPanel>,
    tools: Entity<ToolsPanel>,
    scope: Entity<ScopeBar>,
    confirm_restore: bool,
    scroll: ScrollHandle,
    _search_events: Subscription,
    _labs_events: Subscription,
    _maintenance_events: Subscription,
    _maintenance_navigation: Subscription,
    _diagnostics_events: Subscription,
    _resource_monitor_events: Subscription,
    _sandboxes_events: Subscription,
    _connections_events: Subscription,
    _text_targets: Subscription,
    _tools_events: Subscription,
    _scheduled_tasks_events: Subscription,
    _projects_events: Subscription,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SettingsEvent {
    AppearanceChanged,
    NavigationEntriesChanged(model::NavigationEntries),
    NotificationsChanged {
        mode: NotificationMode,
        in_app: bool,
    },
    LanguageChanged(Language),
    NotificationPermissionChanged,
    OpenThread {
        environment: String,
        thread_id: String,
    },
    OpenWelcome {
        environment: String,
        label: String,
    },
    PopoutWindowsChanged(bool),
}

impl gpui::EventEmitter<SettingsEvent> for SettingsDialog {}

impl SettingsDialog {
    pub(super) fn side_thread_open_target(&self) -> model::SideThreadOpenTarget {
        self.settings.side_thread_open_target
    }

    #[cfg(test)]
    pub(crate) fn set_side_thread_open_target_for_test(
        &mut self,
        target: model::SideThreadOpenTarget,
    ) {
        self.settings.side_thread_open_target = target;
    }

    #[cfg(test)]
    pub fn new(
        actions: crate::connection::ActionSender,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_notification_platform(
            actions,
            crate::thread_notifications::platform(),
            window,
            cx,
        )
    }

    pub fn new_with_notification_platform(
        actions: crate::connection::ActionSender,
        notification_platform: SharedThreadNotificationPlatform,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scope = cx.new(|cx| ScopeBar::new(window, cx));
        let scroll = ScrollHandle::new();
        let devices = cx.new(|cx| DevicesPanel::new(actions.clone(), scope.clone(), cx));
        let source_control =
            cx.new(|cx| SourceControlPanel::new(actions.clone(), scope.clone(), window, cx));
        let threads = cx.new(|cx| {
            ScopedPanel::new(
                Page::Threads,
                crate::settings_threads::TOKEN_BASE,
                actions.clone(),
                scope.clone(),
                window,
                cx,
            )
        });
        let worktrees = cx.new(|cx| {
            ScopedPanel::new(
                Page::Worktrees,
                crate::settings_worktrees::TOKEN_BASE,
                actions.clone(),
                scope.clone(),
                window,
                cx,
            )
        });
        let voice = cx.new(|cx| {
            ScopedPanel::new(
                Page::Voice,
                crate::settings_voice::TOKEN_BASE,
                actions.clone(),
                scope.clone(),
                window,
                cx,
            )
        });
        let browser = cx.new(|cx| {
            ScopedPanel::new(
                Page::Browser,
                crate::settings_browser::TOKEN_BASE,
                actions.clone(),
                scope.clone(),
                window,
                cx,
            )
        });
        let secrets = cx.new(|cx| SecretsPanel::new(actions.clone(), scope.clone(), window, cx));
        let access = cx.new(|cx| AccessPanel::new(actions.clone(), scope.clone(), window, cx));
        let sandboxes = cx.new(|cx| {
            let mut panel = SandboxesPanel::new(actions.clone(), scope.clone(), cx);
            panel.set_scroll_handle(scroll.clone());
            panel
        });
        let connections = cx.new(|cx| ConnectionsPanel::new(sandboxes.clone(), cx));
        let about = cx.new(|cx| about_panel::AboutPanel::new(actions.clone(), cx));
        cx.subscribe(&about, |_, _, notice: &Notice, cx| {
            cx.emit(Notice {
                title: notice.title.clone(),
                description: notice.description.clone(),
                error: notice.error,
            });
        })
        .detach();
        cx.subscribe(&about, |_, _, _event: &about_panel::AboutEvent, cx| {
            cx.emit(SettingsEvent::OpenWelcome {
                environment: "primary".to_owned(),
                label: String::new(),
            });
        })
        .detach();
        cx.subscribe(&connections, |_, _, notice: &Notice, cx| {
            cx.emit(Notice {
                title: notice.title.clone(),
                description: notice.description.clone(),
                error: notice.error,
            });
        })
        .detach();
        cx.subscribe(&access, |_, _, notice: &Notice, cx| {
            cx.emit(Notice {
                title: notice.title.clone(),
                description: notice.description.clone(),
                error: notice.error,
            });
        })
        .detach();
        let providers =
            cx.new(|cx| ProvidersPanel::new(actions.clone(), scope.clone(), window, cx));
        cx.subscribe(&providers, |_, _, notice: &Notice, cx| {
            cx.emit(Notice {
                title: notice.title.clone(),
                description: notice.description.clone(),
                error: notice.error,
            });
        })
        .detach();
        let projects = cx.new(|cx| ProjectsPanel::new(actions.clone(), scope.clone(), window, cx));
        let projects_events =
            cx.subscribe(&projects, |_, _, event: &ProjectsEvent, cx| match event {
                ProjectsEvent::OpenConversation {
                    environment,
                    thread_id,
                } => cx.emit(SettingsEvent::OpenThread {
                    environment: environment.clone(),
                    thread_id: thread_id.clone(),
                }),
                ProjectsEvent::OpenWelcome { environment, label } => {
                    cx.emit(SettingsEvent::OpenWelcome {
                        environment: environment.clone(),
                        label: label.clone(),
                    })
                }
            });
        let keybindings =
            cx.new(|cx| KeybindingsPanel::new(actions.clone(), scope.clone(), window, cx));
        let scheduled_tasks =
            cx.new(|cx| ScheduledTasksPanel::new(actions.clone(), scope.clone(), window, cx));
        let scheduled_tasks_events = cx.subscribe_in(
            &scheduled_tasks,
            window,
            |this, _, event: &ScheduledTasksEvent, window, cx| match event {
                ScheduledTasksEvent::OpenThread {
                    environment,
                    thread_id,
                } => cx.emit(SettingsEvent::OpenThread {
                    environment: environment.clone(),
                    thread_id: thread_id.clone(),
                }),
                ScheduledTasksEvent::OpenSection(section) => {
                    this.select_section(*section, window, cx);
                }
            },
        );
        let archive = cx.new(|cx| ArchivePanel::new(actions.clone(), scope.clone(), cx));
        cx.subscribe(&archive, |_, _, notice: &Notice, cx| {
            cx.emit(Notice {
                title: notice.title.clone(),
                description: notice.description.clone(),
                error: notice.error,
            });
        })
        .detach();
        let labs = cx.new(|cx| LabsPanel::new(actions.clone(), scope.clone(), window, cx));
        let tools = cx.new(|cx| ToolsPanel::new(scope.clone(), actions.clone(), cx));
        cx.subscribe(&tools, |_, _, notice: &Notice, cx| {
            cx.emit(Notice {
                title: notice.title.clone(),
                description: notice.description.clone(),
                error: notice.error,
            });
        })
        .detach();
        let maintenance =
            cx.new(|cx| MaintenancePanel::new(actions.clone(), scope.clone(), window, cx));
        let diagnostics =
            cx.new(|cx| DiagnosticsPanel::new(actions.clone(), scope.clone(), window, cx));
        let resource_monitor = cx.new(|cx| ResourceMonitorPanel::new(actions, scope.clone(), cx));
        let tools_events = cx.subscribe_in(
            &tools,
            window,
            |this, _, event: &ToolsEvent, window, cx| match event {
                ToolsEvent::OpenLabs => this.select_section(Section::Labs, window, cx),
            },
        );
        let labs_events = cx.subscribe_in(
            &labs,
            window,
            |this, _, event: &LabsEvent, window, cx| match event {
                LabsEvent::OpenSection(section) => this.select_section(*section, window, cx),
                LabsEvent::PopoutWindowsChanged(enabled) => {
                    cx.emit(SettingsEvent::PopoutWindowsChanged(*enabled));
                }
            },
        );
        let maintenance_events = cx.subscribe(&maintenance, |_, _, notice: &Notice, cx| {
            cx.emit(Notice {
                title: notice.title.clone(),
                description: notice.description.clone(),
                error: notice.error,
            });
        });
        let maintenance_navigation = cx.subscribe_in(
            &maintenance,
            window,
            |this, _, event: &MaintenanceEvent, window, cx| match event {
                MaintenanceEvent::OpenDiagnostics { environment } => {
                    this.open_diagnostics(environment.clone(), window, cx);
                }
            },
        );
        let diagnostics_events = cx.subscribe(&diagnostics, |_, _, notice: &Notice, cx| {
            cx.emit(Notice {
                title: notice.title.clone(),
                description: notice.description.clone(),
                error: notice.error,
            });
        });
        let resource_monitor_events =
            cx.subscribe(&resource_monitor, |_, _, notice: &Notice, cx| {
                cx.emit(Notice {
                    title: notice.title.clone(),
                    description: notice.description.clone(),
                    error: notice.error,
                });
            });
        let sandboxes_events = cx.subscribe_in(
            &sandboxes,
            window,
            |this, _, event: &SandboxesEvent, window, cx| match event {
                SandboxesEvent::OpenEnvironments => {
                    this.select_section(Section::Connections, window, cx);
                }
                SandboxesEvent::OpenThread {
                    environment,
                    thread_id,
                } => {
                    cx.emit(SettingsEvent::OpenThread {
                        environment: environment.clone(),
                        thread_id: thread_id.clone(),
                    });
                }
            },
        );
        let connections_events = cx.subscribe_in(
            &connections,
            window,
            |this, _, event: &ConnectionsEvent, window, cx| match event {
                ConnectionsEvent::OpenSandboxes(environment) => {
                    this.select_section(Section::Sandboxes, window, cx);
                    this.sandboxes
                        .update(cx, |panel, cx| panel.reveal_environment(environment, cx));
                }
            },
        );
        let text_targets = cx.observe(&providers, |this, providers, cx| {
            let targets = providers.read(cx).text_targets();
            this.threads
                .update(cx, |panel, cx| panel.set_text_targets(targets.clone(), cx));
            this.voice
                .update(cx, |panel, cx| panel.set_text_targets(targets.clone(), cx));
            this.source_control
                .update(cx, |panel, cx| panel.set_text_targets(targets, cx));
        });
        let search = cx.new(|cx| InputState::new(window, cx));
        let events = cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.search_changed(window, cx),
                InputEvent::PressEnter { .. } => this.activate_result(window, cx),
                _ => {}
            },
        );
        let dialog = Self {
            focus: cx.focus_handle(),
            previous_focus: None,
            open: false,
            settings: DeviceSettings::load(),
            section: Section::General,
            last_grouping: GroupingMode::Repository,
            search,
            active_result: 0,
            swallow_slash: false,
            menu: None,
            triggers: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            notification_platform,
            notification_ui: NotificationPermissionUi::default(),
            advanced_open: false,
            about,
            diffs: cx.new(DiffsPanel::new),
            appearance: cx.new(|cx| AppearancePanel::new_in_window(window, cx)),
            typography: cx.new(|cx| AppearanceTypography::new(window, cx)),
            labs,
            maintenance,
            diagnostics,
            resource_monitor,
            devices,
            source_control,
            threads,
            worktrees,
            voice,
            browser,
            secrets,
            access,
            connections,
            scheduled_tasks,
            providers,
            projects,
            keybindings,
            snapshot: cx.new(SnapShotPanel::new),
            archive,
            sandboxes,
            tools,
            scope,
            confirm_restore: false,
            scroll,
            _search_events: events,
            _labs_events: labs_events,
            _maintenance_events: maintenance_events,
            _maintenance_navigation: maintenance_navigation,
            _diagnostics_events: diagnostics_events,
            _resource_monitor_events: resource_monitor_events,
            _sandboxes_events: sandboxes_events,
            _connections_events: connections_events,
            _text_targets: text_targets,
            _tools_events: tools_events,
            _scheduled_tasks_events: scheduled_tasks_events,
            _projects_events: projects_events,
        };
        cx.observe(&dialog.appearance, |_, _, cx| {
            cx.emit(SettingsEvent::AppearanceChanged);
        })
        .detach();
        dialog
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn confirm_terminal_close(&self) -> bool {
        self.settings.confirm_terminal_close
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.labs.update(cx, |panel, cx| {
            panel.set_active(self.section == Section::Labs, cx)
        });
        self.archive.update(cx, |panel, cx| {
            panel.set_active(self.section == Section::Archived, cx)
        });
        self.sandboxes.update(cx, |panel, cx| {
            panel.set_active(
                matches!(self.section, Section::Sandboxes | Section::Connections),
                cx,
            )
        });
        self.tools.update(cx, |panel, cx| {
            panel.set_active(self.section == Section::Tools, cx)
        });
        self.diagnostics.update(cx, |panel, cx| {
            panel.set_active(self.section == Section::Diagnostics, cx)
        });
        self.resource_monitor.update(cx, |panel, cx| {
            panel.set_active(self.section == Section::Diagnostics, cx)
        });
        self.access.update(cx, |panel, cx| {
            panel.set_active(self.section == Section::Access, cx)
        });
        self.previous_focus = window.focused(cx);
        let previous_language = self.settings.language;
        self.settings = DeviceSettings::load();
        if self.settings.language != previous_language {
            cx.emit(SettingsEvent::LanguageChanged(self.settings.language));
        }
        self.refresh_notification_permission(cx);
        self.diffs.update(cx, |panel, cx| panel.reload(cx));
        self.appearance.update(cx, |panel, cx| panel.reload(cx));
        self.typography.update(cx, |panel, cx| panel.reload(cx));
        self.labs.update(cx, |panel, cx| panel.reload(cx));
        self.devices.update(cx, |panel, cx| {
            panel.reload(cx);
            panel.set_active(self.section == Section::Devices, cx);
        });
        self.source_control.update(cx, |panel, cx| panel.reload(cx));
        self.threads.update(cx, |panel, cx| panel.reload(cx));
        self.worktrees.update(cx, |panel, cx| panel.reload(cx));
        self.voice.update(cx, |panel, cx| {
            panel.reload(cx);
            panel.set_voice_active(self.section == Section::Voice);
        });
        self.browser.update(cx, |panel, cx| panel.reload(cx));
        self.secrets.update(cx, |panel, cx| panel.reload(cx));
        self.scheduled_tasks
            .update(cx, |panel, cx| panel.reload(cx));
        self.providers.update(cx, |panel, cx| panel.reload(cx));
        let generators = self
            .providers
            .update(cx, |panel, _| panel.warm_text_targets());
        self.threads.update(cx, |panel, cx| {
            panel.set_text_targets(generators.clone(), cx)
        });
        self.voice.update(cx, |panel, cx| {
            panel.set_text_targets(generators.clone(), cx)
        });
        self.source_control
            .update(cx, |panel, cx| panel.set_text_targets(generators, cx));
        self.projects.update(cx, |panel, cx| panel.reload(cx));
        self.keybindings.update(cx, |panel, cx| panel.reload(cx));
        self.snapshot.update(cx, |panel, cx| panel.reload(cx));
        self.tools.update(cx, |panel, cx| panel.reload(cx));
        self.menu = None;
        self.advanced_open = false;
        self.confirm_restore = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.labs
            .update(cx, |panel, cx| panel.set_active(false, cx));
        self.archive
            .update(cx, |panel, cx| panel.set_active(false, cx));
        self.sandboxes
            .update(cx, |panel, cx| panel.set_active(false, cx));
        self.tools
            .update(cx, |panel, cx| panel.set_active(false, cx));
        self.diagnostics
            .update(cx, |panel, cx| panel.set_active(false, cx));
        self.resource_monitor
            .update(cx, |panel, cx| panel.set_active(false, cx));
        self.access
            .update(cx, |panel, cx| panel.set_active(false, cx));
        self.devices
            .update(cx, |panel, cx| panel.set_active(false, cx));
        self.voice
            .update(cx, |panel, _| panel.set_voice_active(false));
        self.providers.update(cx, |panel, _| {
            panel.reset_setup();
            panel.reset_codex_accounts();
        });
        self.clear_search(window, cx);
        if let Some(previous) = self.previous_focus.take() {
            window.focus(&previous, cx);
        }
        cx.notify();
    }

    pub fn set_about_policy(
        &mut self,
        managed_policy: Option<crate::providers::ManagedPolicy>,
        cx: &mut Context<Self>,
    ) {
        self.browser.update(cx, |panel, _| {
            panel.set_browser_managed_policy(managed_policy.as_ref())
        });
        self.about
            .update(cx, |panel, cx| panel.set_policy(managed_policy, cx));
    }

    /// The scope bar's data and the attached environment's Labs flags.
    pub fn set_labs_data(
        &mut self,
        data: crate::settings_labs::ScopeData,
        flags: Option<crate::settings_labs::ServerFlags>,
        cx: &mut Context<Self>,
    ) {
        self.scope.update(cx, |bar, cx| bar.set_data(data, cx));
        self.labs.update(cx, |panel, cx| panel.set_flags(flags, cx));
    }

    pub fn set_environment_themes(
        &mut self,
        themes: Vec<crate::settings_themes::ThemeDefinition>,
        cx: &mut Context<Self>,
    ) {
        self.appearance
            .update(cx, |panel, cx| panel.set_environment_themes(themes, cx));
    }

    pub fn set_primary_environment_id(&mut self, id: String, cx: &mut Context<Self>) {
        self.access.update(cx, |panel, cx| {
            panel.set_primary_environment_id(id.clone(), cx)
        });
        self.about.update(cx, |panel, cx| {
            panel.set_primary_environment_id(id.clone(), cx)
        });
        self.connections
            .update(cx, |panel, cx| panel.set_primary_environment_id(id, cx));
    }

    pub fn set_primary_link_host(&mut self, offered: bool, cx: &mut Context<Self>) {
        self.connections
            .update(cx, |panel, cx| panel.set_primary_link_host(offered, cx));
    }

    pub fn set_primary_link_endpoints(&mut self, endpoints: Vec<String>, cx: &mut Context<Self>) {
        self.connections.update(cx, |panel, cx| {
            panel.set_primary_link_endpoints(endpoints, cx)
        });
    }

    pub fn mark_scope_ready(&mut self, cx: &mut Context<Self>) {
        self.scope.update(cx, |bar, cx| bar.mark_ready(cx));
    }

    pub fn clear_labs_flags(&mut self, cx: &mut Context<Self>) {
        self.labs.update(cx, |panel, cx| panel.set_flags(None, cx));
    }

    pub fn set_tools_data(
        &mut self,
        config: Option<crate::settings_tools::ToolsConfig>,
        managed_policy: Option<crate::providers::ManagedPolicy>,
        cx: &mut Context<Self>,
    ) {
        if let Some(config) = config {
            self.tools
                .update(cx, |panel, cx| panel.set_config(config, managed_policy, cx));
            cx.notify();
        }
    }

    pub fn set_environment_tools(
        &mut self,
        environment: String,
        config: crate::settings_tools::EnvironmentToolsConfig,
        cx: &mut Context<Self>,
    ) {
        self.tools.update(cx, |panel, cx| {
            panel.set_streamed_config(environment, config, cx)
        });
        cx.notify();
    }

    /// The attached environment's Maintenance settings and the project ids behind each scope key.
    pub fn set_maintenance_data(
        &mut self,
        config: Option<crate::settings_maintenance::ServerConfig>,
        projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        self.maintenance.update(cx, |panel, cx| {
            panel.set_projects(projects, cx);
            panel.set_primary_config(config, cx);
        });
    }

    pub fn clear_maintenance(&mut self, cx: &mut Context<Self>) {
        self.maintenance.update(cx, |panel, cx| panel.clear(cx));
    }

    pub fn on_labs_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.labs
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_tools_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.tools
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
        cx.notify();
    }

    pub fn on_access_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.access
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
        cx.notify();
    }

    pub fn on_access_mutation(
        &mut self,
        token: u64,
        result: Result<crate::settings_access::AccessMutationResult, String>,
        cx: &mut Context<Self>,
    ) {
        self.access
            .update(cx, |panel, cx| panel.on_access_mutation(token, result, cx));
        cx.notify();
    }

    pub fn set_device_approval(
        &mut self,
        environment: &str,
        catalog: &crate::providers::Catalog,
        cx: &mut Context<Self>,
    ) {
        if let Some(required) = catalog.secrets().settings["requireConnectDeviceApproval"].as_bool()
        {
            self.access.update(cx, |panel, cx| {
                panel.set_device_approval(environment, required, cx)
            });
        }
    }

    pub fn on_maintenance_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.maintenance
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_connections_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.connections
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_connections_link_call(
        &mut self,
        token: u64,
        event: crate::settings_links::LinkCallEvent,
        cx: &mut Context<Self>,
    ) {
        self.connections
            .update(cx, |panel, cx| panel.on_link_call(token, event, cx));
    }

    pub fn on_diagnostics_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.diagnostics
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_resource_monitor_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.resource_monitor
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_telemetry_export_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.diagnostics.update(cx, |panel, cx| {
            panel.on_telemetry_export_call(token, event, cx)
        });
    }

    pub fn set_scheduled_tasks_projects(
        &mut self,
        projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        self.scheduled_tasks
            .update(cx, |panel, cx| panel.set_projects(projects, cx));
    }

    pub fn set_archive_projects(
        &mut self,
        projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        self.archive
            .update(cx, |panel, cx| panel.set_projects(projects, cx));
    }

    pub fn set_archive_visibility(
        &mut self,
        environment: String,
        visibility: crate::settings_archive::EnvironmentVisibility,
        cx: &mut Context<Self>,
    ) {
        self.archive.update(cx, |panel, cx| {
            panel.set_visibility(environment, visibility, cx)
        });
    }

    pub fn on_archive_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.archive
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn archive_changed(
        &mut self,
        environment: &str,
        change: &crate::settings_archive::Change,
        cx: &mut Context<Self>,
    ) {
        self.archive
            .update(cx, |panel, cx| panel.invalidate(environment, change, cx));
    }

    pub fn archive_disconnected(&mut self, environment: &str, cx: &mut Context<Self>) {
        self.archive
            .update(cx, |panel, cx| panel.disconnected(environment, cx));
    }

    pub fn archive_reconnected(&mut self, cx: &mut Context<Self>) {
        self.archive.update(cx, |panel, cx| panel.sync_scope(cx));
    }

    pub fn on_sandboxes_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.sandboxes
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    /// Keeps the scope bar's connected flags honest when the primary socket drops; other
    /// environments arrive with their own flags through `Status::Environment`.
    pub fn set_environment_connected(
        &mut self,
        environment: &str,
        connected: bool,
        cx: &mut Context<Self>,
    ) {
        if !connected && environment != "primary" {
            self.projects.update(cx, |panel, cx| {
                panel.set_linked_catalog(environment, None, cx);
            });
        }
        self.scope.update(cx, |scope, cx| {
            scope.set_environment_connected(environment, connected, cx)
        });
    }

    pub fn set_environment_permission(
        &mut self,
        environment: &str,
        permission: crate::permissions::PermissionState,
        cx: &mut Context<Self>,
    ) {
        self.scope.update(cx, |scope, cx| {
            scope.set_environment_permission(environment, permission, cx)
        });
    }

    pub fn set_scheduled_tasks_editor_data(
        &mut self,
        data: crate::settings_scheduled_task_editor::EditorData,
        cx: &mut Context<Self>,
    ) {
        self.scheduled_tasks
            .update(cx, |panel, cx| panel.set_editor_data(data, cx));
    }

    pub fn set_sandboxes_thread_titles(
        &mut self,
        titles: HashMap<String, crate::projects::ThreadTitles>,
        cx: &mut Context<Self>,
    ) {
        self.sandboxes
            .update(cx, |panel, cx| panel.set_thread_titles(titles, cx));
    }

    pub fn set_scheduled_tasks_thread_titles(
        &mut self,
        titles: HashMap<String, crate::projects::ThreadTitles>,
        cx: &mut Context<Self>,
    ) {
        self.scheduled_tasks
            .update(cx, |panel, cx| panel.set_thread_titles(titles, cx));
    }

    pub fn reset_scheduled_tasks(&mut self, cx: &mut Context<Self>) {
        self.scheduled_tasks
            .update(cx, |panel, cx| panel.reload(cx));
    }

    pub fn on_scheduled_tasks_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.scheduled_tasks
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn set_devices_data(
        &mut self,
        config: crate::settings_devices::DeviceConfig,
        projects: crate::settings_devices::ProjectIds,
        secret_sources: Vec<crate::secret_source::SecretSource>,
        cx: &mut Context<Self>,
    ) {
        self.devices.update(cx, |panel, cx| {
            panel.set_data(config, projects, secret_sources, cx)
        });
    }

    pub fn set_source_control_data(
        &mut self,
        config: crate::settings_source_control::SourceControlConfig,
        projects: crate::settings_devices::ProjectIds,
        cx: &mut Context<Self>,
    ) {
        self.source_control
            .update(cx, |panel, cx| panel.set_data(config, projects, cx));
    }

    pub fn set_source_control_catalog(
        &mut self,
        catalog: Option<crate::providers::Catalog>,
        cx: &mut Context<Self>,
    ) {
        self.source_control
            .update(cx, |panel, cx| panel.set_catalog(catalog, cx));
    }

    pub fn on_source_control_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.source_control
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn set_source_control_projects(
        &mut self,
        projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        self.source_control
            .update(cx, |panel, cx| panel.set_environment_projects(projects, cx));
    }

    pub fn set_issue_tracker_facts(
        &mut self,
        environment: String,
        accounts: bool,
        managed: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.source_control.update(cx, |panel, cx| {
            panel.set_issue_tracker_facts(environment, accounts, managed, cx)
        });
    }

    pub fn set_threads_data(
        &mut self,
        config: crate::settings_source_control::SourceControlConfig,
        projects: crate::settings_devices::ProjectIds,
        cx: &mut Context<Self>,
    ) {
        self.threads
            .update(cx, |panel, cx| panel.set_data(config, projects, cx));
    }

    pub fn set_threads_catalog(
        &mut self,
        catalog: Option<crate::providers::Catalog>,
        cx: &mut Context<Self>,
    ) {
        self.threads
            .update(cx, |panel, cx| panel.set_catalog(catalog, cx));
    }

    pub fn on_threads_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.threads
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn set_worktrees_data(
        &mut self,
        config: crate::settings_source_control::SourceControlConfig,
        projects: crate::settings_devices::ProjectIds,
        cx: &mut Context<Self>,
    ) {
        self.worktrees
            .update(cx, |panel, cx| panel.set_data(config, projects, cx));
    }

    pub fn set_linked_worktree_projects(
        &mut self,
        projects: crate::settings_scheduled_tasks::ProjectsByEnvironment,
        cx: &mut Context<Self>,
    ) {
        self.worktrees.update(cx, |panel, cx| {
            panel.set_worktree_projects(projects.clone(), cx)
        });
        self.threads
            .update(cx, |panel, cx| panel.set_worktree_projects(projects, cx));
    }

    pub fn set_worktrees_catalog(
        &mut self,
        catalog: Option<crate::providers::Catalog>,
        cx: &mut Context<Self>,
    ) {
        self.worktrees
            .update(cx, |panel, cx| panel.set_catalog(catalog, cx));
    }

    pub fn on_worktrees_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.worktrees
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn set_voice_data(
        &mut self,
        config: crate::settings_source_control::SourceControlConfig,
        projects: crate::settings_devices::ProjectIds,
        cx: &mut Context<Self>,
    ) {
        self.voice
            .update(cx, |panel, cx| panel.set_data(config, projects, cx));
    }

    pub fn set_voice_catalog(
        &mut self,
        catalog: Option<crate::providers::Catalog>,
        cx: &mut Context<Self>,
    ) {
        self.voice
            .update(cx, |panel, cx| panel.set_catalog(catalog, cx));
    }

    pub fn on_voice_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.voice
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub(super) fn browser_auto_show(&self, cx: &App) -> bool {
        self.browser.read(cx).browser_auto_show()
    }

    #[cfg(test)]
    pub(super) fn set_browser_settings_for_test(
        &mut self,
        settings: crate::settings_browser::BrowserSettings,
        cx: &mut Context<Self>,
    ) {
        self.browser
            .update(cx, |panel, _| panel.set_browser_settings_for_test(settings));
    }

    pub fn set_browser_data(
        &mut self,
        config: crate::settings_source_control::SourceControlConfig,
        projects: crate::settings_devices::ProjectIds,
        server_browser: bool,
        cx: &mut Context<Self>,
    ) {
        self.browser.update(cx, |panel, cx| {
            panel.set_data(config, projects, cx);
            panel.set_browser_data(server_browser, cx);
        });
    }

    pub fn on_browser_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.browser
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn set_secrets_data(
        &mut self,
        config: crate::settings_secrets::Config,
        cx: &mut Context<Self>,
    ) {
        self.secrets
            .update(cx, |panel, cx| panel.set_data(config, cx));
    }

    pub fn set_providers_data(
        &mut self,
        config: crate::settings_secrets::Config,
        instances: Vec<crate::providers::InstanceRow>,
        sources: Vec<crate::secret_source::SecretSource>,
        pickers: (Vec<crate::providers::PickerInstance>, Vec<(String, String)>),
        cx: &mut Context<Self>,
    ) {
        self.providers.update(cx, |panel, cx| {
            panel.set_data(config, instances, sources, pickers, cx)
        });
    }

    pub fn set_environment_provider_catalog(
        &mut self,
        environment: String,
        catalog: crate::providers::Catalog,
        cx: &mut Context<Self>,
    ) {
        self.projects.update(cx, |panel, cx| {
            panel.set_linked_catalog(&environment, Some(&catalog), cx);
        });
        self.set_device_approval(&environment, &catalog, cx);
        self.threads.update(cx, |panel, cx| {
            panel.set_environment_catalog(environment.clone(), Some(&catalog), cx)
        });
        self.voice.update(cx, |panel, cx| {
            panel.set_environment_catalog(environment.clone(), Some(&catalog), cx)
        });
        self.worktrees.update(cx, |panel, cx| {
            panel.set_environment_catalog(environment.clone(), Some(&catalog), cx)
        });
        let accounts = catalog.issue_tracker_accounts();
        let managed = catalog.managed_issue_trackers_message();
        let logs_path = catalog.logs_directory_path().map(str::to_owned);
        let logs_editors = catalog.available_editors().to_vec();
        self.diagnostics.update(cx, |panel, cx| {
            panel.set_logs_folder(environment.clone(), logs_path, logs_editors, cx)
        });
        self.source_control.update(cx, |panel, cx| {
            panel.set_issue_tracker_facts(environment.clone(), accounts, managed, cx)
        });
        self.providers.update(cx, |panel, cx| {
            panel.set_environment_catalog(environment.clone(), catalog.clone(), cx)
        });
        self.source_control.update(cx, |panel, cx| {
            panel.set_environment_catalog(environment, catalog, cx)
        });
    }

    pub fn set_linked_project_config(
        &mut self,
        environment: String,
        config: crate::settings_source_control::SourceControlConfig,
        cx: &mut Context<Self>,
    ) {
        self.set_voice_cloud_capability(&environment, config.cloud_voice_transcription(), cx);
        self.projects.update(cx, |panel, cx| {
            panel.set_linked_config(environment.clone(), config.clone(), cx)
        });
        self.source_control.update(cx, |panel, cx| {
            panel.set_linked_config(environment, config, cx)
        });
    }

    pub(super) fn set_voice_cloud_capability(
        &mut self,
        environment: &str,
        supported: bool,
        cx: &mut Context<Self>,
    ) {
        self.voice.update(cx, |panel, cx| {
            panel.set_voice_cloud_capability(environment, supported, cx)
        });
    }

    pub fn set_projects_data(&mut self, data: ProjectsData, cx: &mut Context<Self>) {
        self.providers.update(cx, |panel, cx| {
            panel.set_projects(data.environment_projects.clone(), cx)
        });
        self.projects
            .update(cx, |panel, cx| panel.set_data(data, cx));
    }

    pub fn set_keybindings_data(
        &mut self,
        keybindings: crate::keybindings::Keybindings,
        cx: &mut Context<Self>,
    ) {
        self.snapshot
            .update(cx, |panel, cx| panel.set_keybindings(&keybindings, cx));
        self.keybindings
            .update(cx, |panel, cx| panel.set_data(keybindings, cx));
    }

    pub fn set_keybindings_editors(
        &mut self,
        editors: Vec<String>,
        last_editor: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.keybindings
            .update(cx, |panel, cx| panel.set_editors(editors, last_editor, cx));
    }

    pub fn set_diagnostics_logs(
        &mut self,
        environment: String,
        path: Option<String>,
        editors: Vec<String>,
        last_editor: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.diagnostics.update(cx, |panel, cx| {
            panel.set_logs_folder(environment, path, editors, cx);
            panel.set_last_editor(last_editor, cx);
        });
    }

    pub fn on_keybindings_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.keybindings
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_projects_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.projects
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_providers_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.providers
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_secrets_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.secrets
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    pub fn on_devices_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        self.devices
            .update(cx, |panel, cx| panel.on_call(token, event, cx));
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().to_string()
    }

    fn results(&self, cx: &App) -> Vec<&'static SearchItem> {
        let desktop = true;
        let query = self.query(cx);
        let tools_available = self.tools_available(cx);
        model::search(&query, model::searchable())
            .into_iter()
            .filter(|item| {
                (desktop || !item.desktop_only)
                    && (item.section != Section::Tools || tools_available)
            })
            .collect()
    }

    fn tools_available(&self, cx: &App) -> bool {
        self.tools.read(cx).any_gateway_enabled(cx)
    }

    fn search_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.swallow_slash) && self.query(cx) == "/" {
            self.search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.active_result = 0;
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.active_result = 0;
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.search.focus_handle(cx);
        window.focus(&handle, cx);
    }

    fn activate_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let results = self.results(cx);
        if let Some(item) = results.get(self.active_result) {
            if item.section != self.section {
                self.enter_section(item.section, window, cx);
            }
            self.advanced_open |= item.id == "skills-in-slash-menu";
            if crate::settings_appearance::is_advanced(item.id) {
                self.appearance
                    .update(cx, |panel, cx| panel.open_advanced(cx));
            }
            if matches!(
                item.id,
                "separate-fonts" | "font-smoothing" | "prompt-font" | "terminal-font"
            ) {
                self.typography
                    .update(cx, |panel, cx| panel.open_advanced(item.id, cx));
            }
            self.clear_search(window, cx);
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn select_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_section(section, window, cx);
        cx.notify();
    }

    pub(super) fn open_provider_setup(
        &mut self,
        environment: &str,
        instance: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = crate::settings_labs::ScopeSearch {
            project: None,
            machine: Some(environment.to_owned()),
        };
        self.enter_section_with_scope(Section::Providers, Some(search), window, cx);
        self.providers.update(cx, |panel, cx| {
            panel.open_provider_setup(environment, instance, cx)
        });
        cx.notify();
    }

    /// Opens the environment diagnostics subpage with the environment selected on Maintenance.
    fn open_diagnostics(
        &mut self,
        environment: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = crate::settings_labs::ScopeSearch {
            project: None,
            machine: environment,
        };
        self.enter_section_with_scope(Section::Diagnostics, Some(search), window, cx);
        cx.notify();
    }

    /// Every tab opens at its entry point, as a fresh route does on the web: the scope
    /// selection is dropped (route search params do not survive a tab change) and the
    /// tab's transient state resets.
    fn enter_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_section_with_scope(section, None, window, cx);
    }

    fn enter_section_with_scope(
        &mut self,
        section: Section,
        search: Option<crate::settings_labs::ScopeSearch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.advanced_open = false;
        self.menu = None;
        self.confirm_restore = false;
        self.section = section;
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        match search {
            Some(search) => self.scope.update(cx, |bar, cx| bar.set_scope(search, cx)),
            None => self.scope.update(cx, |bar, cx| bar.reset(window, cx)),
        }
        self.archive.update(cx, |panel, cx| {
            panel.set_active(section == Section::Archived, cx)
        });
        self.sandboxes.update(cx, |panel, cx| {
            panel.set_active(
                matches!(section, Section::Sandboxes | Section::Connections),
                cx,
            )
        });
        self.maintenance.update(cx, |panel, cx| {
            panel.set_active(section == Section::Maintenance, cx)
        });
        self.tools.update(cx, |panel, cx| {
            panel.set_active(section == Section::Tools, cx)
        });
        self.access.update(cx, |panel, cx| {
            panel.set_active(section == Section::Access, cx)
        });
        self.labs.update(cx, |panel, cx| {
            panel.set_active(section == Section::Labs, cx)
        });
        self.diagnostics.update(cx, |panel, cx| {
            panel.set_active(section == Section::Diagnostics, cx)
        });
        self.resource_monitor.update(cx, |panel, cx| {
            panel.set_active(section == Section::Diagnostics, cx)
        });
        self.voice.update(cx, |panel, cx| {
            if section == Section::Voice {
                panel.reload(cx);
            }
            panel.set_voice_active(section == Section::Voice);
        });
        self.devices.update(cx, |panel, cx| {
            if section == Section::Devices {
                panel.reload(cx);
            }
            panel.set_active(section == Section::Devices, cx);
        });
        match section {
            Section::Connections => self
                .connections
                .update(cx, |panel, cx| panel.refresh_link_lists(cx)),
            Section::Diffs => self.diffs.update(cx, |p, cx| p.reload(cx)),
            Section::Appearance => {
                self.appearance.update(cx, |p, cx| p.reload(cx));
                self.typography.update(cx, |p, cx| p.reload(cx));
            }
            Section::Labs => self.labs.update(cx, |p, cx| p.reload(cx)),
            Section::SourceControl => self.source_control.update(cx, |p, cx| p.reload(cx)),
            Section::Threads => self.threads.update(cx, |p, cx| p.reload(cx)),
            Section::Worktrees => self.worktrees.update(cx, |p, cx| p.reload(cx)),
            Section::Browser => self.browser.update(cx, |p, cx| p.reload(cx)),
            Section::Secrets => self.secrets.update(cx, |p, cx| p.reload(cx)),
            Section::ScheduledTasks => self.scheduled_tasks.update(cx, |p, cx| p.reload(cx)),
            Section::Providers => self.providers.update(cx, |p, cx| p.reload(cx)),
            Section::Projects => self.projects.update(cx, |p, cx| p.reload(cx)),
            Section::Keybindings => self.keybindings.update(cx, |p, cx| {
                p.reload(cx);
                p.clear_search(window, cx);
            }),
            Section::SnapShot => self.snapshot.update(cx, |p, cx| p.reload(cx)),
            Section::Tools => self.tools.update(cx, |p, cx| p.reload(cx)),
            Section::About => {
                self.about.update(cx, |p, cx| {
                    p.close_menu(cx);
                    #[cfg(unix)]
                    p.refresh_cli_command(cx);
                });
            }
            _ => {}
        }
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .resource_monitor
            .update(cx, |panel, cx| panel.close_overlay(cx))
        {
            return;
        }
        if self.about.update(cx, |panel, cx| panel.close_menu(cx)) {
            return;
        }
        if self.tools.update(cx, |panel, cx| panel.close_overlay(cx)) {
            return;
        }
        if self
            .sandboxes
            .update(cx, |panel, cx| panel.close_overlay(cx))
        {
            return;
        }
        if self
            .maintenance
            .update(cx, |panel, cx| panel.close_overlay(cx))
        {
            return;
        }
        if self
            .archive
            .update(cx, |panel, cx| panel.cancel_confirmation(cx))
        {
            return;
        }
        if self.scope.update(cx, |bar, cx| bar.close_menu(cx)) {
            return;
        }
        if self
            .threads
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .worktrees
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .snapshot
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .voice
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .browser
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .secrets
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .connections
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self.access.update(cx, |panel, cx| panel.close_menu(cx)) {
            return;
        }
        if self
            .scheduled_tasks
            .update(cx, |panel, cx| panel.close_menu(cx))
        {
            return;
        }
        if self.providers.update(cx, |panel, cx| panel.close_menu(cx)) {
            return;
        }
        if self
            .keybindings
            .update(cx, |panel, cx| panel.close_menu(cx))
        {
            return;
        }
        if self.projects.update(cx, |panel, cx| panel.close_menu(cx)) {
            return;
        }
        if self
            .devices
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .source_control
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .diffs
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .appearance
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self
            .typography
            .update(cx, |panel, cx| panel.close_menu(window, cx))
        {
            return;
        }
        if self.confirm_restore {
            self.confirm_restore = false;
        } else if self.menu.is_some() {
            self.close_menu(window, cx);
            return;
        } else if self.search.focus_handle(cx).is_focused(window) && !self.query(cx).is_empty() {
            self.clear_search(window, cx);
        } else {
            self.close(window, cx);
            return;
        }
        cx.notify();
    }

    fn open_menu(&mut self, pick: Pick, cx: &mut Context<Self>) {
        if pick == Pick::Notifications && self.notification_ui.requesting() {
            return;
        }
        self.menu = Some((pick, pick.selected(&self.settings)));
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((pick, _)) = self.menu.take() {
            let index = Pick::ALL.iter().position(|p| *p == pick).unwrap_or(0);
            window.focus(&self.triggers[index], cx);
            cx.notify();
        }
    }

    fn pick_notifications(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = NotificationMode::ALL.get(index).copied() else {
            return;
        };
        match self
            .notification_ui
            .choose(mode, self.notification_platform.capability())
        {
            NotificationModeChoice::Apply(mode) => {
                self.update(|settings| settings.notification_mode = mode, cx);
                self.close_menu(window, cx);
            }
            NotificationModeChoice::Request { generation, mode } => {
                self.close_menu(window, cx);
                let platform = self.notification_platform.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { platform.request_permission() })
                        .await;
                    this.update(cx, |this, cx| {
                        if let Some(mode) = this
                            .notification_ui
                            .finish_request(generation, mode, result)
                        {
                            this.update(|settings| settings.notification_mode = mode, cx);
                        }
                        cx.emit(SettingsEvent::NotificationPermissionChanged);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            NotificationModeChoice::Blocked => {
                self.close_menu(window, cx);
                cx.notify();
            }
        }
    }

    fn pick(&mut self, pick: Pick, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if pick == Pick::Notifications {
            return self.pick_notifications(index, window, cx);
        }
        self.update(|settings| pick.apply(settings, index), cx);
        if pick == Pick::Navigation {
            // The web's checkbox menu stays open while several entries are toggled.
            self.menu = Some((pick, index));
            cx.notify();
        } else {
            self.close_menu(window, cx);
        }
    }

    fn update(&mut self, change: impl FnOnce(&mut DeviceSettings), cx: &mut Context<Self>) {
        let navigation = self.settings.navigation_entries;
        let language = self.settings.language;
        let previous_mode = self.settings.notification_mode;
        let notifications = (previous_mode, self.settings.in_app_notifications);
        change(&mut self.settings);
        self.settings.save();
        let next_notifications = (
            self.settings.notification_mode,
            self.settings.in_app_notifications,
        );
        if previous_mode != self.settings.notification_mode {
            self.notification_ui.settings_changed();
        }
        if notifications != next_notifications {
            cx.emit(SettingsEvent::NotificationsChanged {
                mode: self.settings.notification_mode,
                in_app: self.settings.in_app_notifications,
            });
        }
        if self.settings.navigation_entries != navigation {
            cx.emit(SettingsEvent::NavigationEntriesChanged(
                self.settings.navigation_entries,
            ));
        }
        if self.settings.language != language {
            cx.emit(SettingsEvent::LanguageChanged(self.settings.language));
        }
        cx.notify();
    }

    fn refresh_notification_permission(&mut self, cx: &mut Context<Self>) {
        self.notification_ui.reset();
        if !self.settings.notification_mode.has_desktop_notifications() {
            return;
        }
        if let Err(reason) = self.notification_platform.capability() {
            self.notification_ui.set_unsupported(reason);
            return;
        }
        let generation = self.notification_ui.begin_status_refresh();
        let platform = self.notification_platform.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { platform.permission() })
                .await;
            this.update(cx, |this, cx| {
                if this
                    .notification_ui
                    .set_permission_result_at(generation, result)
                {
                    cx.emit(SettingsEvent::NotificationPermissionChanged);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn notification_description(&self) -> String {
        let default = tr(DEFAULT_NOTIFICATION_DESCRIPTION);
        self.notification_ui.description(
            self.settings.notification_mode,
            &default,
            self.notification_platform.sound_supported(),
        )
    }

    fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        self.confirm_restore = false;
        self.last_grouping = GroupingMode::Repository;
        self.diffs
            .update(cx, |panel, cx| panel.restore_defaults(cx));
        self.appearance
            .update(cx, |panel, cx| panel.restore_defaults(cx));
        self.typography
            .update(cx, |panel, cx| panel.restore_defaults(cx));
        self.update(|settings| *settings = DeviceSettings::default(), cx);
        self.notification_ui.reset();
    }

    fn toggle_grouping(&mut self, cx: &mut Context<Self>) {
        let current = self.settings.project_grouping;
        if current != GroupingMode::Separate {
            self.last_grouping = current;
        }
        let next = model::toggle_grouping(current, self.last_grouping);
        self.update(|settings| settings.project_grouping = next, cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if let Some((pick, highlighted)) = self.menu {
            let count = pick.labels().len();
            match key {
                "down" => self.menu = Some((pick, (highlighted + 1) % count)),
                "up" => self.menu = Some((pick, (highlighted + count - 1) % count)),
                "home" => self.menu = Some((pick, 0)),
                "end" => self.menu = Some((pick, count - 1)),
                "enter" | "space" => self.pick(pick, highlighted, window, cx),
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let searching = !self.query(cx).is_empty();
        let search_focused = self.search.focus_handle(cx).is_focused(window);
        if key == "/" && !event.keystroke.modifiers.modified() && !search_focused {
            self.swallow_slash = true;
            self.focus_search(window, cx);
            cx.stop_propagation();
            return;
        }
        if !searching {
            return;
        }
        let count = self.results(cx).len();
        if count == 0 {
            return;
        }
        match key {
            "down" => self.active_result = (self.active_result + 1) % count,
            "up" => self.active_result = (self.active_result + count - 1) % count,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl gpui::EventEmitter<Notice> for SettingsDialog {}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return gpui::Empty.into_any_element();
        }
        sync_placeholder(&self.search, "Search", window, cx);
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let pad = if vw >= 1024. {
            40.
        } else if vw >= 640. {
            24.
        } else {
            0.
        };
        let framed = vw >= 640.;
        let (width, height) = if framed {
            ((vw - 2. * pad).min(1280.), (vh - 2. * pad).min(960.))
        } else {
            (vw, vh)
        };
        let tokens = Tokens::of(cx);
        let (backdrop, border, background) = (tokens.backdrop(), tokens.border, tokens.background);
        let nav = self.nav(cx);
        let header = self.header(cx);
        let body = self.body(width - NAV_WIDTH, window, cx);
        let confirm = self.restore_dialog(window, cx);
        let snapshot = self
            .snapshot
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let devices = self
            .devices
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let secrets = self
            .secrets
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let scheduled_tasks = self
            .scheduled_tasks
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let providers = self
            .providers
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let projects = self
            .projects
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let browser = self
            .browser
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let connections = self
            .connections
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let archive = self
            .archive
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let maintenance = self
            .maintenance
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let resource_monitor = self.section == Section::Diagnostics
            && self.resource_monitor.read(cx).confirming_signal();
        let resource_monitor = resource_monitor
            .then(|| {
                self.resource_monitor
                    .update(cx, |panel, cx| panel.overlay(window, cx))
            })
            .flatten();
        let diagnostics = self
            .diagnostics
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let tools = self.tools.update(cx, |panel, cx| panel.overlay(window, cx));
        let sandboxes = self
            .sandboxes
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let access = self
            .access
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let about = self.about.update(cx, |panel, cx| panel.overlay(window, cx));
        let appearance = self
            .appearance
            .update(cx, |panel, cx| panel.overlay(window, cx));
        let voice = self
            .voice
            .update(cx, |panel, cx| panel.voice_overlay(window, cx));
        div()
            .absolute()
            .inset_0()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CloseSettings, window, cx| this.escape(window, cx)))
            .on_action(cx.listener(|this, _: &FocusSettingsSearch, window, cx| {
                this.focus_search(window, cx)
            }))
            .on_key_down(cx.listener(|this, event, window, cx| this.key_down(event, window, cx)))
            .child(
                div()
                    .id("settings-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(backdrop)
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                v_flex()
                    .absolute()
                    .left(px((vw - width) / 2.))
                    .top(px((vh - height) / 2.))
                    .w(px(width))
                    .h(px(height))
                    .overflow_hidden()
                    .occlude()
                    .bg(background)
                    .text_color(tokens.foreground)
                    .when(framed, |popup| {
                        popup
                            .rounded(px(16.))
                            .border_1()
                            .border_color(border)
                            .shadow(vec![gpui::BoxShadow {
                                color: gpui::black().opacity(0.4),
                                offset: gpui::point(px(0.), px(25.)),
                                blur_radius: px(50.),
                                spread_radius: px(-12.),
                                inset: false,
                            }])
                    })
                    .child(
                        h_flex().relative().flex_1().min_h_0().child(nav).child(
                            v_flex().flex_1().min_w_0().h_full().child(header).child(
                                div()
                                    .id("settings-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .when(self.section != Section::Archived, |scroll| {
                                        scroll.overflow_y_scroll().track_scroll(&self.scroll)
                                    })
                                    .child(body),
                            ),
                        ),
                    ),
            )
            .children(confirm)
            .children(devices)
            .children(secrets)
            .children(connections)
            .children(scheduled_tasks)
            .children(providers)
            .children(projects)
            .children(browser)
            .children(snapshot)
            .children(archive)
            .children(maintenance)
            .children(resource_monitor)
            .children(diagnostics)
            .children(tools)
            .children(sandboxes)
            .children(access)
            .children(about)
            .children(appearance)
            .children(voice)
            .into_any_element()
    }
}

impl SettingsDialog {
    /// `SettingsContentLayout`'s header: `h-12 gap-3 border-b ps-5 pe-2`.
    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let (muted, border, foreground) = (theme.muted_foreground, theme.border, theme.foreground);
        let general = self.section == Section::General;
        let disabled = self
            .diffs
            .read(cx)
            .settings()
            .merge_labels(self.settings.changed_labels())
            .is_empty();
        let crumbs = h_flex()
            .min_w_0()
            .items_center()
            .gap_3()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(muted)
                    .child(tr("Settings")),
            )
            .child(div().flex_shrink_0().text_color(muted).child("/"))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(foreground)
                    .child(tr(self.section.label())),
            );
        // `size="xs" variant="ghost"` (_chat.settings.tsx:33): `sm:h-6 gap-1 px-[7px] sm:text-xs`,
        // `disabled:opacity-64 disabled:pointer-events-none`, icon `size-3.5` at `-mx-0.5`.
        let restore = ghost_button("settings-restore", !disabled, cx)
            .h(px(24.))
            .gap_1()
            .px(px(7.))
            .text_xs()
            .when(!disabled, |button| {
                button.on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_restore = true;
                    cx.notify();
                }))
            })
            .child(
                div()
                    .mx(px(-2.))
                    .text_color(muted)
                    .child(Icon::new(Icons::RotateCcw).size(px(14.))),
            )
            .child(tr("Restore device defaults"));
        let close = close_button("settings-close", cx)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        h_flex()
            .h(px(48.))
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .pl_5()
            .pr_2()
            .border_b_1()
            .border_color(border)
            .child(crumbs)
            .child(
                h_flex()
                    .ml_auto()
                    .gap_1()
                    .when(general, |actions| actions.child(restore))
                    .child(close),
            )
            .into_any_element()
    }

    /// `restoreDefaults`: "Restore default settings?", destructive.
    fn restore_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.confirm_restore {
            return None;
        }
        let labels = self
            .diffs
            .read(cx)
            .settings()
            .merge_labels(self.settings.changed_labels())
            .into_iter()
            .map(tr)
            .collect::<Vec<_>>()
            .join(", ");
        let reset = crate::localization::format("921adb918d97c345", &[("settings", &labels)])
            .unwrap_or_else(|| format!("This will reset: {labels}."));
        let (go, dismiss) = (cx.entity(), cx.entity());
        Some(confirm_dialog(
            ConfirmSpec::titled("settings-restore", tr("Restore default settings?"), reset)
                .destructive(),
            move |_, cx| go.update(cx, |this, cx| this.restore_defaults(cx)),
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.confirm_restore = false;
                    cx.notify();
                })
            },
            window,
            cx,
        ))
    }

    /// `SettingsSidebarNav`: `w-60 border-e bg-sidebar`, content inset `p-2`, rows `gap-2`.
    fn nav(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let (muted, sidebar_foreground, hover, border) = (
            theme.muted_foreground,
            theme.foreground,
            theme.sidebar_row_hover,
            theme.border,
        );
        let (sidebar, foreground) = (theme.sidebar, theme.foreground);
        let query = self.query(cx);
        let searching = !query.is_empty();
        let kbd = div()
            .h(px(20.))
            .min_w(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .px_1()
            .bg(foreground.opacity(0.07))
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .child("/");
        let clear = div()
            .id("settings-search-clear")
            .size(px(20.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .text_color(muted)
            .cursor_pointer()
            .hover(move |style| style.bg(hover).text_color(foreground))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.clear_search(window, cx);
                this.focus_search(window, cx);
                cx.notify();
            }))
            .child(Icon::new(IconName::Close).size(px(12.)));
        // `h-8 rounded-md px-2 gap-2 text-sm font-medium`; only hover paints the row.
        let search_row = h_flex()
            .h_8()
            .items_center()
            .gap_2()
            .px_2()
            .rounded(px(6.))
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .hover(move |style| style.bg(hover).text_color(foreground))
            .child(
                div()
                    .flex_shrink_0()
                    .opacity(0.8)
                    .child(Icon::new(IconName::Search).size_4()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(sidebar_foreground)
                    .child(Input::new(&self.search).appearance(false).small()),
            )
            .child(if searching {
                clear.into_any_element()
            } else {
                kbd.into_any_element()
            });
        let body = if searching {
            self.search_results(cx)
        } else {
            self.groups(cx)
        };
        v_flex()
            .w(px(NAV_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(border)
            .bg(sidebar)
            .text_color(sidebar_foreground)
            .child(
                div()
                    .id("settings-nav-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .child(v_flex().gap_2().child(search_row).child(body)),
            )
            .into_any_element()
    }

    fn section_icon(section: Section, active: bool, cx: &App) -> AnyElement {
        let icon = match section {
            Section::General => Icon::new(Icons::Settings2),
            Section::Appearance => Icon::new(Icons::Palette),
            Section::Chat => Icon::new(Icons::MessageSquareText),
            Section::Diffs => Icon::new(Icons::FileDiff),
            Section::Keybindings => Icon::new(Icons::Keyboard),
            Section::Voice => Icon::new(Icons::Mic),
            Section::SnapShot => Icon::empty().path(SNAP_SHOT),
            Section::Providers => Icon::new(Icons::Bot),
            Section::Threads => Icon::new(Icons::MessagesSquare),
            Section::Browser => Icon::new(Icons::Globe),
            Section::Devices => Icon::new(Icons::Smartphone),
            Section::ScheduledTasks => Icon::new(Icons::CalendarClock),
            Section::Projects => Icon::new(Icons::PanelsTopLeft),
            Section::SourceControl => Icon::new(Icons::GitBranch),
            Section::Tools => Icon::new(Icons::Plug),
            Section::Worktrees => Icon::new(Icons::FolderTree),
            Section::Sandboxes => Icon::new(Icons::Box),
            Section::Connections => Icon::new(Icons::Server),
            Section::Access => Icon::new(Icons::ShieldCheck),
            Section::Secrets => Icon::new(Icons::KeyRound),
            Section::Maintenance => Icon::new(Icons::Wrench),
            Section::Diagnostics => Icon::new(Icons::ChartNoAxesColumn),
            Section::Labs => Icon::new(Icons::FlaskConical),
            Section::About => Icon::new(Icons::Info),
            Section::Archived => Icon::new(Icons::Archive),
        };
        div()
            .flex_shrink_0()
            .text_color(if active {
                Tokens::of(cx).foreground
            } else {
                Tokens::of(cx).sidebar_icon
            })
            .child(icon.size_4())
            .into_any_element()
    }

    /// `SidebarMenuButton`: `h-8 rounded-lg px-2.5 gap-2 text-sm`, muted until hovered or active.
    fn groups(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let (muted, foreground, hover, selected) = (
            theme.muted_foreground,
            theme.foreground,
            theme.sidebar_row_hover,
            theme.sidebar_row_selected,
        );
        let mut groups = v_flex().gap_4();
        let tools_available = self.tools_available(cx);
        for (index, nav_group) in NAV_GROUPS.iter().enumerate() {
            let mut rows = v_flex().gap_1();
            for section in nav_group.sections {
                if *section == Section::Tools && !tools_available {
                    continue;
                }
                let target = *section;
                let active = target == self.section;
                let icon = Self::section_icon(target, active, cx);
                rows = rows.child(
                    h_flex()
                        .id(("settings-section", index * 10 + target as usize))
                        .h_8()
                        .items_center()
                        .gap_2()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .text_color(if active {
                            foreground
                        } else {
                            muted.opacity(0.8)
                        })
                        .when(active, |row| row.bg(selected))
                        .when(!active, |row| {
                            row.hover(move |style| style.bg(hover).text_color(foreground))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_section(target, window, cx)
                        }))
                        .child(icon)
                        .child(div().min_w_0().truncate().child(tr(target.label()))),
                );
            }
            groups = groups.child(
                v_flex()
                    .gap_1()
                    .children(nav_group.heading.map(|heading| {
                        div()
                            .px_2()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted.opacity(0.8))
                            .child(tr(heading))
                    }))
                    .child(rows),
            );
        }
        groups.into_any_element()
    }

    /// Results rows: `min-h-10 items-start`, title `text-sm font-medium`, section `text-2xs`.
    fn search_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let results = self.results(cx);
        if results.is_empty() {
            return div()
                .px_2()
                .py_6()
                .text_center()
                .text_xs()
                .text_color(Tokens::of(cx).muted_foreground)
                .child(tr("No settings found"))
                .into_any_element();
        }
        let theme = Tokens::of(cx);
        let (muted, foreground, selected) = (
            theme.muted_foreground,
            theme.foreground,
            theme.sidebar_row_selected,
        );
        v_flex()
            .gap_1()
            .children(results.into_iter().enumerate().map(|(index, item)| {
                h_flex()
                    .id(("settings-result", index))
                    .min_h(px(40.))
                    .items_start()
                    .gap_2()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(index == self.active_result, |row| row.bg(selected))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.active_result != index {
                            this.active_result = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_result = index;
                        this.activate_result(window, cx);
                    }))
                    .child(Self::section_icon(
                        item.section,
                        index == self.active_result,
                        cx,
                    ))
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(foreground)
                                    .child(item.localized_title()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(muted.opacity(0.75))
                                    .child(tr(item.section.label())),
                            ),
                    )
            }))
            .into_any_element()
    }

    /// `SettingsPageContainer`: `max-w-4xl px-6 pt-6 pb-12 gap-8`.
    fn body(&self, content_width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let wide = content_width >= ROW_WIDE + 48.;
        if self.section == Section::Archived {
            self.archive
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            return v_flex()
                .size_full()
                .items_center()
                .child(
                    v_flex()
                        .size_full()
                        .max_w(px(CONTENT_MAX))
                        .pt_6()
                        .gap_8()
                        .child(div().px_6().child(self.scope.clone()))
                        .child(self.archive.clone()),
                )
                .into_any_element();
        }
        let panel = if self.section == Section::General {
            self.general(wide, window, cx)
        } else if self.section == Section::Chat {
            self.chat(wide, window, cx)
        } else if self.section == Section::Diffs {
            self.diffs.update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.diffs.clone().into_any_element()]
        } else if self.section == Section::Appearance {
            self.appearance
                .update(cx, |panel, cx| panel.set_layout(wide, content_width, cx));
            self.typography
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![
                self.appearance.clone().into_any_element(),
                self.typography.clone().into_any_element(),
            ]
        } else if self.section == Section::Labs {
            self.labs.update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.labs.clone().into_any_element()]
        } else if self.section == Section::Maintenance {
            self.maintenance
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.maintenance.clone().into_any_element()]
        } else if self.section == Section::Diagnostics {
            vec![
                self.resource_monitor.clone().into_any_element(),
                self.diagnostics.clone().into_any_element(),
            ]
        } else if self.section == Section::Devices {
            self.devices
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.devices.clone().into_any_element()]
        } else if self.section == Section::SourceControl {
            self.source_control.update(cx, |panel, cx| {
                panel.set_wide(wide, cx);
                panel.set_time_format(self.settings.time_format, cx);
            });
            vec![self.source_control.clone().into_any_element()]
        } else if self.section == Section::Threads {
            self.threads
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.threads.clone().into_any_element()]
        } else if self.section == Section::Worktrees {
            self.worktrees
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.worktrees.clone().into_any_element()]
        } else if self.section == Section::Voice {
            self.voice.update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.voice.clone().into_any_element()]
        } else if self.section == Section::Browser {
            self.browser
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.browser.clone().into_any_element()]
        } else if self.section == Section::Secrets {
            self.secrets
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.secrets.clone().into_any_element()]
        } else if self.section == Section::Tools {
            self.tools.update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.tools.clone().into_any_element()]
        } else if self.section == Section::ScheduledTasks {
            self.scheduled_tasks
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.scheduled_tasks.clone().into_any_element()]
        } else if self.section == Section::Providers {
            self.providers.update(cx, |panel, cx| {
                panel.set_wide(wide, cx);
                panel.set_container(content_width.min(CONTENT_MAX + 48.) - 48., cx);
            });
            vec![self.providers.clone().into_any_element()]
        } else if self.section == Section::Projects {
            self.projects
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.projects.clone().into_any_element()]
        } else if self.section == Section::Connections {
            self.connections
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.connections.clone().into_any_element()]
        } else if self.section == Section::Access {
            vec![self.access.clone().into_any_element()]
        } else if self.section == Section::Sandboxes {
            self.sandboxes
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.sandboxes.clone().into_any_element()]
        } else if self.section == Section::Keybindings {
            self.keybindings
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.keybindings.clone().into_any_element()]
        } else if self.section == Section::SnapShot {
            self.snapshot
                .update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.snapshot.clone().into_any_element()]
        } else if self.section == Section::About {
            self.about.update(cx, |panel, cx| panel.set_wide(wide, cx));
            vec![self.about.clone().into_any_element()]
        } else {
            Vec::new()
        };
        // The web hides the scope sentence on device-only tabs; the tabs that apply a scope list here.
        let scoped = matches!(
            self.section,
            Section::Labs
                | Section::Maintenance
                | Section::Devices
                | Section::SourceControl
                | Section::Threads
                | Section::Worktrees
                | Section::Voice
                | Section::Browser
                | Section::Secrets
                | Section::ScheduledTasks
                | Section::Providers
                | Section::Projects
                | Section::Keybindings
                | Section::Tools
                | Section::Diagnostics
        );
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(CONTENT_MAX))
                    .gap_8()
                    .px_6()
                    .pt_6()
                    .pb_12()
                    .children(scoped.then(|| self.scope.clone().into_any_element()))
                    .children(panel),
            )
            .into_any_element()
    }

    fn reset(
        &self,
        id: &'static str,
        changed: bool,
        restore: fn(&mut DeviceSettings, &DeviceSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = cx.entity();
        changed.then(|| {
            reset_button(
                id,
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.update(|s| restore(s, &DeviceSettings::default()), cx)
                    })
                },
                window,
                cx,
            )
        })
    }

    fn flag(
        &self,
        id: &'static str,
        checked: bool,
        toggle: fn(&mut DeviceSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        switch(
            id,
            checked,
            Rc::new(move |_, cx| view.update(cx, |this, cx| this.update(toggle, cx))),
            window,
            cx,
        )
    }

    /// `Select` (select.tsx) over a `Popover`; Enter, Space and the arrows open it.
    fn select(&self, pick: Pick, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let labels = pick.labels();
        let selected = pick.selected(&self.settings);
        let open = matches!(self.menu, Some((open, _)) if open == pick);
        let highlighted = match self.menu {
            Some((open, index)) if open == pick => index,
            _ => usize::MAX,
        };
        let slot = Pick::ALL.iter().position(|p| *p == pick).unwrap_or(0);
        let on_key: KeyHandler = {
            let view = view.clone();
            Rc::new(move |event, _, cx| {
                if matches!(
                    event.keystroke.key.as_str(),
                    "enter" | "space" | "down" | "up"
                ) {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| this.open_menu(pick, cx));
                }
            })
        };
        let trigger = SelectTrigger::new(
            pick.id(),
            labels[selected].clone(),
            pick.width(),
            self.triggers[slot].clone(),
            on_key,
        )
        .debug_id(pick.id());
        let trigger = if pick.auto_width() {
            trigger.auto_width()
        } else {
            trigger
        };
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
                    if this.menu.is_some_and(|(_, current)| current != index) {
                        this.menu = Some((pick, index));
                        cx.notify();
                    }
                })
            })
        };
        let check = pick == Pick::SendShortcut;
        Popover::new(("settings-select", slot))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |opened, window, cx| {
                view.update(cx, |this, cx| {
                    if *opened {
                        this.open_menu(pick, cx);
                    } else if this.menu.is_some_and(|(current, _)| current == pick) {
                        this.close_menu(window, cx);
                    }
                })
            })
            .trigger(trigger)
            .content(move |_, _, cx| {
                let menu = Menu {
                    icons: Vec::new(),
                    headings: Vec::new(),
                    descriptions: Vec::new(),
                    id: pick.id(),
                    labels: labels.iter().map(|l| l.to_string().into()).collect(),
                    selected,
                    highlighted,
                    width: pick.width(),
                    on_pick: on_pick.clone(),
                    on_hover: on_hover.clone(),
                };
                if check {
                    select_menu_checked(&menu, cx)
                } else {
                    select_menu(&menu, cx)
                }
            })
            .into_any_element()
    }

    /// `SidebarNavigationSettings`: a checkbox menu that stays open while entries are toggled.
    fn navigation_entries(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let entries = NavigationEntry::NATIVE;
        let navigation = self.settings.navigation_entries;
        let visible = navigation.visible_count(&entries);
        let open = matches!(self.menu, Some((Pick::Navigation, _)));
        let highlighted = match self.menu {
            Some((Pick::Navigation, index)) => index,
            _ => usize::MAX,
        };
        let slot = Pick::ALL
            .iter()
            .position(|pick| *pick == Pick::Navigation)
            .unwrap_or(0);
        let on_key: KeyHandler = {
            let view = view.clone();
            Rc::new(move |event, _, cx| {
                if matches!(
                    event.keystroke.key.as_str(),
                    "enter" | "space" | "down" | "up"
                ) {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| this.open_menu(Pick::Navigation, cx));
                }
            })
        };
        let trigger = SelectTrigger::new(
            Pick::Navigation.id(),
            enabled_count(visible, entries.len()),
            Pick::Navigation.width(),
            self.triggers[slot].clone(),
            on_key,
        )
        .debug_id("settings-navigation-entries");
        let popover_view = view.clone();
        Popover::new(("settings-select", slot))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |opened, window, cx| {
                popover_view.update(cx, |this, cx| {
                    if *opened {
                        this.open_menu(Pick::Navigation, cx);
                    } else if this
                        .menu
                        .is_some_and(|(current, _)| current == Pick::Navigation)
                    {
                        this.close_menu(window, cx);
                    }
                })
            })
            .trigger(trigger)
            .content(move |_, _, cx| {
                let theme = Tokens::of(cx);
                let mut menu = popup_shell(176., cx);
                for (index, entry) in entries.iter().copied().enumerate() {
                    let (toggle, hover) = (view.clone(), view.clone());
                    let shown = navigation.is_visible(entry);
                    menu = menu.child(
                        h_flex()
                            .id(("settings-navigation-entry", index))
                            .debug_selector(move || {
                                format!("settings-navigation-entry-{}", entry.wire())
                            })
                            .min_h(px(28.))
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .text_sm()
                            .text_color(theme.foreground)
                            .cursor_pointer()
                            .when(highlighted == index, |row| row.bg(theme.accent))
                            .on_hover(move |entered, _, cx| {
                                if *entered {
                                    hover.update(cx, |this, cx| {
                                        if this.menu.is_some_and(|(_, current)| current != index) {
                                            this.menu = Some((Pick::Navigation, index));
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_click(move |_, window, cx| {
                                toggle.update(cx, |this, cx| {
                                    this.pick(Pick::Navigation, index, window, cx)
                                })
                            })
                            .child(div().size(px(14.)).flex_shrink_0().when(shown, |slot| {
                                slot.child(Icon::new(Icons::Check).size(px(14.)))
                            }))
                            .child(tr(entry.label())),
                    );
                }
                menu
            })
            .into_any_element()
    }

    /// `ChatSettingsPanel` (SettingsPanels.tsx:1158-1330): Composer, Follow-ups, Activity and
    /// Screen reader.
    fn chat(&self, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.settings;
        let d = DeviceSettings::default();
        let view = cx.entity();
        let skills = chat_row(
            "Show skills in slash menu",
            tr("Also include skills in the / command menu. Skills always appear when you type $."),
            self.reset(
                "settings-reset-skills-in-slash-menu",
                s.skills_in_slash_menu != d.skills_in_slash_menu,
                |s, d| s.skills_in_slash_menu = d.skills_in_slash_menu,
                window,
                cx,
            ),
            self.flag(
                "settings-skills-in-slash-menu",
                s.skills_in_slash_menu,
                |s| s.skills_in_slash_menu = !s.skills_in_slash_menu,
                window,
                cx,
            ),
            wide,
            cx,
        );
        let advanced = disclosure(
            "settings-advanced",
            self.advanced_open,
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.advanced_open = !this.advanced_open;
                    cx.notify();
                })
            }),
            vec![skills.into_any_element()],
            window,
            cx,
        );
        let composer = group(
            vec![
                chat_row(
                    "Rich text composer",
                    tr("Show formatted Markdown as you type."),
                    self.reset(
                        "settings-reset-rich-text-composer",
                        s.composer_rich_text != d.composer_rich_text,
                        |s, d| s.composer_rich_text = d.composer_rich_text,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-rich-text-composer",
                        s.composer_rich_text,
                        |s| s.composer_rich_text = !s.composer_rich_text,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                )
                .into_any_element(),
                chat_row(
                    "Send shortcut",
                    tr("Choose when Enter sends a prompt or inserts a new line"),
                    self.reset(
                        "settings-reset-send-shortcut",
                        s.send_shortcut != d.send_shortcut,
                        |s, d| s.send_shortcut = d.send_shortcut,
                        window,
                        cx,
                    ),
                    self.select(Pick::SendShortcut, cx),
                    wide,
                    cx,
                )
                .into_any_element(),
                advanced,
            ],
            cx,
        );
        let follow_ups = group(
            vec![
                chat_row(
                    "Follow-up behavior",
                    model::follow_up_description(s.send_shortcut, MAC),
                    self.reset(
                        "settings-reset-follow-up-behavior",
                        s.follow_up != d.follow_up,
                        |s, d| s.follow_up = d.follow_up,
                        window,
                        cx,
                    ),
                    self.select(Pick::FollowUp, cx),
                    wide,
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );
        let side_threads = group(
            vec![
                chat_row(
                    "Open subagents and side chats in",
                    crate::localization::side_thread_help().to_owned(),
                    self.reset(
                        "settings-reset-side-thread-open-target",
                        s.side_thread_open_target != d.side_thread_open_target,
                        |s, d| s.side_thread_open_target = d.side_thread_open_target,
                        window,
                        cx,
                    ),
                    self.select(Pick::SideThreadOpenTarget, cx),
                    wide,
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );
        let activity = group(
            vec![
                chat_row(
                    "Tool calls in chat",
                    tr("Hide the commands, edits, and searches agents run. Hide successful keeps failures. Zen shows only final answers. Approvals, questions, and errors always show."),
                    self.reset(
                        "settings-reset-tool-calls",
                        s.tool_calls != d.tool_calls,
                        |s, d| s.tool_calls = d.tool_calls,
                        window,
                        cx,
                    ),
                    self.select(Pick::ToolCalls, cx),
                    wide,
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );
        let screen_reader = group(
            vec![
                chat_row(
                    "Screen reader announcements",
                    tr("What a screen reader hears from the open thread: a turn starting, needing you, and ending. Status and messages adds what the agent writes before its last message. Everything adds each step."),
                    self.reset(
                        "settings-reset-screen-reader-announcements",
                        s.screen_reader_announcements != d.screen_reader_announcements,
                        |s, d| s.screen_reader_announcements = d.screen_reader_announcements,
                        window,
                        cx,
                    ),
                    self.select(Pick::ScreenReaderAnnouncements, cx),
                    wide,
                    cx,
                )
                .into_any_element(),
                chat_row(
                    "Screen reader window title",
                    tr("Start the window title with the thread's status, like Needs approval, and its name, so screen readers read them first when you switch apps. Taskbars, shared screens, and time trackers see it too."),
                    self.reset(
                        "settings-reset-screen-reader-window-title",
                        s.screen_reader_window_title != d.screen_reader_window_title,
                        |s, d| s.screen_reader_window_title = d.screen_reader_window_title,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-screen-reader-window-title",
                        s.screen_reader_window_title,
                        |s| s.screen_reader_window_title = !s.screen_reader_window_title,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );
        vec![
            chat_section("Composer", composer).into_any_element(),
            chat_section("Follow-ups", follow_ups).into_any_element(),
            chat_section("Subagents and side chats", side_threads).into_any_element(),
            chat_section("Activity", activity).into_any_element(),
            chat_section("Screen reader", screen_reader).into_any_element(),
        ]
    }

    /// `GeneralSettingsPanel` (SettingsPanels.tsx:781-1067): Notifications, Sidebar,
    /// Confirmations, Display.
    fn general(&self, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.settings;
        let d = DeviceSettings::default();
        let view = cx.entity();
        let grouping = {
            let view = view.clone();
            switch(
                "settings-project-grouping",
                s.project_grouping != GroupingMode::Separate,
                Rc::new(move |_, cx| view.update(cx, |this, cx| this.toggle_grouping(cx))),
                window,
                cx,
            )
        };
        let rows = |items: Vec<gpui::Div>| {
            items
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };
        let navigation_reset = {
            let view = view.clone();
            (!s.navigation_entries.to_hidden().is_empty()).then(|| {
                reset_button_labeled(
                    "settings-reset-navigation-entries",
                    "Show all navigation entries",
                    move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.update(
                                |settings| {
                                    settings.navigation_entries =
                                        model::NavigationEntries::default();
                                },
                                cx,
                            )
                        })
                    },
                    window,
                    cx,
                )
            })
        };

        let notifications = group(
            rows(vec![
                row(
                    tr("Thread notifications"),
                    self.notification_description(),
                    self.reset(
                        "settings-reset-thread-notifications",
                        s.notification_mode != d.notification_mode,
                        |s, d| s.notification_mode = d.notification_mode,
                        window,
                        cx,
                    ),
                    self.select(Pick::Notifications, cx),
                    wide,
                    cx,
                ),
                row(
                    tr("In-app notifications"),
                    tr(
                        "Show a toast when another thread finishes, fails, or needs input or approval while this app has focus.",
                    ),
                    self.reset(
                        "settings-reset-in-app-notifications",
                        s.in_app_notifications != d.in_app_notifications,
                        |s, d| s.in_app_notifications = d.in_app_notifications,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-in-app-notifications",
                        s.in_app_notifications,
                        |s| s.in_app_notifications = !s.in_app_notifications,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
            ]),
            cx,
        );
        let sidebar = group(
            rows(vec![
                row(
                    tr("Navigation entries"),
                    tr(
                        "Choose which links appear in the sidebar. Settings always stays visible. Saved on this device.",
                    ),
                    navigation_reset,
                    self.navigation_entries(cx),
                    wide,
                    cx,
                ),
                row(
                    tr("Project grouping"),
                    tr("Combine matching repositories across environments."),
                    self.reset(
                        "settings-reset-project-grouping",
                        s.project_grouping != d.project_grouping,
                        |s, d| s.project_grouping = d.project_grouping,
                        window,
                        cx,
                    ),
                    grouping,
                    wide,
                    cx,
                ),
                row(
                    tr("Project order"),
                    tr("Order of projects in the sidebar project picker and command palette."),
                    self.reset(
                        "settings-reset-project-order",
                        s.project_order != d.project_order,
                        |s, d| s.project_order = d.project_order,
                        window,
                        cx,
                    ),
                    self.select(Pick::ProjectOrder, cx),
                    wide,
                    cx,
                ),
                row(
                    tr("Working section"),
                    tr(
                        "Fold working and monitoring threads into a Working section. They return to the top of the inbox when they need you. The boring sidebar in Labs has no Working section.",
                    ),
                    self.reset(
                        "settings-reset-working-section",
                        s.working_shelf != d.working_shelf,
                        |s, d| s.working_shelf = d.working_shelf,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-working-section",
                        s.working_shelf,
                        |s| s.working_shelf = !s.working_shelf,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
            ]),
            cx,
        );
        let confirmations = group(
            rows(vec![
                row(
                    tr("Unpin confirmation"),
                    tr("Ask before unpinning a thread from the pinned section."),
                    self.reset(
                        "settings-reset-unpin-confirmation",
                        s.confirm_unpin != d.confirm_unpin,
                        |s, d| s.confirm_unpin = d.confirm_unpin,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-unpin-confirmation",
                        s.confirm_unpin,
                        |s| s.confirm_unpin = !s.confirm_unpin,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                row(
                    tr("Archive confirmation"),
                    tr(
                        "Require a second click on the inline archive action before a thread is archived.",
                    ),
                    self.reset(
                        "settings-reset-archive-confirmation",
                        s.confirm_archive != d.confirm_archive,
                        |s, d| s.confirm_archive = d.confirm_archive,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-archive-confirmation",
                        s.confirm_archive,
                        |s| s.confirm_archive = !s.confirm_archive,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                row(
                    tr("Delete confirmation"),
                    tr("Ask before deleting a thread and its chat history."),
                    self.reset(
                        "settings-reset-delete-confirmation",
                        s.confirm_delete != d.confirm_delete,
                        |s, d| s.confirm_delete = d.confirm_delete,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-delete-confirmation",
                        s.confirm_delete,
                        |s| s.confirm_delete = !s.confirm_delete,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                row(
                    tr("Terminal close confirmation"),
                    tr("Ask before closing terminals and stopping their running processes."),
                    self.reset(
                        "settings-reset-terminal-close-confirmation",
                        s.confirm_terminal_close != d.confirm_terminal_close,
                        |s, d| s.confirm_terminal_close = d.confirm_terminal_close,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-terminal-close-confirmation",
                        s.confirm_terminal_close,
                        |s| s.confirm_terminal_close = !s.confirm_terminal_close,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                row(
                    tr("Quit shortcut"),
                    tr("Hold mode also quits on two quick presses."),
                    self.reset(
                        "settings-reset-quit-shortcut",
                        s.confirm_quit != d.confirm_quit,
                        |s, d| s.confirm_quit = d.confirm_quit,
                        window,
                        cx,
                    ),
                    self.select(Pick::Quit, cx),
                    wide,
                    cx,
                ),
            ]),
            cx,
        );
        let display = group(
            rows(vec![
                row(
                    tr("Language"),
                    tr("System default follows your browser or OS language."),
                    self.reset(
                        "settings-reset-language",
                        s.language != d.language,
                        |s, d| s.language = d.language,
                        window,
                        cx,
                    ),
                    self.select(Pick::Language, cx),
                    wide,
                    cx,
                ),
                row(
                    tr("Time format"),
                    tr("System default follows your browser or OS clock preference."),
                    self.reset(
                        "settings-reset-time-format",
                        s.time_format != d.time_format,
                        |s, d| s.time_format = d.time_format,
                        window,
                        cx,
                    ),
                    self.select(Pick::Time, cx),
                    wide,
                    cx,
                ),
            ]),
            cx,
        );
        vec![
            section(tr("Notifications"), notifications).into_any_element(),
            section(tr("Sidebar"), sidebar).into_any_element(),
            section(tr("Confirmations"), confirmations).into_any_element(),
            section(tr("Display"), display).into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn tools_search_follows_the_gateway_capability(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, _calls) = async_channel::unbounded();
        let (dialog, ref mut cx) = cx.add_window_view(|window, cx| {
            let mut dialog = SettingsDialog::new(actions, window, cx);
            dialog.set_tools_data(
                Some(crate::settings_tools::ToolsConfig::default()),
                None,
                cx,
            );
            dialog
                .search
                .update(cx, |input, cx| input.set_value("mcp", window, cx));
            dialog
        });

        cx.update(|_, cx| {
            let dialog = dialog.read(cx);
            assert!(
                !dialog
                    .results(cx)
                    .iter()
                    .any(|item| item.section == Section::Tools)
            );
        });

        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.set_tools_data(
                    Some(crate::settings_tools::ToolsConfig {
                        mcp_gateway_enabled: true,
                        mcp_servers: Default::default(),
                    }),
                    None,
                    cx,
                );
            });
        });

        cx.update(|_, cx| {
            let dialog = dialog.read(cx);
            let tools = dialog
                .results(cx)
                .into_iter()
                .filter(|item| item.section == Section::Tools)
                .map(|item| item.id)
                .collect::<Vec<_>>();
            assert_eq!(tools, vec!["mcp-servers"]);
        });
    }

    use crate::connection::Action;
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::settings_labs::{Environment, ScopeData};
    use crate::settings_sandboxes::{
        ConfigurationStatus, Execution, GuestState, SandboxInventory, WorkspaceReservation,
    };

    fn permission() -> PermissionState {
        PermissionState::granted(ScopeRequirement::OrchestrationRead)
    }

    fn environment(id: &str, label: &str) -> Environment {
        Environment {
            id: id.to_owned(),
            label: label.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: crate::projects::MachineKind::Desktop,
            connected: true,
            writable: false,
            permission: permission(),
        }
    }

    fn scope(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn inventory(workspaces: usize) -> SandboxInventory {
        SandboxInventory {
            configured: true,
            configuration_status: ConfigurationStatus::Ready,
            projects: Vec::new(),
            workspaces: (0..workspaces)
                .map(|index| WorkspaceReservation {
                    thread_id: format!("thread-{index}"),
                    project_root: "/work/app".to_owned(),
                    repository: "example".to_owned(),
                    branch: "main".to_owned(),
                    path: None,
                    execution: Execution::Host,
                    guest_state: Some(GuestState::Ready),
                    lease_id: None,
                    deadline_ms: None,
                    expired: false,
                })
                .collect(),
        }
    }

    fn dialog(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        gpui::Entity<SettingsDialog>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (dialog, mut cx) =
            cx.add_window_view(|window, cx| SettingsDialog::new(actions.clone(), window, cx));
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog
                    .scope
                    .update(cx, |scope, cx| scope.set_data(data, cx));
                dialog.open(window, cx);
            });
        });
        (dialog, calls, cx)
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked_with_frame();
    }

    #[gpui::test]
    fn navigation_entries_toggle_and_reset_from_the_menu(cx: &mut gpui::TestAppContext) {
        let (dialog, _calls, ref mut cx) =
            dialog(cx, scope(vec![environment("primary", "Primary")]));
        super::test_support::draw(cx);
        assert!(cx.debug_bounds("settings-navigation-entries").is_some());

        super::test_support::click(cx, "settings-navigation-entries");
        assert!(
            cx.debug_bounds("settings-navigation-entry-pullRequests")
                .is_some()
        );
        assert!(
            cx.debug_bounds("settings-navigation-entry-issues")
                .is_some()
        );
        assert!(cx.debug_bounds("settings-navigation-entry-usage").is_some());

        super::test_support::click(cx, "settings-navigation-entry-pullRequests");
        let navigation = cx.update(|_, cx| dialog.read(cx).settings.navigation_entries);
        assert!(navigation.is_hidden(NavigationEntry::PullRequests));
        assert!(navigation.is_visible(NavigationEntry::Usage));
        assert!(navigation.is_visible(NavigationEntry::Issues));
        assert!(
            cx.debug_bounds("settings-navigation-entry-usage").is_some(),
            "the checkbox menu stays open for another toggle"
        );

        super::test_support::click(cx, "settings-navigation-entry-issues");
        let navigation = cx.update(|_, cx| dialog.read(cx).settings.navigation_entries);
        assert!(navigation.is_hidden(NavigationEntry::PullRequests));
        assert!(navigation.is_hidden(NavigationEntry::Issues));
        assert!(navigation.is_visible(NavigationEntry::Usage));

        super::test_support::click(cx, "settings-navigation-entry-usage");
        let navigation = cx.update(|_, cx| dialog.read(cx).settings.navigation_entries);
        assert!(navigation.is_hidden(NavigationEntry::PullRequests));
        assert!(navigation.is_hidden(NavigationEntry::Issues));
        assert!(navigation.is_hidden(NavigationEntry::Usage));
        assert!(
            cx.debug_bounds("settings-reset-navigation-entries")
                .is_some()
        );

        super::test_support::click(cx, "settings-reset-navigation-entries");
        let navigation = cx.update(|_, cx| dialog.read(cx).settings.navigation_entries);
        assert_eq!(navigation, model::NavigationEntries::default());
    }

    #[gpui::test]
    fn side_thread_open_target_selects_and_resets_in_chat(cx: &mut gpui::TestAppContext) {
        let (dialog, _calls, ref mut cx) =
            dialog(cx, scope(vec![environment("primary", "Primary")]));
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.enter_section(Section::Chat, window, cx);
            });
        });
        super::test_support::draw(cx);
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, _| {
                dialog.scroll.set_offset(gpui::point(px(0.), px(-2000.)));
            });
        });
        super::test_support::draw(cx);
        assert!(
            cx.debug_bounds("settings-side-thread-open-target")
                .is_some()
        );

        super::test_support::click(cx, "settings-side-thread-open-target");
        super::test_support::click(cx, "settings-side-thread-open-target-1");
        assert_eq!(
            cx.update(|_, cx| dialog.read(cx).settings.side_thread_open_target),
            model::SideThreadOpenTarget::Main
        );
        assert!(
            cx.debug_bounds("settings-reset-side-thread-open-target")
                .is_some()
        );

        super::test_support::click(cx, "settings-reset-side-thread-open-target");
        assert_eq!(
            cx.update(|_, cx| dialog.read(cx).settings.side_thread_open_target),
            model::SideThreadOpenTarget::Panel
        );
    }

    #[gpui::test]
    fn chat_settings_follow_a_runtime_language_switch(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (dialog, _calls, ref mut cx) =
            dialog(cx, scope(vec![environment("primary", "Primary")]));
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.enter_section(Section::Chat, window, cx);
            });
        });
        draw(cx);
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, _| {
                dialog.scroll.set_offset(gpui::point(px(0.), px(-2000.)));
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("chat-row-Rich text composer").is_some());
        super::test_support::click(cx, "settings-advanced");
        assert!(
            cx.debug_bounds("settings-advanced-label-Advanced")
                .is_some()
        );

        let _german = crate::localization::test_locale("de");
        cx.update(|_, cx| dialog.update(cx, |_, cx| cx.notify()));
        draw(cx);
        assert!(
            Pick::SendShortcut
                .labels()
                .iter()
                .any(|label| label.contains("für mehrzeilige Prompts"))
        );
        assert!(
            Pick::FollowUp
                .labels()
                .iter()
                .any(|label| label == "Umlenken")
        );
        assert!(
            cx.debug_bounds("settings-advanced-label-Erweitert")
                .is_some()
        );
        let selectors = [
            "chat-row-Skills im Slash-Menü anzeigen",
            "chat-row-Rich-Text-Eingabefeld",
            "chat-row-Tastenkürzel zum Senden",
            "chat-row-Verhalten bei Folgenachrichten",
            "chat-row-Subagenten und Nebenchats öffnen in",
            "chat-row-Tool-Aufrufe im Chat",
            "chat-row-Screenreader-Ansagen",
            "chat-row-Fenstertitel für Screenreader",
            "chat-section-Eingabefeld",
            "chat-section-Folgenachrichten",
            "chat-section-Subagenten und Nebenchats",
            "chat-section-Aktivität",
            "chat-section-Screenreader",
        ];
        let mut rendered = vec![false; selectors.len()];
        for offset in [0., -700., -1400., -2100., -2800.] {
            cx.update(|_, cx| {
                dialog.update(cx, |dialog, _| {
                    dialog.scroll.set_offset(gpui::point(px(0.), px(offset)));
                });
            });
            draw(cx);
            for (index, selector) in selectors.iter().enumerate() {
                rendered[index] |= cx.debug_bounds(selector).is_some();
            }
        }
        for (selector, rendered) in selectors.iter().zip(rendered) {
            assert!(rendered, "{selector} should be rendered");
        }
        let _japanese = crate::localization::test_locale("ja");
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.scroll.set_offset(gpui::point(px(0.), px(0.)));
                cx.notify();
            });
        });
        draw(cx);
        assert_eq!(enabled_count(2, 3), "3 個中 2 個がオン");
        assert_eq!(
            cx.update(|_, cx| dialog
                .read(cx)
                .search
                .read(cx)
                .presentation()
                .placeholder()
                .to_string()),
            "検索"
        );
        assert!(
            cx.debug_bounds("settings-advanced-label-詳細設定")
                .is_some()
        );
        assert_eq!(
            crate::settings_voice::Mic::Default.name(),
            "システムのデフォルト"
        );
        let device = crate::settings_voice::Mic::Device {
            id: "studio".into(),
            label: "System default".into(),
        };
        assert_eq!(device.name(), "System default");
    }

    #[gpui::test]
    fn maintenance_view_diagnostics_opens_the_selected_environment(cx: &mut gpui::TestAppContext) {
        let (dialog, _calls, ref mut cx) = dialog(
            cx,
            scope(vec![
                environment("primary", "Primary"),
                environment("linked", "Linked"),
            ]),
        );
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.enter_section(Section::Maintenance, window, cx);
                dialog.scope.update(cx, |scope, cx| {
                    scope.set_scope(
                        crate::settings_labs::ScopeSearch {
                            project: None,
                            machine: Some("linked".to_owned()),
                        },
                        cx,
                    );
                });
            });
        });
        draw(cx);
        let point = cx
            .debug_bounds("settings-view-diagnostics")
            .expect("View diagnostics button is painted")
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        draw(cx);

        let (section, machine) = cx.update(|_, cx| {
            let dialog = dialog.read(cx);
            (
                dialog.section,
                dialog.scope.read(cx).search().machine.clone(),
            )
        });
        assert_eq!(section, Section::Diagnostics);
        assert_eq!(machine.as_deref(), Some("linked"));
    }

    #[gpui::test]
    fn summary_navigation_selects_sandboxes_and_reveals_the_linked_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let (dialog, _calls, ref mut cx) = dialog(
            cx,
            scope(vec![
                environment("primary", "Primary"),
                environment("linked", "Linked"),
            ]),
        );
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.enter_section(Section::Connections, window, cx);
                dialog.connections.update(cx, |_, cx| {
                    cx.emit(ConnectionsEvent::OpenSandboxes("linked".to_owned()));
                });
            });
        });
        draw(cx);

        let (section, focused) = cx.update(|_, cx| {
            let dialog = dialog.read(cx);
            (
                dialog.section,
                dialog
                    .sandboxes
                    .read(cx)
                    .focused_environment()
                    .map(str::to_owned),
            )
        });
        assert_eq!(section, Section::Sandboxes);
        assert_eq!(focused.as_deref(), Some("linked"));
    }

    #[gpui::test]
    fn revealing_an_offscreen_environment_scrolls_its_section_into_view(
        cx: &mut gpui::TestAppContext,
    ) {
        let (dialog, _calls, ref mut cx) = dialog(
            cx,
            scope(vec![
                environment("primary", "Primary"),
                environment("env-a", "Environment A"),
                environment("env-b", "Environment B"),
            ]),
        );
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.enter_section(Section::Connections, window, cx);
            });
        });
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.sandboxes.update(cx, |panel, cx| {
                    for environment in ["primary", "env-a", "env-b"] {
                        panel.seed_environment_for_test(environment, permission(), inventory(8));
                    }
                    cx.notify();
                });
            });
        });
        draw(cx);
        assert_eq!(cx.update(|_, cx| dialog.read(cx).scroll.offset().y), px(0.));
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.connections.update(cx, |_, cx| {
                    cx.emit(ConnectionsEvent::OpenSandboxes("env-b".to_owned()));
                });
            });
        });
        draw(cx);
        draw(cx);
        let offset = cx.update(|_, cx| dialog.read(cx).scroll.offset());
        assert!(
            offset.y < px(0.),
            "the linked section should scroll down, got {offset:?}"
        );
    }

    #[gpui::test]
    fn a_linked_environment_gateway_opens_tools_nav_and_search(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, _calls) = async_channel::unbounded();
        let (dialog, ref mut cx) = cx.add_window_view(|window, cx| {
            let mut dialog = SettingsDialog::new(actions, window, cx);
            dialog.set_labs_data(
                crate::settings_labs::ScopeData {
                    ready: true,
                    environments: vec![
                        crate::settings_labs::Environment {
                            id: "primary".to_owned(),
                            label: "Primary".to_owned(),
                            address: String::new(),
                            display_url: String::new(),
                            machine: crate::projects::MachineKind::Desktop,
                            connected: true,
                            writable: true,
                            permission: crate::permissions::PermissionState::granted(
                                crate::permissions::ScopeRequirement::OrchestrationRead,
                            ),
                        },
                        crate::settings_labs::Environment {
                            id: "linked".to_owned(),
                            label: "Linked".to_owned(),
                            address: String::new(),
                            display_url: String::new(),
                            machine: crate::projects::MachineKind::Laptop,
                            connected: true,
                            writable: false,
                            permission: crate::permissions::PermissionState::granted(
                                crate::permissions::ScopeRequirement::OrchestrationRead,
                            ),
                        },
                    ],
                    projects: Vec::new(),
                },
                None,
                cx,
            );
            dialog.set_tools_data(
                Some(crate::settings_tools::ToolsConfig::default()),
                None,
                cx,
            );
            dialog
                .search
                .update(cx, |input, cx| input.set_value("mcp", window, cx));
            dialog
        });

        cx.update(|_, cx| {
            let dialog = dialog.read(cx);
            assert!(!dialog.tools_available(cx));
            assert!(
                !dialog
                    .results(cx)
                    .iter()
                    .any(|item| item.section == Section::Tools)
            );
        });

        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.set_environment_tools(
                    "linked".to_owned(),
                    crate::settings_tools::EnvironmentToolsConfig {
                        tools: crate::settings_tools::ToolsConfig {
                            mcp_gateway_enabled: true,
                            mcp_servers: Default::default(),
                        },
                        managed_policy: None,
                    },
                    cx,
                );
            });
        });

        cx.update(|_, cx| {
            let dialog = dialog.read(cx);
            assert!(dialog.tools_available(cx));
            let tools = dialog
                .results(cx)
                .into_iter()
                .filter(|item| item.section == Section::Tools)
                .map(|item| item.id)
                .collect::<Vec<_>>();
            assert_eq!(tools, vec!["mcp-servers"]);
        });

        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.set_environment_tools(
                    "linked".to_owned(),
                    crate::settings_tools::EnvironmentToolsConfig::default(),
                    cx,
                );
                assert!(!dialog.tools_available(cx));
                assert!(
                    !dialog
                        .results(cx)
                        .iter()
                        .any(|item| item.section == Section::Tools)
                );
            });
        });
    }
    #[gpui::test]
    fn both_thread_actions_keep_the_owning_linked_environment(cx: &mut gpui::TestAppContext) {
        let (dialog, _calls, ref mut cx) = dialog(
            cx,
            scope(vec![
                environment("primary", "Primary"),
                environment("linked", "Linked"),
            ]),
        );
        let (events, received) = async_channel::unbounded();
        cx.update(|_, cx| {
            cx.subscribe(&dialog, move |_, event: &SettingsEvent, _| {
                let _ = events.try_send(event.clone());
            })
            .detach();
        });
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.scheduled_tasks.update(cx, |_, cx| {
                    cx.emit(ScheduledTasksEvent::OpenThread {
                        environment: "linked".to_owned(),
                        thread_id: "thread-task".to_owned(),
                    });
                });
                dialog.sandboxes.update(cx, |_, cx| {
                    cx.emit(SandboxesEvent::OpenThread {
                        environment: "linked".to_owned(),
                        thread_id: "thread-sandbox".to_owned(),
                    });
                });
            });
        });

        assert_eq!(
            received.try_recv().expect("scheduled task thread"),
            SettingsEvent::OpenThread {
                environment: "linked".to_owned(),
                thread_id: "thread-task".to_owned(),
            }
        );
        assert_eq!(
            received.try_recv().expect("sandbox thread"),
            SettingsEvent::OpenThread {
                environment: "linked".to_owned(),
                thread_id: "thread-sandbox".to_owned(),
            }
        );
    }
}
