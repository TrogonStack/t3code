//! Device settings (`ClientSettingsSchema`, contracts/src/settings.ts:353) behind the Settings
//! route's General tab, and the route's navigation and search model.
//!
//! The web persists these through `DesktopClientSettings.ts` as `client-settings.json`; this
//! store keeps that file name and its camelCase keys, so the two stay readable by each other.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FILE: &str = "client-settings.json";

macro_rules! choice {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => ($wire:literal, $label:literal)),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn wire(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }

            pub fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label),+
                }
            }

            pub fn from_wire(value: &str) -> Option<Self> {
                match value {
                    $($wire => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

choice! {
    /// `ThreadNotificationMode`; labels from `threadNotifications.ts:8-13`.
    NotificationMode {
        Off => ("off", "Off"),
        Notifications => ("notifications", "Notifications only"),
        Sound => ("sound", "Sound only"),
        NotificationsAndSound => ("notifications-and-sound", "Notifications with sound"),
    }
}

impl NotificationMode {
    pub fn has_desktop_notifications(self) -> bool {
        matches!(self, Self::Notifications | Self::NotificationsAndSound)
    }

    pub fn has_notification_sound(self) -> bool {
        matches!(self, Self::Sound | Self::NotificationsAndSound)
    }
}

/// The optional links `SidebarNavigationSettings` offers. A link only applies to a client that
/// has the matching destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NavigationEntry {
    PullRequests,
    Issues,
    Usage,
}

impl NavigationEntry {
    pub const ALL: [Self; 3] = [Self::PullRequests, Self::Issues, Self::Usage];
    /// The optional links the native sidebar renders.
    pub const NATIVE: [Self; 3] = Self::ALL;

    pub fn wire(self) -> &'static str {
        match self {
            Self::PullRequests => "pullRequests",
            Self::Issues => "issues",
            Self::Usage => "usage",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PullRequests => "Pull requests",
            Self::Issues => "Issues",
            Self::Usage => "Usage",
        }
    }

    fn from_wire(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|entry| entry.wire() == value)
    }
}

/// Hidden optional sidebar links, in the same shape as the web's hidden-entry list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavigationEntries {
    hidden: [bool; 3],
}

impl NavigationEntries {
    fn slot(entry: NavigationEntry) -> usize {
        match entry {
            NavigationEntry::PullRequests => 0,
            NavigationEntry::Issues => 1,
            NavigationEntry::Usage => 2,
        }
    }

    pub fn is_hidden(self, entry: NavigationEntry) -> bool {
        self.hidden[Self::slot(entry)]
    }

    pub fn is_visible(self, entry: NavigationEntry) -> bool {
        !self.is_hidden(entry)
    }

    pub fn set_hidden(&mut self, entry: NavigationEntry, hidden: bool) {
        self.hidden[Self::slot(entry)] = hidden;
    }

    pub fn toggle(&mut self, entry: NavigationEntry) {
        let slot = Self::slot(entry);
        self.hidden[slot] = !self.hidden[slot];
    }

    pub fn visible_count(self, entries: &[NavigationEntry]) -> usize {
        entries
            .iter()
            .filter(|entry| self.is_visible(**entry))
            .count()
    }

    pub fn from_hidden<'a>(entries: impl IntoIterator<Item = &'a str>) -> Self {
        let mut result = Self::default();
        for entry in entries {
            if let Some(entry) = NavigationEntry::from_wire(entry) {
                result.set_hidden(entry, true);
            }
        }
        result
    }

    pub fn to_hidden(self) -> Vec<&'static str> {
        NavigationEntry::ALL
            .into_iter()
            .filter(|entry| self.is_hidden(*entry))
            .map(NavigationEntry::wire)
            .collect()
    }
}

/// `SidebarProjectGroupingMode`; the page shows it as an on/off switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupingMode {
    Repository,
    RepositoryPath,
    Separate,
}

impl GroupingMode {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Repository => "repository",
            Self::RepositoryPath => "repository_path",
            Self::Separate => "separate",
        }
    }

    /// `PROJECT_GROUPING_MODE_LABELS`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Repository => "Group by repository",
            Self::RepositoryPath => "Group by repository path",
            Self::Separate => "Keep separate",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "repository" => Some(Self::Repository),
            "repository_path" => Some(Self::RepositoryPath),
            "separate" => Some(Self::Separate),
            _ => None,
        }
    }
}

choice! {
    /// `SidebarProjectSortOrder`; labels from `SettingsPanels.tsx` `SIDEBAR_PROJECT_SORT_LABELS`.
    SortOrder {
        UpdatedAt => ("updated_at", "Last user message"),
        CreatedAt => ("created_at", "Created at"),
        Manual => ("manual", "Manual"),
    }
}

choice! {
    /// `ConfirmQuitMode`; labels from `SettingsPanels.tsx` `CONFIRM_QUIT_LABELS`.
    QuitMode {
        Direct => ("direct", "Direct"),
        Hold => ("hold", "Hold"),
        DoubleClick => ("double-click", "Double press"),
    }
}

choice! {
    /// `TimestampFormat`; labels from `SettingsPanels.tsx` `TIMESTAMP_FORMAT_LABELS`.
    TimeFormat {
        Locale => ("locale", "System default"),
        Hour12 => ("12-hour", "12-hour"),
        Hour24 => ("24-hour", "24-hour"),
    }
}

/// `SUPPORTED_LOCALES` (apps/web gt.config.json) with `NATIVE_LANGUAGE_NAMES`
/// (client-runtime locales.ts), in the web's order.
pub const LANGUAGES: [(&str, &str); 11] = [
    ("en", "English"),
    ("de", "Deutsch"),
    ("es", "Espa\u{f1}ol"),
    ("fr", "Fran\u{e7}ais"),
    ("ja", "\u{65e5}\u{672c}\u{8a9e}"),
    ("ko", "\u{d55c}\u{ad6d}\u{c5b4}"),
    ("pl", "Polski"),
    ("pt-BR", "Portugu\u{ea}s (Brasil)"),
    ("ru", "\u{420}\u{443}\u{441}\u{441}\u{43a}\u{438}\u{439}"),
    ("sv", "Svenska"),
    ("zh", "\u{4e2d}\u{6587}\u{ff08}\u{7b80}\u{4f53}\u{ff09}"),
];

/// `ClientSettings.language`, an open string. The web shows anything outside the supported
/// list as "System default"; `Other` does that here and is never written back, so the saved
/// value survives untouched until the user picks something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    /// Index into `LANGUAGES`.
    Locale(usize),
    System,
    Other,
}

impl Language {
    pub const DEFAULT: Self = Self::Locale(0);

    fn from_wire(value: &str) -> Self {
        if value == "system" {
            return Self::System;
        }
        LANGUAGES
            .iter()
            .position(|(code, _)| *code == value)
            .map_or(Self::Other, Self::Locale)
    }

    pub(crate) fn wire(self) -> Option<&'static str> {
        match self {
            Self::Locale(index) => Some(LANGUAGES[index].0),
            Self::System => Some("system"),
            Self::Other => None,
        }
    }

    /// Menu position: "System default" first, then each locale.
    pub fn menu_index(self) -> usize {
        match self {
            Self::Locale(index) => index + 1,
            Self::System | Self::Other => 0,
        }
    }

    pub fn from_menu_index(index: usize) -> Self {
        index
            .checked_sub(1)
            .filter(|i| *i < LANGUAGES.len())
            .map_or(Self::System, Self::Locale)
    }

    pub fn menu_labels() -> Vec<String> {
        std::iter::once(crate::localization::text("System default"))
            .chain(LANGUAGES.iter().map(|(_, name)| (*name).to_owned()))
            .collect()
    }
}

/// `SendShortcut`; written by hand because its labels depend on the platform modifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendShortcut {
    Enter,
    ModEnterMultiline,
    ModEnter,
}

choice! {
    /// `FollowUpBehavior`.
    FollowUp {
        Queue => ("queue", "Queue"),
        Steer => ("steer", "Steer"),
    }
}

choice! {
    /// `SideThreadOpenTarget` (settings.ts:340); labels from `SettingsPanels.tsx`.
    SideThreadOpenTarget {
        Panel => ("panel", "Side panel"),
        Main => ("main", "Main view"),
    }
}

/// How a click, key, or menu named where a subagent, side chat, or linked thread opens.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideThreadOpenIntent {
    Primary,
    Alternate,
    Panel,
    Main,
}

/// `resolveSideThreadOpenTarget` (client-runtime/src/sideThread.ts): the preference names the
/// plain click's place, the modifier takes the other, and without a panel everything is main.
pub fn resolve_side_thread_open_target(
    preference: SideThreadOpenTarget,
    intent: SideThreadOpenIntent,
    panel_available: bool,
) -> SideThreadOpenTarget {
    if !panel_available {
        return SideThreadOpenTarget::Main;
    }
    match intent {
        SideThreadOpenIntent::Primary => preference,
        SideThreadOpenIntent::Alternate => match preference {
            SideThreadOpenTarget::Panel => SideThreadOpenTarget::Main,
            SideThreadOpenTarget::Main => SideThreadOpenTarget::Panel,
        },
        SideThreadOpenIntent::Panel => SideThreadOpenTarget::Panel,
        SideThreadOpenIntent::Main => SideThreadOpenTarget::Main,
    }
}

choice! {
    /// `ToolCallVisibility` (settings.ts:352); labels from `TOOL_CALL_VISIBILITY_LABELS`.
    ToolCalls {
        ShowAll => ("showAll", "Show all"),
        HideSuccessful => ("hideSuccessful", "Hide successful"),
        HideAll => ("hideAll", "Hide all"),
        Zen => ("zen", "Zen"),
    }
}

choice! {
    /// `ScreenReaderAnnouncements` (settings.ts:356); labels from `SCREEN_READER_ANNOUNCEMENTS_LABELS`.
    ScreenReaderAnnouncements {
        Status => ("status", "Status only"),
        Messages => ("messages", "Status and messages"),
        Everything => ("everything", "Everything"),
    }
}

/// The platform's primary modifier as the Chat tab prints it.
pub fn mod_label(mac: bool) -> &'static str {
    if mac { "\u{2318}" } else { "Ctrl" }
}

impl SendShortcut {
    pub const ALL: &'static [Self] = &[Self::Enter, Self::ModEnterMultiline, Self::ModEnter];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Enter => "enter",
            Self::ModEnterMultiline => "mod-enter-multiline",
            Self::ModEnter => "mod-enter",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|mode| mode.wire() == value)
    }

    pub fn menu_label(self, mac: bool) -> &'static str {
        match (self, mac) {
            (Self::Enter, _) => "Enter",
            (Self::ModEnterMultiline, true) => "\u{2318} + Enter for multiline prompts",
            (Self::ModEnterMultiline, false) => "Ctrl + Enter for multiline prompts",
            (Self::ModEnter, true) => "\u{2318} + Enter always",
            (Self::ModEnter, false) => "Ctrl + Enter always",
        }
    }
}

/// The Follow-up behavior row's description (`SettingsPanels.tsx` Follow-ups section).
pub fn follow_up_description(send: SendShortcut, mac: bool) -> String {
    let m = mod_label(mac);
    let key = match send {
        SendShortcut::Enter => "8c117d69555d4a8d",
        SendShortcut::ModEnterMultiline => "1f17a69cfdc736ab",
        SendShortcut::ModEnter => "c799dfbe897ec20c",
    };
    if let Some(description) = crate::localization::format(key, &[("modifier", m)]) {
        return description;
    }
    let opposite = if send == SendShortcut::ModEnterMultiline {
        format!(
            "Press {m} + Enter for single-line prompts or {m} + Shift + Enter for multiline prompts to do the opposite for one message."
        )
    } else {
        let shift = if send == SendShortcut::ModEnter {
            " + Shift"
        } else {
            ""
        };
        format!("Press {m}{shift} + Enter to do the opposite for one message.")
    };
    format!("Queue follow-ups while the agent runs or steer the current run. {opposite}")
}

/// The General and Chat tabs' slice of the client settings, with `DEFAULT_CLIENT_SETTINGS` defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceSettings {
    pub notification_mode: NotificationMode,
    pub in_app_notifications: bool,
    pub navigation_entries: NavigationEntries,
    pub project_grouping: GroupingMode,
    pub project_order: SortOrder,
    pub working_shelf: bool,
    pub confirm_unpin: bool,
    pub confirm_archive: bool,
    pub confirm_delete: bool,
    pub confirm_terminal_close: bool,
    pub confirm_quit: QuitMode,
    pub language: Language,
    pub time_format: TimeFormat,
    pub composer_rich_text: bool,
    pub send_shortcut: SendShortcut,
    pub follow_up: FollowUp,
    pub side_thread_open_target: SideThreadOpenTarget,
    pub skills_in_slash_menu: bool,
    pub tool_calls: ToolCalls,
    pub screen_reader_announcements: ScreenReaderAnnouncements,
    pub screen_reader_window_title: bool,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            notification_mode: NotificationMode::Off,
            in_app_notifications: false,
            navigation_entries: NavigationEntries::default(),
            project_grouping: GroupingMode::Repository,
            project_order: SortOrder::UpdatedAt,
            working_shelf: true,
            confirm_unpin: false,
            confirm_archive: false,
            confirm_delete: true,
            confirm_terminal_close: true,
            confirm_quit: QuitMode::Hold,
            language: Language::DEFAULT,
            time_format: TimeFormat::Locale,
            composer_rich_text: true,
            send_shortcut: SendShortcut::Enter,
            follow_up: FollowUp::Steer,
            side_thread_open_target: SideThreadOpenTarget::Panel,
            skills_in_slash_menu: true,
            tool_calls: ToolCalls::ShowAll,
            screen_reader_announcements: ScreenReaderAnnouncements::Status,
            screen_reader_window_title: false,
        }
    }
}

/// The document is bare or wrapped as `{"settings": {...}}` (`decodeClientSettingsJson`).
pub(crate) fn fields(value: &Value) -> Option<&Map<String, Value>> {
    let object = value.as_object()?;
    match object.get("settings") {
        Some(Value::Object(inner)) => Some(inner),
        _ => Some(object),
    }
}

fn device_settings_json(
    existing: Option<&str>,
    entries: impl IntoIterator<Item = (&'static str, Value)>,
) -> String {
    let mut document = existing
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let target = match document.get_mut("settings") {
        Some(inner) if inner.is_object() => inner,
        _ => &mut document,
    };
    if let Some(map) = target.as_object_mut() {
        for (key, value) in entries {
            map.insert(key.to_owned(), value);
        }
    }
    document.to_string()
}

pub(crate) fn update_device_key(existing: Option<&str>, key: &'static str, value: Value) -> String {
    device_settings_json(existing, [(key, value)])
}

impl DeviceSettings {
    /// A missing or invalid key falls back to its default; anything but an object is rejected.
    pub fn parse(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let map = fields(&value)?;
        let defaults = Self::default();
        let flag =
            |key: &str, fallback: bool| map.get(key).and_then(Value::as_bool).unwrap_or(fallback);
        let choice = |key: &str| map.get(key).and_then(Value::as_str);
        Some(Self {
            notification_mode: choice("notificationMode")
                .and_then(NotificationMode::from_wire)
                .unwrap_or(defaults.notification_mode),
            in_app_notifications: flag("inAppNotificationsEnabled", defaults.in_app_notifications),
            navigation_entries: map
                .get("hiddenNavigationEntries")
                .and_then(Value::as_array)
                .map(|entries| {
                    NavigationEntries::from_hidden(entries.iter().filter_map(Value::as_str))
                })
                .unwrap_or(defaults.navigation_entries),
            project_grouping: choice("sidebarProjectGroupingMode")
                .and_then(GroupingMode::from_wire)
                .unwrap_or(defaults.project_grouping),
            project_order: choice("sidebarProjectSortOrder")
                .and_then(SortOrder::from_wire)
                .unwrap_or(defaults.project_order),
            working_shelf: flag("sidebarWorkingShelfEnabled", defaults.working_shelf),
            confirm_unpin: flag("confirmThreadUnpin", defaults.confirm_unpin),
            confirm_archive: flag("confirmThreadArchive", defaults.confirm_archive),
            confirm_delete: flag("confirmThreadDelete", defaults.confirm_delete),
            confirm_terminal_close: flag("confirmTerminalClose", defaults.confirm_terminal_close),
            // A legacy boolean decodes `true` to hold and `false` to direct.
            confirm_quit: match map.get("confirmQuit") {
                Some(Value::Bool(true)) => QuitMode::Hold,
                Some(Value::Bool(false)) => QuitMode::Direct,
                Some(Value::String(mode)) => {
                    QuitMode::from_wire(mode).unwrap_or(defaults.confirm_quit)
                }
                _ => defaults.confirm_quit,
            },
            language: choice("language").map_or(defaults.language, Language::from_wire),
            time_format: choice("timestampFormat")
                .and_then(TimeFormat::from_wire)
                .unwrap_or(defaults.time_format),
            composer_rich_text: flag("composerRichTextEnabled", defaults.composer_rich_text),
            send_shortcut: choice("sendShortcut")
                .and_then(SendShortcut::from_wire)
                .unwrap_or(defaults.send_shortcut),
            follow_up: choice("followUpBehavior")
                .and_then(FollowUp::from_wire)
                .unwrap_or(defaults.follow_up),
            side_thread_open_target: choice("sideThreadOpenTarget")
                .and_then(SideThreadOpenTarget::from_wire)
                .unwrap_or(defaults.side_thread_open_target),
            skills_in_slash_menu: flag("showSkillsInSlashMenu", defaults.skills_in_slash_menu),
            tool_calls: choice("toolCallVisibility")
                .and_then(ToolCalls::from_wire)
                .unwrap_or(defaults.tool_calls),
            screen_reader_announcements: choice("screenReaderAnnouncements")
                .and_then(ScreenReaderAnnouncements::from_wire)
                .unwrap_or(defaults.screen_reader_announcements),
            screen_reader_window_title: flag(
                "screenReaderWindowTitle",
                defaults.screen_reader_window_title,
            ),
        })
    }

    pub fn entries(self) -> Vec<(&'static str, Value)> {
        let mut entries = vec![
            ("notificationMode", json!(self.notification_mode.wire())),
            (
                "inAppNotificationsEnabled",
                json!(self.in_app_notifications),
            ),
            (
                "hiddenNavigationEntries",
                json!(self.navigation_entries.to_hidden()),
            ),
            (
                "sidebarProjectGroupingMode",
                json!(self.project_grouping.wire()),
            ),
            ("sidebarProjectSortOrder", json!(self.project_order.wire())),
            ("sidebarWorkingShelfEnabled", json!(self.working_shelf)),
            ("confirmThreadUnpin", json!(self.confirm_unpin)),
            ("confirmThreadArchive", json!(self.confirm_archive)),
            ("confirmThreadDelete", json!(self.confirm_delete)),
            ("confirmTerminalClose", json!(self.confirm_terminal_close)),
            ("confirmQuit", json!(self.confirm_quit.wire())),
            ("timestampFormat", json!(self.time_format.wire())),
            ("composerRichTextEnabled", json!(self.composer_rich_text)),
            ("sendShortcut", json!(self.send_shortcut.wire())),
            ("followUpBehavior", json!(self.follow_up.wire())),
            (
                "sideThreadOpenTarget",
                json!(self.side_thread_open_target.wire()),
            ),
            ("showSkillsInSlashMenu", json!(self.skills_in_slash_menu)),
            ("toolCallVisibility", json!(self.tool_calls.wire())),
            (
                "screenReaderAnnouncements",
                json!(self.screen_reader_announcements.wire()),
            ),
            (
                "screenReaderWindowTitle",
                json!(self.screen_reader_window_title),
            ),
        ];
        if let Some(language) = self.language.wire() {
            entries.push(("language", json!(language)));
        }
        entries
    }

    /// Writes these keys into `existing`, keeping every key this tab does not own.
    pub fn to_json(self, existing: Option<&str>) -> String {
        device_settings_json(existing, self.entries())
    }

    /// `sidebarProjectGroupingOverrides`: the grouping rule of single checkouts, by physical key.
    pub fn parse_grouping_overrides(text: &str) -> BTreeMap<String, GroupingMode> {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return BTreeMap::new();
        };
        fields(&value)
            .and_then(|map| map.get("sidebarProjectGroupingOverrides")?.as_object())
            .map(|overrides| {
                overrides
                    .iter()
                    .filter_map(|(key, mode)| {
                        let key = key.trim();
                        (!key.is_empty())
                            .then(|| {
                                Some((key.to_owned(), GroupingMode::from_wire(mode.as_str()?)?))
                            })
                            .flatten()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `withProjectGroupingOverride`: `None` is "inherit". Every other key stays as it was.
    pub fn with_grouping_override(
        existing: Option<&str>,
        key: &str,
        mode: Option<GroupingMode>,
    ) -> String {
        let mut document = existing
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let target = match document.get_mut("settings") {
            Some(inner) if inner.is_object() => inner,
            _ => &mut document,
        };
        if let Some(map) = target.as_object_mut() {
            let overrides = map
                .entry("sidebarProjectGroupingOverrides")
                .or_insert_with(|| json!({}));
            if !overrides.is_object() {
                *overrides = json!({});
            }
            if let Some(overrides) = overrides.as_object_mut() {
                match mode {
                    Some(mode) => overrides.insert(key.to_owned(), json!(mode.wire())),
                    None => overrides.remove(key),
                };
            }
        }
        document.to_string()
    }

    pub fn grouping_overrides() -> BTreeMap<String, GroupingMode> {
        Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| Self::parse_grouping_overrides(&text))
            .unwrap_or_default()
    }

    pub fn save_grouping_override(key: &str, mode: Option<GroupingMode>) {
        if let Some(path) = Self::path() {
            let existing = std::fs::read_to_string(&path).ok();
            let _ = std::fs::write(
                path,
                Self::with_grouping_override(existing.as_deref(), key, mode),
            );
        }
    }

    pub fn path() -> Option<PathBuf> {
        let home = std::env::var(crate::config::ENV_HOME).ok()?;
        (!home.trim().is_empty()).then(|| Path::new(&home).join(FILE))
    }

    pub fn last_editor() -> Option<String> {
        let text = std::fs::read_to_string(Self::path()?).ok()?;
        let document: Value = serde_json::from_str(&text).ok()?;
        fields(&document)?
            .get("lastEditor")?
            .as_str()
            .map(str::to_owned)
    }

    pub fn remember_editor(editor: &str) {
        if let Some(path) = Self::path() {
            let existing = std::fs::read_to_string(&path).ok();
            let _ = std::fs::write(
                path,
                device_settings_json(existing.as_deref(), [("lastEditor", json!(editor))]),
            );
        }
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    pub fn save(self) {
        if let Some(path) = Self::path() {
            let existing = std::fs::read_to_string(&path).ok();
            let _ = std::fs::write(path, self.to_json(existing.as_deref()));
        }
    }

    /// `useSettingsRestore`'s labels, in its order, for the values that differ from the defaults.
    pub fn changed_labels(self) -> Vec<&'static str> {
        let d = Self::default();
        [
            (
                self.navigation_entries != d.navigation_entries,
                "Navigation entries",
            ),
            (self.language != d.language, "Language"),
            (self.time_format != d.time_format, "Time format"),
            (
                self.notification_mode != d.notification_mode,
                "Thread notifications",
            ),
            (
                self.in_app_notifications != d.in_app_notifications,
                "In-app notifications",
            ),
            (
                self.project_grouping != d.project_grouping,
                "Project Grouping",
            ),
            (self.project_order != d.project_order, "Project order"),
            (self.working_shelf != d.working_shelf, "Working section"),
            (
                self.skills_in_slash_menu != d.skills_in_slash_menu,
                "Show skills in slash menu",
            ),
            (
                self.composer_rich_text != d.composer_rich_text,
                "Rich text composer",
            ),
            (self.send_shortcut != d.send_shortcut, "Send shortcut"),
            (self.follow_up != d.follow_up, "Follow-up behavior"),
            (
                self.side_thread_open_target != d.side_thread_open_target,
                "Open subagents and side chats in",
            ),
            (self.tool_calls != d.tool_calls, "Tool calls in chat"),
            (
                self.screen_reader_announcements != d.screen_reader_announcements,
                "Screen reader announcements",
            ),
            (
                self.screen_reader_window_title != d.screen_reader_window_title,
                "Screen reader window title",
            ),
            (self.confirm_unpin != d.confirm_unpin, "Unpin confirmation"),
            (
                self.confirm_archive != d.confirm_archive,
                "Archive confirmation",
            ),
            (
                self.confirm_terminal_close != d.confirm_terminal_close,
                "Terminal close confirmation",
            ),
            (
                self.confirm_delete != d.confirm_delete,
                "Delete confirmation",
            ),
            (self.confirm_quit != d.confirm_quit, "Quit shortcut"),
        ]
        .into_iter()
        .filter_map(|(changed, label)| changed.then_some(label))
        .collect()
    }
}

/// The grouping switch is on for any mode but `separate`; turning it on again restores the last
/// enabled mode (`SettingsPanels.logic.ts:21-50`).
pub fn toggle_grouping(current: GroupingMode, last_enabled: GroupingMode) -> GroupingMode {
    if current == GroupingMode::Separate {
        match last_enabled {
            GroupingMode::RepositoryPath => GroupingMode::RepositoryPath,
            _ => GroupingMode::Repository,
        }
    } else {
        GroupingMode::Separate
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Appearance,
    Chat,
    Diffs,
    Keybindings,
    Voice,
    SnapShot,
    Providers,
    Tools,
    Threads,
    Browser,
    Devices,
    ScheduledTasks,
    Projects,
    SourceControl,
    Worktrees,
    Sandboxes,
    Connections,
    Access,
    Secrets,
    Maintenance,
    /// The environment diagnostics subpage, reached from Maintenance.
    Diagnostics,
    Labs,
    About,
    Archived,
}

impl Section {
    /// `SETTINGS_SECTION_LABELS` (settingsSearch.ts).
    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Chat => "Chat",
            Self::Diffs => "Diffs & pull requests",
            Self::Keybindings => "Keybindings",
            Self::Voice => "Voice",
            Self::SnapShot => "SnapShots",
            Self::Providers => "Providers",
            Self::Tools => "Tools",
            Self::Threads => "Threads",
            Self::Browser => "Browser",
            Self::Devices => "Devices",
            Self::ScheduledTasks => "Scheduled tasks",
            Self::Projects => "Projects",
            Self::SourceControl => "Source control",
            Self::Worktrees => "Worktrees",
            Self::Sandboxes => "Sandboxes",
            Self::Connections => "Environments",
            Self::Access => "Sharing & access",
            Self::Secrets => "Secrets",
            Self::Maintenance => "Maintenance",
            Self::Diagnostics => "Diagnostics",
            Self::Labs => "Labs",
            Self::About => "About",
            Self::Archived => "Archive",
        }
    }
}

pub struct NavGroup {
    pub heading: Option<&'static str>,
    pub sections: &'static [Section],
}

/// `SETTINGS_NAV_GROUPS` (settingsSearch.ts:116-153), with `isSecretsFeatureEnabled` on.
pub const NAV_GROUPS: &[NavGroup] = &[
    NavGroup {
        heading: None,
        sections: &[
            Section::General,
            Section::Appearance,
            Section::Chat,
            Section::Diffs,
            Section::Keybindings,
            Section::Voice,
            Section::SnapShot,
        ],
    },
    NavGroup {
        heading: Some("Agents"),
        sections: &[
            Section::Providers,
            Section::Tools,
            Section::Threads,
            Section::Browser,
            Section::Devices,
            Section::ScheduledTasks,
        ],
    },
    NavGroup {
        heading: Some("Code"),
        sections: &[
            Section::Projects,
            Section::SourceControl,
            Section::Worktrees,
        ],
    },
    NavGroup {
        heading: Some("Connections"),
        sections: &[
            Section::Connections,
            Section::Sandboxes,
            Section::Access,
            Section::Secrets,
        ],
    },
    NavGroup {
        heading: None,
        sections: &[
            Section::Maintenance,
            Section::Labs,
            Section::About,
            Section::Archived,
        ],
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchItem {
    pub id: &'static str,
    pub title: &'static str,
    pub section: Section,
    pub terms: &'static str,
    /// Shown only in the desktop app (`desktopOnly`).
    pub desktop_only: bool,
}

impl SearchItem {
    pub fn localized_title(&self) -> String {
        let (key, host) = match self.id {
            "source-control-host-github" => ("b9ffed6cd6a28aed", "GitHub"),
            "source-control-host-gitcafe" => ("867dca6444e71536", "GitCafe"),
            "source-control-host-bitbucket" => ("867dca6444e71536", "Bitbucket"),
            _ => return crate::localization::settings_text(self.title),
        };
        crate::localization::format(key, &[("label", host)])
            .unwrap_or_else(|| self.title.to_owned())
    }
}

const fn item(
    id: &'static str,
    title: &'static str,
    terms: &'static str,
    desktop_only: bool,
) -> SearchItem {
    SearchItem {
        id,
        title,
        section: Section::General,
        terms,
        desktop_only,
    }
}

const fn chat_item(id: &'static str, title: &'static str, terms: &'static str) -> SearchItem {
    SearchItem {
        section: Section::Chat,
        ..item(id, title, terms, false)
    }
}

/// The Chat tab's `searchableSetting` entries (`settingsSearch.ts:580-602`).
pub const CHAT_ITEMS: &[SearchItem] = &[
    chat_item(
        "skills-in-slash-menu",
        "Show skills in slash menu",
        "command menu dollar $ slash /",
    ),
    chat_item(
        "composer-rich-text",
        "Rich text composer",
        "composer rich text tiptap bold italic markdown styled wysiwyg",
    ),
    chat_item(
        "send-shortcut",
        "Send shortcut",
        "enter return command ctrl multiline prompt new line composer",
    ),
    chat_item(
        "follow-up-behavior",
        "Follow-up behavior",
        "queue steer running turn send default behavior composer",
    ),
    chat_item(
        "side-thread-open-target",
        "Open subagents and side chats in",
        "subagent side chat linked thread click right panel side panel main view command ctrl middle click",
    ),
    chat_item(
        "tool-call-visibility",
        "Tool calls in chat",
        "hide tool calls commands edits searches work log activity quiet chat zen final answers only",
    ),
    chat_item(
        "screen-reader-announcements",
        "Screen reader announcements",
        "accessibility a11y screen reader nvda jaws voiceover orca narrator speech announce read aloud messages activity steps",
    ),
    chat_item(
        "screen-reader-window-title",
        "Screen reader window title",
        "accessibility a11y screen reader nvda jaws voiceover orca narrator window title tab title alt tab taskbar thread status order working approval",
    ),
];

/// The General tab's `searchableSetting` entries, in the web's order.
pub const GENERAL_ITEMS: &[SearchItem] = &[
    item(
        "project-grouping",
        "Project grouping",
        "combine matching repositories environments sidebar",
        false,
    ),
    item(
        "navigation-entries",
        "Navigation entries",
        "hide show sidebar tabs pull requests issues usage",
        false,
    ),
    item(
        "project-order",
        "Project order",
        "sort projects sidebar manual created recent",
        false,
    ),
    item(
        "working-shelf",
        "Working section",
        "hide fold running monitoring threads inbox sidebar shelf",
        false,
    ),
    item(
        "thread-notifications",
        "Thread notifications",
        "notification sound alert completion input approval desktop",
        false,
    ),
    item(
        "in-app-notifications",
        "In-app notifications",
        "notification toast popup completion input approval failure",
        false,
    ),
    item(
        "language",
        "Language",
        "locale translation english deutsch german polish polski język swedish svenska språk espa\u{f1}ol spanish fran\u{e7}ais french portugu\u{ea}s portuguese brasil brazilian chinese \u{4e2d}\u{6587} japanese \u{65e5}\u{672c}\u{8a9e} korean \u{d55c}\u{ad6d}\u{c5b4} russian \u{440}\u{443}\u{441}\u{441}\u{43a}\u{438}\u{439} sprache idioma langue \u{8bed}\u{8a00} \u{8a00}\u{8a9e} \u{c5b8}\u{c5b4} \u{44f}\u{437}\u{44b}\u{43a}",
        false,
    ),
    item(
        "time-format",
        "Time format",
        "timestamp clock locale system browser os 12 hour 24 hour",
        false,
    ),
    item(
        "unpin-confirmation",
        "Unpin confirmation",
        "ask before thread pinned section",
        false,
    ),
    item(
        "archive-confirmation",
        "Archive confirmation",
        "ask before thread second click inline action",
        false,
    ),
    item(
        "delete-confirmation",
        "Delete confirmation",
        "ask before thread chat history",
        false,
    ),
    item(
        "terminal-close-confirmation",
        "Terminal close confirmation",
        "ask before delete stop process shell console history",
        false,
    ),
    item(
        "quit-confirmation",
        "Quit shortcut",
        "confirmation desktop app exit direct hold double click press twice",
        true,
    ),
];

/// `normalizeSearchText`: NFKD, marks stripped, lowercased, whitespace collapsed.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars().flat_map(decompose) {
        if is_combining(ch) {
            continue;
        }
        out.extend(ch.to_lowercase());
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Latin letters with a common accent, without pulling in a Unicode normalization crate.
fn decompose(ch: char) -> impl Iterator<Item = char> {
    let base = match ch {
        'à'..='å' => 'a',
        'À'..='Å' => 'A',
        'ç' => 'c',
        'Ç' => 'C',
        'è'..='ë' => 'e',
        'È'..='Ë' => 'E',
        'ì'..='ï' => 'i',
        'Ì'..='Ï' => 'I',
        'ñ' => 'n',
        'Ñ' => 'N',
        'ò'..='ö' => 'o',
        'Ò'..='Ö' => 'O',
        'ù'..='ü' => 'u',
        'Ù'..='Ü' => 'U',
        'ý' | 'ÿ' => 'y',
        'ą' | 'Ą' => 'a',
        'ć' | 'Ć' => 'c',
        'ę' | 'Ę' => 'e',
        'ł' | 'Ł' => 'l',
        'ń' | 'Ń' => 'n',
        'ś' | 'Ś' => 's',
        'ź' | 'ż' | 'Ź' | 'Ż' => 'z',
        other => other,
    };
    std::iter::once(base)
}

fn is_combining(ch: char) -> bool {
    matches!(ch, '\u{0300}'..='\u{036f}')
}

/// Every searchable setting of the tabs that have a panel, in the web's order
/// (`settingsSearch.ts`): General, Labs, Diffs, Chat, then Devices.
pub fn searchable() -> &'static [SearchItem] {
    static ITEMS: std::sync::OnceLock<Vec<SearchItem>> = std::sync::OnceLock::new();
    ITEMS.get_or_init(|| {
        GENERAL_ITEMS
            .iter()
            .chain(crate::settings_labs::LABS_ITEMS)
            .chain(crate::settings_diffs::DIFFS_ITEMS)
            .chain(crate::settings_appearance::APPEARANCE_ITEMS)
            .chain(crate::settings_typography::TYPOGRAPHY_ITEMS)
            .chain(CHAT_ITEMS)
            .chain(crate::settings_devices::DEVICE_ITEMS)
            .chain(crate::settings_source_control::SOURCE_CONTROL_ITEMS)
            .chain(crate::settings_threads::THREADS_ITEMS)
            .chain(crate::settings_worktrees::WORKTREES_ITEMS)
            .chain(crate::settings_sandboxes::ITEMS)
            .chain(crate::settings_access::ACCESS_ITEMS)
            .chain(crate::settings_voice::VOICE_ITEMS)
            .chain(crate::settings_browser::BROWSER_ITEMS)
            .chain(crate::settings_snapshot::SNAPSHOT_ITEMS)
            .chain(crate::settings_archive::ITEMS)
            .chain(crate::settings_maintenance::MAINTENANCE_ITEMS)
            .chain(crate::settings_tools::TOOLS_ITEMS)
            .copied()
            .collect()
    })
}

/// `searchSettings`: every token must appear in the title, the section label or the terms;
/// ranked title-exact, title-prefix, title-substring, all-tokens-in-title, phrase anywhere.
pub fn search<'a>(
    query: &str,
    items: impl IntoIterator<Item = &'a SearchItem>,
) -> Vec<&'a SearchItem> {
    let query = normalize(query);
    if query.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = query.split(' ').collect();
    let mut hits: Vec<(u8, usize, &SearchItem)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let title = normalize(&item.localized_title());
            let source = normalize(item.title);
            let fields = [
                title.as_str(),
                source.as_str(),
                &normalize(&crate::localization::settings_text(item.section.label())),
                &normalize(&crate::localization::settings_text(item.terms)),
                &normalize(item.section.label()),
                &normalize(item.terms),
            ];
            if !tokens
                .iter()
                .all(|token| fields.iter().any(|field| field.contains(token)))
            {
                return None;
            }
            let rank = if title == query || source == query {
                5
            } else if title.starts_with(&query) || source.starts_with(&query) {
                4
            } else if title.contains(&query) || source.contains(&query) {
                3
            } else if tokens
                .iter()
                .all(|token| title.contains(token) || source.contains(token))
            {
                2
            } else if fields.iter().any(|field| field.contains(&query)) {
                1
            } else {
                0
            };
            Some((rank, index, item))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, _, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_contract() {
        let d = DeviceSettings::default();
        assert_eq!(d.notification_mode, NotificationMode::Off);
        assert!(!d.in_app_notifications);
        assert_eq!(
            d.navigation_entries.visible_count(&NavigationEntry::ALL),
            NavigationEntry::ALL.len()
        );
        assert_eq!(d.project_grouping, GroupingMode::Repository);
        assert_eq!(d.project_order, SortOrder::UpdatedAt);
        assert!(d.working_shelf);
        assert!(!d.confirm_unpin && !d.confirm_archive && d.confirm_delete);
        assert_eq!(d.confirm_quit, QuitMode::Hold);
        assert_eq!(d.time_format, TimeFormat::Locale);
        assert_eq!(d.language, Language::Locale(0));
        assert_eq!(d.side_thread_open_target, SideThreadOpenTarget::Panel);
        assert_eq!(d.tool_calls, ToolCalls::ShowAll);
        assert_eq!(
            d.screen_reader_announcements,
            ScreenReaderAnnouncements::Status
        );
        assert!(!d.screen_reader_window_title);
        assert!(d.changed_labels().is_empty());
    }

    #[test]
    fn round_trips_every_field() {
        let changed = DeviceSettings {
            notification_mode: NotificationMode::NotificationsAndSound,
            in_app_notifications: true,
            navigation_entries: NavigationEntries::from_hidden(["issues"]),
            project_grouping: GroupingMode::Separate,
            project_order: SortOrder::Manual,
            working_shelf: false,
            confirm_unpin: true,
            confirm_archive: true,
            confirm_delete: false,
            confirm_terminal_close: false,
            confirm_quit: QuitMode::DoubleClick,
            language: Language::Locale(6),
            time_format: TimeFormat::Hour24,
            composer_rich_text: false,
            send_shortcut: SendShortcut::ModEnter,
            follow_up: FollowUp::Queue,
            side_thread_open_target: SideThreadOpenTarget::Main,
            skills_in_slash_menu: false,
            tool_calls: ToolCalls::Zen,
            screen_reader_announcements: ScreenReaderAnnouncements::Everything,
            screen_reader_window_title: true,
        };
        assert_eq!(DeviceSettings::parse(&changed.to_json(None)), Some(changed));
    }

    #[test]
    fn hidden_navigation_entries_keep_other_client_settings_and_defaults() {
        let existing = r#"{
            "settings": {
                "theme": "dark",
                "notificationMode": "sound",
                "hiddenNavigationEntries": ["issues", "unknown", "issues"]
            },
            "version": 1
        }"#;
        let mut settings = DeviceSettings::parse(existing).unwrap();
        assert_eq!(settings.notification_mode, NotificationMode::Sound);
        assert!(
            settings
                .navigation_entries
                .is_hidden(NavigationEntry::Issues)
        );
        assert_eq!(
            settings
                .navigation_entries
                .visible_count(&NavigationEntry::NATIVE),
            2
        );

        settings
            .navigation_entries
            .set_hidden(NavigationEntry::PullRequests, true);
        let saved: Value = serde_json::from_str(&settings.to_json(Some(existing))).unwrap();
        assert_eq!(saved["settings"]["theme"], "dark");
        assert_eq!(saved["settings"]["notificationMode"], "sound");
        assert_eq!(
            saved["settings"]["hiddenNavigationEntries"],
            json!(["pullRequests", "issues"])
        );
        assert_eq!(saved["version"], 1);

        let defaults = DeviceSettings::parse(r#"{"settings":{"theme":"dark"}}"#).unwrap();
        assert_eq!(
            defaults.navigation_entries,
            NavigationEntries::default(),
            "an existing file without the key must show every entry"
        );
    }

    #[test]
    fn the_native_navigation_offers_every_destination_the_web_has() {
        assert_eq!(NavigationEntry::NATIVE, NavigationEntry::ALL);
        assert_eq!(NavigationEntry::Issues.wire(), "issues");
        assert_eq!(NavigationEntry::Issues.label(), "Issues");
    }

    #[test]
    fn editor_preference_and_other_client_settings_survive_each_others_writes() {
        let updated = device_settings_json(
            Some(r#"{"settings":{"confirmThreadArchive":true},"version":1}"#),
            [("lastEditor", json!("zed"))],
        );
        let mut settings = DeviceSettings::parse(&updated).unwrap();
        assert!(settings.confirm_archive);
        settings.confirm_archive = false;

        let saved: Value = serde_json::from_str(&settings.to_json(Some(&updated))).unwrap();
        assert_eq!(saved["settings"]["lastEditor"], "zed");
        assert_eq!(saved["settings"]["confirmThreadArchive"], false);
        assert_eq!(saved["version"], 1);
    }

    #[test]
    fn language_is_an_open_string_that_survives_when_unknown() {
        let read = |text: &str| DeviceSettings::parse(text).unwrap().language;
        assert_eq!(read("{}"), Language::Locale(0));
        for (index, (locale, _)) in LANGUAGES.iter().enumerate() {
            let saved = read(&format!(r#"{{"language":"{locale}"}}"#));
            assert_eq!(saved, Language::Locale(index));
            assert_eq!(saved.wire(), Some(*locale));
        }
        assert_eq!(read(r#"{"language":"system"}"#), Language::System);
        assert_eq!(read(r#"{"language":"tlh"}"#), Language::Other);
        let existing = r#"{"settings":{"language":"tlh"}}"#;
        let unchanged = DeviceSettings::parse(existing)
            .unwrap()
            .to_json(Some(existing));
        let value: Value = serde_json::from_str(&unchanged).unwrap();
        assert_eq!(value["settings"]["language"], "tlh");
        let system = DeviceSettings {
            language: Language::System,
            ..DeviceSettings::default()
        };
        let value: Value = serde_json::from_str(&system.to_json(Some(existing))).unwrap();
        assert_eq!(value["settings"]["language"], "system");
        assert_eq!(Language::from_menu_index(0), Language::System);
        assert_eq!(Language::from_menu_index(2), Language::Locale(1));
        assert_eq!(Language::menu_labels().len(), LANGUAGES.len() + 1);
    }

    #[test]
    fn missing_and_invalid_keys_take_defaults() {
        let parsed = DeviceSettings::parse(
            r#"{"notificationMode":"loud","confirmThreadDelete":false,"timestampFormat":"12-hour"}"#,
        )
        .unwrap();
        assert_eq!(parsed.notification_mode, NotificationMode::Off);
        assert!(!parsed.confirm_delete);
        assert_eq!(parsed.time_format, TimeFormat::Hour12);
        assert_eq!(DeviceSettings::parse("[]"), None);
        assert_eq!(DeviceSettings::parse("nope"), None);
    }

    #[test]
    fn reads_the_wrapped_document_and_the_legacy_quit_boolean() {
        let wrapped = DeviceSettings::parse(r#"{"settings":{"confirmQuit":false}}"#).unwrap();
        assert_eq!(wrapped.confirm_quit, QuitMode::Direct);
        let legacy = DeviceSettings::parse(r#"{"confirmQuit":true}"#).unwrap();
        assert_eq!(legacy.confirm_quit, QuitMode::Hold);
    }

    #[test]
    fn writing_keeps_keys_it_does_not_own() {
        let existing = r#"{"settings":{"theme":"dark","confirmThreadDelete":false}}"#;
        let written = DeviceSettings::default().to_json(Some(existing));
        let value: Value = serde_json::from_str(&written).unwrap();
        assert_eq!(value["settings"]["theme"], "dark");
        assert_eq!(value["settings"]["confirmThreadDelete"], true);
        assert_eq!(value["settings"]["toolCallVisibility"], "showAll");
        assert_eq!(value["settings"]["screenReaderAnnouncements"], "status");
        assert_eq!(value["settings"]["screenReaderWindowTitle"], false);
        let bare = DeviceSettings::default().to_json(Some(r#"{"theme":"dark"}"#));
        assert!(bare.contains("\"theme\":\"dark\""));
    }

    #[test]
    fn changed_labels_follow_the_restore_order_and_restore_clears_them() {
        let mut settings = DeviceSettings {
            confirm_quit: QuitMode::Direct,
            language: Language::System,
            time_format: TimeFormat::Hour12,
            working_shelf: false,
            ..DeviceSettings::default()
        };
        assert_eq!(
            settings.changed_labels(),
            [
                "Language",
                "Time format",
                "Working section",
                "Quit shortcut"
            ]
        );
        settings = DeviceSettings::default();
        assert!(settings.changed_labels().is_empty());
    }

    #[test]
    fn chat_labels_sit_between_working_section_and_unpin() {
        let settings = DeviceSettings {
            working_shelf: false,
            confirm_unpin: true,
            follow_up: FollowUp::Queue,
            send_shortcut: SendShortcut::ModEnter,
            composer_rich_text: false,
            skills_in_slash_menu: false,
            tool_calls: ToolCalls::HideAll,
            screen_reader_announcements: ScreenReaderAnnouncements::Messages,
            screen_reader_window_title: true,
            ..DeviceSettings::default()
        };
        assert_eq!(
            settings.changed_labels(),
            [
                "Working section",
                "Show skills in slash menu",
                "Rich text composer",
                "Send shortcut",
                "Follow-up behavior",
                "Tool calls in chat",
                "Screen reader announcements",
                "Screen reader window title",
                "Unpin confirmation"
            ]
        );
    }

    #[test]
    fn chat_keys_parse_and_fall_back() {
        let parsed = DeviceSettings::parse(
            r#"{"sendShortcut":"mod-enter-multiline","followUpBehavior":"nope","sideThreadOpenTarget":"main","composerRichTextEnabled":false}"#,
        )
        .unwrap();
        assert_eq!(parsed.send_shortcut, SendShortcut::ModEnterMultiline);
        assert_eq!(parsed.follow_up, FollowUp::Steer);
        assert_eq!(parsed.side_thread_open_target, SideThreadOpenTarget::Main);
        assert!(!parsed.composer_rich_text);
        assert!(parsed.skills_in_slash_menu);
        let parsed = DeviceSettings::parse(
            r#"{"toolCallVisibility":"hideSuccessful","screenReaderAnnouncements":"loud","screenReaderWindowTitle":"yes"}"#,
        )
        .unwrap();
        assert_eq!(parsed.tool_calls, ToolCalls::HideSuccessful);
        assert_eq!(
            parsed.screen_reader_announcements,
            ScreenReaderAnnouncements::Status
        );
        assert!(!parsed.screen_reader_window_title);
        assert_eq!(parsed.side_thread_open_target, SideThreadOpenTarget::Panel);
        let labels: Vec<_> = ToolCalls::ALL.iter().map(|v| v.label()).collect();
        assert_eq!(labels, ["Show all", "Hide successful", "Hide all", "Zen"]);
        let labels: Vec<_> = ScreenReaderAnnouncements::ALL
            .iter()
            .map(|v| v.label())
            .collect();
        assert_eq!(labels, ["Status only", "Status and messages", "Everything"]);
    }

    #[test]
    fn side_thread_open_target_follows_preference_intent_and_panel_availability() {
        use SideThreadOpenIntent as Intent;
        use SideThreadOpenTarget as Target;

        for preference in Target::ALL {
            assert_eq!(
                resolve_side_thread_open_target(*preference, Intent::Primary, true),
                *preference
            );
            assert_eq!(
                resolve_side_thread_open_target(*preference, Intent::Primary, false),
                Target::Main
            );
            assert_eq!(
                resolve_side_thread_open_target(*preference, Intent::Panel, true),
                Target::Panel
            );
            assert_eq!(
                resolve_side_thread_open_target(*preference, Intent::Main, true),
                Target::Main
            );
        }
        assert_eq!(
            resolve_side_thread_open_target(Target::Panel, Intent::Alternate, true),
            Target::Main
        );
        assert_eq!(
            resolve_side_thread_open_target(Target::Main, Intent::Alternate, true),
            Target::Panel
        );
        assert_eq!(
            resolve_side_thread_open_target(Target::Main, Intent::Alternate, false),
            Target::Main
        );
    }

    #[test]
    fn follow_up_description_names_the_opposite_shortcut() {
        let base = "Queue follow-ups while the agent runs or steer the current run. ";
        assert_eq!(
            follow_up_description(SendShortcut::Enter, false),
            format!("{base}Press Ctrl + Enter to do the opposite for one message.")
        );
        assert_eq!(
            follow_up_description(SendShortcut::ModEnter, true),
            format!("{base}Press \u{2318} + Shift + Enter to do the opposite for one message.")
        );
        assert_eq!(
            follow_up_description(SendShortcut::ModEnterMultiline, false),
            format!(
                "{base}Press Ctrl + Enter for single-line prompts or Ctrl + Shift + Enter for multiline prompts to do the opposite for one message."
            )
        );
        assert_eq!(
            SendShortcut::ModEnterMultiline.menu_label(true),
            "\u{2318} + Enter for multiline prompts"
        );
    }

    #[test]
    fn chat_items_are_searchable_alongside_general() {
        let ids: Vec<&str> = search("composer", GENERAL_ITEMS.iter().chain(CHAT_ITEMS))
            .iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(
            ids,
            ["composer-rich-text", "send-shortcut", "follow-up-behavior"]
        );
        assert_eq!(search("$", CHAT_ITEMS)[0].section, Section::Chat);
        let ids: Vec<&str> = search("subagent", CHAT_ITEMS)
            .iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids, ["side-thread-open-target"]);
    }

    #[test]
    fn grouping_toggle_remembers_the_last_enabled_mode() {
        use GroupingMode::*;
        assert_eq!(toggle_grouping(Repository, Repository), Separate);
        assert_eq!(toggle_grouping(RepositoryPath, Repository), Separate);
        assert_eq!(toggle_grouping(Separate, RepositoryPath), RepositoryPath);
        assert_eq!(toggle_grouping(Separate, Repository), Repository);
        assert_eq!(toggle_grouping(Separate, Separate), Repository);
    }

    #[test]
    fn nav_lists_every_section_once_in_the_web_order() {
        let all: Vec<Section> = NAV_GROUPS
            .iter()
            .flat_map(|group| group.sections.iter().copied())
            .collect();
        assert_eq!(all.len(), 24);
        assert_eq!(all[0], Section::General);
        assert_eq!(all[all.len() - 1], Section::Archived);
        let at = |section| all.iter().position(|s| *s == section);
        assert_eq!(at(Section::Voice), at(Section::Keybindings).map(|i| i + 1));
        assert_eq!(at(Section::SnapShot), at(Section::Voice).map(|i| i + 1));
        let mut unique = all.clone();
        unique.sort_by_key(|section| section.label());
        unique.dedup();
        assert_eq!(unique.len(), 24);
    }

    #[test]
    fn search_normalizes_ranks_and_requires_every_token() {
        assert!(search("", GENERAL_ITEMS).is_empty());
        assert!(search("zzz", GENERAL_ITEMS).is_empty());
        let ids = |query: &str| -> Vec<&str> {
            search(query, GENERAL_ITEMS).iter().map(|i| i.id).collect()
        };
        assert_eq!(ids("  TIME   Format ")[0], "time-format");
        assert_eq!(ids("project")[..2], ["project-grouping", "project-order"]);
        // "ask" matches only through terms, and keeps the original order.
        assert_eq!(
            ids("ask before"),
            [
                "unpin-confirmation",
                "archive-confirmation",
                "delete-confirmation",
                "terminal-close-confirmation"
            ]
        );
        assert_eq!(ids("sidebar manual"), ["project-order"]);
        assert_eq!(normalize("Café  Ñandú"), "cafe nandu");
        let _language = crate::localization::test_locale("ja");
        assert_eq!(ids("一般 言語"), ["language"]);
        assert_eq!(ids("時刻の形式")[0], "time-format");
        assert_eq!(ids("time format")[0], "time-format");
        assert_eq!(
            search("Bitbucket の認証情報", searchable())[0].id,
            "source-control-host-bitbucket"
        );
        let _language = crate::localization::test_locale("pl");
        assert_eq!(ids("Język")[0], "language");
        assert_eq!(ids("jezyk")[0], "language");
        assert!(ids("時刻の形式").is_empty());
    }

    #[test]
    fn grouping_overrides_round_trip_and_keep_other_keys() {
        let text = r#"{"settings":{"timestampFormat":"24-hour","sidebarProjectGroupingOverrides":{"env:/code/app":"separate","bad":"nope"}}}"#;
        let read = DeviceSettings::parse_grouping_overrides(text);
        assert_eq!(read.len(), 1);
        assert_eq!(read["env:/code/app"], GroupingMode::Separate);

        let written = DeviceSettings::with_grouping_override(
            Some(text),
            "env:/code/lib",
            Some(GroupingMode::RepositoryPath),
        );
        let after = DeviceSettings::parse_grouping_overrides(&written);
        assert_eq!(after["env:/code/lib"], GroupingMode::RepositoryPath);
        assert!(written.contains("\"timestampFormat\""));

        let cleared = DeviceSettings::with_grouping_override(Some(&written), "env:/code/lib", None);
        assert!(!DeviceSettings::parse_grouping_overrides(&cleared).contains_key("env:/code/lib"));
        let fresh =
            DeviceSettings::with_grouping_override(None, "k", Some(GroupingMode::Repository));
        assert_eq!(
            DeviceSettings::parse_grouping_overrides(&fresh)["k"],
            GroupingMode::Repository
        );
    }
}
