use super::controls::{disclosure_row, header_button, row_button};
use super::*;
use crate::icons::Icon;
use crate::thread_controls::{Change, Key, ProjectEdit, ProjectPage, Values};
use gpui::{Div, Stateful};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod about;
mod archive;
mod panels;
pub(super) mod read_aloud;
mod server;
mod threads;
mod worktrees;

pub(super) const PANEL: u32 = 0x1c1c1e;
pub(super) const TEXT: u32 = 0xf6f6f6;
pub(super) const MUTED: u32 = 0x99999f;

pub(super) const SHOW_USAGE_CONSUMED: &str = "Show usage consumed";
pub(super) const USAGE_CONSUMED_DESCRIPTION: &str =
    "Fill usage limit bars from 0% to 100% used instead of draining the remaining allowance.";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
    Account,
    Projects,
    Environments,
    Environment(Owner),
    Notifications,
    General,
    Language,
    Appearance,
    ThreadRows,
    Chat,
    Navigation,
    Keyboard,
    Voice,
    Providers,
    Threads,
    Scheduled,
    SourceControl,
    Worktrees,
    Maintenance,
    Labs,
    About,
    Diagnostics,
    ClientStorage,
    Archive,
}

impl Page {
    fn project_page(self) -> Option<ProjectPage> {
        match self {
            Self::Maintenance => Some(ProjectPage::Maintenance),
            Self::Worktrees => Some(ProjectPage::Worktrees),
            Self::SourceControl => Some(ProjectPage::SourceControl),
            Self::Threads => Some(ProjectPage::Threads),
            _ => None,
        }
    }
    fn search_terms(self) -> &'static [&'static str] {
        match self {
            Self::Account => &["sign in", "sign out", "login", "clerk", "connect"],
            Self::Environments => &[
                "servers",
                "connections",
                "pair",
                "add environment",
                "remote",
                "tailscale",
            ],
            Self::Notifications => &["push", "alerts", "live activity", "agent activity"],
            Self::Appearance => &[
                "show usage consumed",
                "usage limits",
                "usage bars",
                "bar direction",
                "used",
                "remaining",
                "quota",
                "percent",
                "theme",
                "dark mode",
                "light mode",
                "colors",
                "font size",
                "text size",
                "code",
                "diffs",
                "terminal",
                "word break",
                "math",
                "tool calls in chat",
                "hide tool calls",
                "commands edits searches",
                "work log",
                "zen",
                "final answers only",
            ],
            Self::ThreadRows => &[
                "thread list",
                "customize",
                "layout",
                "sidebar",
                "card",
                "branch",
                "worktree",
                "project name",
                "environment",
                "machine",
                "pull request",
                "issues",
                "provider",
                "agents",
                "subagents",
                "spacer",
                "hide",
                "row height",
            ],
            Self::Navigation => &["tabs", "tab order", "reorder", "hide tabs"],
            Self::Keyboard => &[
                "return key",
                "send message",
                "new line",
                "hardware keyboard",
            ],
            Self::Voice => &[
                "microphone",
                "dictation",
                "transcription",
                "transcribe on",
                "transcription model",
                "this device",
                "environment",
                "on-device",
                "audio input",
                "preferred microphone",
                "microphone order",
                "bluetooth",
                "read aloud",
                "text to speech",
                "speech provider",
            ],
            Self::Scheduled => &["automations", "schedule", "cron", "recurring", "webhook"],
            Self::Projects => &[
                "project",
                "overview",
                "checkouts",
                "delete project",
                "pin",
                "pinned projects",
            ],
            Self::General => &[
                "language",
                "locale",
                "translation",
                "english",
                "project grouping",
                "group projects",
                "organization",
                "sidebar",
                "working section",
                "new threads",
                "last project",
            ],
            Self::Threads => &[
                "new threads",
                "default workspace",
                "default permissions",
                "access",
                "response streaming",
                "preview browser",
                "browser access",
                "auto-settle",
                "settle",
                "snooze",
                "usage limits",
                "auto-resume",
                "thread behavior",
            ],
            Self::Chat => &[
                "follow-ups",
                "queue",
                "steer",
                "while the agent is running",
                "haptics",
                "streaming haptics",
                "vibration",
                "vibrate",
            ],
            Self::Providers => &[
                "provider accounts",
                "codex",
                "claude",
                "cursor",
                "opencode",
                "sign in",
                "login",
                "auth",
            ],
            Self::SourceControl => &[
                "git",
                "pull requests",
                "co-authors",
                "agent credits",
                "default branch",
                "automatically pull",
                "clone into host folders",
                "ghq",
            ],
            Self::Worktrees => &[
                "worktree",
                "branch naming",
                "branch prefix",
                "submodules",
                "start from remote",
            ],
            Self::Maintenance => &[
                "updates",
                "provider updates",
                "restart",
                "manage environments",
            ],
            Self::Labs => &[
                "beta",
                "boring sidebar",
                "group by project",
                "project folders",
                "linked environments",
                "link machine",
                "fast worktree checkout",
                "clone cache",
                "agent feedback",
            ],
            Self::About => &[
                "version",
                "diagnostics",
                "client storage",
                "cache",
                "legal",
                "privacy",
                "terms",
                "open source licenses",
            ],
            Self::Archive => &["archive", "archived", "restore", "unarchive"],
            Self::Language | Self::Environment(_) | Self::Diagnostics | Self::ClientStorage => &[],
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Page::Environment(_) => "env-detail",
            Page::Language => "language",
            Page::Diagnostics => "diagnostics",
            Page::ClientStorage => "client-storage",
            _ => {
                GROUPS
                    .iter()
                    .flat_map(|(_, items)| *items)
                    .find(|r| r.0 == self)
                    .unwrap()
                    .1
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum GroupKey<'a> {
    Checkout(&'a str),
    Repository(&'a str, Option<&'a str>),
}

impl Grouping {
    fn key(self, p: &Project) -> GroupKey<'_> {
        if let Some(repo) = &p.repository {
            match self {
                Self::Repository => return GroupKey::Repository(&repo.key, None),
                Self::Path if repo.relative.is_some() => {
                    return GroupKey::Repository(&repo.key, repo.relative.as_deref());
                }
                _ => {}
            }
        }
        GroupKey::Checkout(&p.id)
    }

    pub(super) fn members<'a>(
        self,
        projects: &'a [Project],
        id: &'a str,
    ) -> std::collections::HashSet<&'a str> {
        let mut ids = std::collections::HashSet::from([id]);
        if self != Self::Separate
            && let Some(project) = projects.iter().find(|p| p.id == id)
        {
            let key = self.key(project);
            ids.extend(
                projects
                    .iter()
                    .filter(|p| self.key(p) == key)
                    .map(|p| p.id.as_str()),
            );
        }
        ids
    }

    // Group within one server only. A new thread still needs a concrete checkout.
    pub(super) fn groups(self, projects: &[Project]) -> Vec<Vec<&Project>> {
        let mut indices = std::collections::HashMap::new();
        let mut groups = Vec::<Vec<&Project>>::new();
        for project in projects {
            let index = *indices.entry(self.key(project)).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[index].push(project);
        }
        groups
    }
}

type MenuLink = (Page, &'static str, &'static str, &'static str, Icon);
const GROUPS: &[(&str, &[MenuLink])] = &[
    (
        "Connections",
        &[
            (
                Page::Account,
                "account",
                "T3 Account",
                "person.crop.circle",
                Icon::Account,
            ),
            (
                Page::Environments,
                "environments",
                "Environments",
                "desktopcomputer",
                Icon::Monitor,
            ),
            (
                Page::Notifications,
                "notifications",
                "Notifications",
                "bell.badge",
                Icon::Bell,
            ),
        ],
    ),
    (
        "",
        &[
            (
                Page::General,
                "general",
                "General",
                "gearshape",
                Icon::Settings,
            ),
            (
                Page::Appearance,
                "appearance",
                "Appearance",
                "paintbrush",
                Icon::Brush,
            ),
            (
                Page::ThreadRows,
                "thread-rows",
                "Thread rows",
                "text.alignleft",
                Icon::Rows,
            ),
            (
                Page::Chat,
                "chat",
                "Chat",
                "bubble.left.and.bubble.right",
                Icon::Threads,
            ),
            (
                Page::Navigation,
                "navigation",
                "Navigation tabs",
                "line.3.horizontal",
                Icon::Filter,
            ),
            (
                Page::Keyboard,
                "keyboard",
                "Keyboard",
                "keyboard",
                Icon::Keyboard,
            ),
            (Page::Voice, "voice", "Voice", "mic", Icon::Mic),
        ],
    ),
    (
        "Agents",
        &[
            (
                Page::Providers,
                "providers",
                "Providers",
                "person.crop.circle",
                Icon::Account,
            ),
            (
                Page::Threads,
                "threads",
                "Threads",
                "text.bubble",
                Icon::Projects,
            ),
            (
                Page::Scheduled,
                "scheduled",
                "Scheduled tasks",
                "clock",
                Icon::Clock,
            ),
        ],
    ),
    (
        "Code",
        &[
            (
                Page::Projects,
                "projects",
                "Projects",
                "folder",
                Icon::Projects,
            ),
            (
                Page::SourceControl,
                "source-control",
                "Source control & issues",
                "arrow.triangle.branch",
                Icon::Projects,
            ),
            (
                Page::Worktrees,
                "worktrees",
                "Worktrees",
                "square.on.square",
                Icon::Projects,
            ),
        ],
    ),
    (
        "",
        &[
            (
                Page::Maintenance,
                "maintenance",
                "Maintenance",
                "arrow.clockwise",
                Icon::Monitor,
            ),
            (Page::Labs, "labs", "Labs", "flask", Icon::Bolt),
            (Page::About, "about", "About", "info.circle", Icon::Account),
            (
                Page::Archive,
                "archive",
                "Archive",
                "archivebox",
                Icon::Rows,
            ),
        ],
    ),
];

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub(super) appearance: appearance::Preferences,
    pub(super) usage_limits_show_used: bool,
    pub(super) hide_usage: bool,
    pub(super) hide_tests: bool,
    pub(super) hide_projects: bool,
    pub(super) boring_sidebar: bool,
    pub(super) collapsed_folders: std::collections::HashSet<(String, String)>,
    working: Option<bool>,
    pub(super) working_expanded: bool,
    pub(super) snoozed_expanded: bool,
    pub(super) settled_expanded: bool,
    pub(super) streaming_haptics: bool,
    pub(super) queue: bool,
    pub(super) newline: bool,
    pub(super) grouping: Grouping,
    language: String,
    last_project: Option<(String, String)>,
    use_last: bool,
    pub(super) notifications: bool,
    transcribe_on: Option<String>,
    microphones: Vec<String>,
    pub(super) read_aloud: super::read_aloud::Preferences,
    pub(super) searches: crate::search::History,
    /// The options last used with a model, by provider instance and model.
    pub(super) model_options: std::collections::HashMap<
        String,
        std::collections::HashMap<String, Vec<serde_json::Value>>,
    >,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: Default::default(),
            usage_limits_show_used: Default::default(),
            hide_usage: Default::default(),
            hide_tests: Default::default(),
            hide_projects: Default::default(),
            boring_sidebar: false,
            collapsed_folders: Default::default(),
            working: Default::default(),
            working_expanded: Default::default(),
            snoozed_expanded: Default::default(),
            settled_expanded: Default::default(),
            streaming_haptics: false,
            queue: Default::default(),
            newline: Default::default(),
            grouping: Default::default(),
            language: "en".into(),
            last_project: Default::default(),
            use_last: true,
            notifications: Default::default(),
            transcribe_on: Default::default(),
            microphones: Default::default(),
            read_aloud: Default::default(),
            searches: Default::default(),
            model_options: Default::default(),
        }
    }
}
impl Preferences {
    pub(super) fn working(&self) -> bool {
        self.working.unwrap_or(true)
    }
}

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub(super) enum Grouping {
    #[default]
    Repository,
    Path,
    Separate,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) prefs: Preferences,
    pub(super) owner: Option<Owner>,
    search: Option<Entity<TextInput>>,
    archive: archive::Archive,
    worktree_editor: Option<worktrees::BranchEditor>,
    picker: bool,
    pub(super) project: Option<(Owner, String)>,
    previous: Option<Page>,
    pending: Option<Owner>,
    confirming: bool,
    error: Option<&'static str>,
    denied: bool,
    save_failed: bool,
    scroll: gpui::ScrollHandle,
}
fn prefs_file() -> Option<std::path::PathBuf> {
    if cfg!(all(target_os = "ios", not(test))) {
        std::env::var_os("HOME").map(|h| {
            std::path::PathBuf::from(h).join("Library/Application Support/mobile-preferences.json")
        })
    } else {
        None
    }
}
impl State {
    pub(super) fn load() -> Self {
        let mut prefs: Preferences = prefs_file()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|s| serde_json::from_slice(&s).ok())
            .unwrap_or_default();
        if prefs.microphones.is_empty() {
            prefs.microphones = [
                "Other wired",
                "Other Bluetooth",
                "Built-in microphone",
                "CarPlay",
            ]
            .map(str::to_owned)
            .to_vec();
        }
        Self {
            prefs,
            ..Self::default()
        }
    }
    pub(super) fn enter(&mut self) {
        self.worktree_editor = None;
        self.previous = None;
        self.picker = false;
        self.search = None;
        self.scroll.set_offset(Default::default());
    }
    pub(super) fn offline(&mut self, owner: Owner) {
        if self.project.as_ref().is_some_and(|(o, _)| *o == owner) {
            self.worktree_editor = None;
        }
        if self.pending == Some(owner) {
            self.pending = None;
            self.error = Some("Connection lost. Check the server before retrying.");
        }
    }
    pub(super) fn refreshed(&mut self, owner: Owner, success: bool) {
        if self.pending == Some(owner) && self.confirming {
            self.pending = None;
            self.error = (!success).then_some("Could not refresh server settings.");
        }
    }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0().flex_none()
}
fn panel() -> Div {
    column().gap(px(10.5))
}
impl appearance::Palette {
    fn group(self) -> Div {
        column()
            .bg(rgb(self.panel))
            .rounded(px(24.))
            .overflow_hidden()
    }
    fn muted(self, s: impl Into<SharedString>) -> Div {
        div()
            .text_size(px(14.))
            .line_height(px(19.))
            .text_color(rgb(self.muted))
            .child(s.into())
    }
    fn section(self, title: impl Into<SharedString>, children: Div) -> Div {
        column()
            .gap(px(7.))
            .child(self.muted(title).px(px(7.)).font_weight(crate::MEDIUM))
            .child(children)
    }
    fn row(
        self,
        id: impl Into<String>,
        title: impl Into<SharedString>,
        detail: &str,
        leading: Option<Div>,
    ) -> Stateful<Div> {
        let title = title.into();
        row_button(id, title.clone())
            .children(leading)
            .when(!detail.is_empty(), |d| {
                d.min_h(px(63.)).aria_description(detail.to_owned())
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.5))
                    .child(title)
                    .when(!detail.is_empty(), |d| {
                        d.child(self.muted(detail.to_owned()))
                    }),
            )
    }
    fn choice(
        self,
        id: impl Into<String>,
        title: impl Into<SharedString>,
        detail: &str,
        selected: bool,
        separated: bool,
    ) -> Stateful<Div> {
        let tint = if self.accent == 0x346bf1 {
            0x4b7cf3
        } else {
            self.accent
        };
        self.row(id, title, detail, None)
            .role(gpui::Role::RadioButton)
            .aria_toggled(selected.into())
            .when(separated, |d| d.border_t_1().border_color(rgb(self.line)))
            .child(
                div()
                    .size(px(21.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |d| d.child(crate::icons::checkmark(tint))),
            )
    }
    fn switch_row(
        self,
        id: impl Into<String>,
        title: impl Into<SharedString>,
        detail: &str,
        icon: (Icon, &'static str),
        on: bool,
    ) -> Stateful<Div> {
        self.row(id, title, detail, Some(icon.0.settings(icon.1, self.text)))
            .role(gpui::Role::Switch)
            .aria_toggled(on.into())
            .child(controls::switch_track(on, self.accent))
    }
}
fn name(env: &Environment) -> String {
    env.info
        .as_ref()
        .and_then(|info| info.name.clone())
        .unwrap_or_else(|| env.base.clone())
}

impl App {
    fn toggle_notifications(&mut self, cx: &mut Context<Self>) {
        if self.settings.prefs.notifications {
            self.settings.prefs.notifications = false;
            self.save_preferences(cx);
        } else {
            let response = crate::phone::authorize();
            cx.spawn(async move |this, cx| {
                let granted = response.recv().await.unwrap_or(false);
                let _ = this.update(cx, |app, cx| {
                    app.settings.denied = !granted;
                    app.settings.prefs.notifications = granted;
                    app.save_preferences(cx);
                });
            })
            .detach();
        }
    }
    pub(super) fn save_preferences(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = prefs_file() {
            self.settings.save_failed = (|| -> std::io::Result<()> {
                std::fs::create_dir_all(path.parent().unwrap())?;
                let temp = path.with_extension("tmp");
                std::fs::write(&temp, serde_json::to_vec(&self.settings.prefs)?)?;
                std::fs::rename(temp, path)
            })()
            .is_err();
        }
        self.list_dirty = true;
        self.list_scroll.remeasure();
        cx.notify();
    }
    pub(super) fn settings_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.settings.picker = false;
        self.settings.worktree_editor = None;
        self.settings.previous = match (&self.screen, page) {
            (Screen::SettingsPage(Page::Appearance), Page::ThreadRows) => Some(Page::Appearance),
            (_, Page::Diagnostics | Page::ClientStorage) => Some(Page::About),
            (Screen::SettingsPage(Page::Maintenance), Page::Environment(_)) => {
                Some(Page::Maintenance)
            }
            (_, Page::Language) => Some(Page::General),
            (_, Page::Environment(_)) => Some(Page::Environments),
            _ => None,
        };
        if page == Page::ThreadRows {
            self.settings.prefs.appearance.close_form();
        }
        self.show_screen(Screen::SettingsPage(page), cx);
        if page == Page::Archive {
            self.open_archive(cx);
        }
        if page == Page::Scheduled {
            self.open_scheduled(cx);
        }
        if page == Page::Voice {
            self.load_speech(cx);
        }
        cx.notify();
    }
    pub(super) fn settings_parent(&self) -> Option<Screen> {
        if self.settings.picker {
            return None;
        }
        match self.screen {
            Screen::Settings if self.settings.search.is_some() => None,
            Screen::Settings => Some(Screen::List),
            Screen::SettingsPage(Page::Scheduled) if self.scheduled.editing() => None,
            _ => Some(
                self.settings
                    .previous
                    .map(Screen::SettingsPage)
                    .unwrap_or(Screen::Settings),
            ),
        }
    }

    pub(super) fn settings_back(&mut self, cx: &mut Context<Self>) -> bool {
        if !matches!(self.screen, Screen::Settings | Screen::SettingsPage(_)) {
            return false;
        }
        if self.settings.picker {
            self.settings.picker = false;
        } else if let Screen::SettingsPage(page) = self.screen {
            if page == Page::ThreadRows && self.settings.prefs.appearance.close_form() {
                cx.notify();
                return true;
            }
            if page == Page::Worktrees {
                self.save_branch_editor(cx);
            }
            if page == Page::Scheduled && self.scheduled_back() {
                cx.notify();
                return true;
            }
            self.screen = self.settings_parent().unwrap_or(Screen::Settings);
            self.settings.previous = None;
        } else if self.settings.search.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }
    fn project_scope(&self) -> Option<(Owner, &str, ProjectPage)> {
        let Screen::SettingsPage(page) = self.screen else {
            return None;
        };
        let (owner, id) = self.settings.project.as_ref()?;
        Some((*owner, id, page.project_page()?))
    }
    fn settings_values<'a>(&self, owner: Owner, base: &'a Values) -> std::borrow::Cow<'a, Values> {
        if let Some((target, id, page)) = self.project_scope()
            && target == owner
        {
            std::borrow::Cow::Owned(base.scoped(id, page))
        } else {
            std::borrow::Cow::Borrowed(base)
        }
    }
    fn project_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (owner, id, page) = self.project_scope()?;
        let p = self.settings.prefs.appearance.palette();
        let env = self.environments.iter().find(|e| e.id == owner)?;
        let Some(project) = env.projects.iter().find(|pr| pr.id == id) else {
            return Some(p.muted("Project unavailable. Choose another project."));
        };
        let edit = ProjectEdit {
            project: id.into(),
            page,
            change: None,
        };
        let reset = env.access.settings_write
            && self.settings.pending.is_none()
            && env
                .info
                .as_ref()
                .is_some_and(|i| i.threads.project_patch(&edit).is_some());
        Some(
            column()
                .child(p.muted(format!("{} · {}", name(env), project.title)))
                .when(reset, |d| {
                    d.child(
                        p.row(
                            "reset-project-settings",
                            self.local("Use environment defaults"),
                            "Clear this page’s overrides for this project.",
                            None,
                        )
                        .text_color(rgb(p.accent))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.settings.worktree_editor = None;
                            app.submit_setting(owner, None, cx)
                        })),
                    )
                }),
        )
    }
    fn scope_picker(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.settings.owner.or(self.filter);
        let p = self.settings.prefs.appearance.palette();
        let mut menu = p.group();
        for env in &self.environments {
            let owner = env.id;
            menu = menu.child(
                p.choice(
                    format!("settings-owner-{owner}"),
                    name(env),
                    "",
                    Some(owner) == selected,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.settings.owner != Some(owner) {
                        this.settings.project = None;
                        this.settings.worktree_editor = None;
                    }
                    this.settings.owner = Some(owner);
                    this.settings.picker = false;
                    this.settings.error = None;
                    if this.screen == Screen::SettingsPage(Page::Scheduled) {
                        this.scheduled_back();
                        this.open_scheduled(cx);
                    }
                    cx.notify();
                })),
            );
        }
        let mut body = panel().child(p.section(self.local("Environment"), menu));
        let scoped =
            matches!(self.screen,Screen::SettingsPage(page) if page.project_page().is_some());
        if scoped
            && let Some(env) = self.environments.iter().find(|e| {
                selected == Some(e.id) || selected.is_none() && self.environments.len() == 1
            })
        {
            let owner = env.id;
            let mut projects = p.group().child(
                p.choice(
                    "settings-all-projects",
                    self.local("All projects"),
                    "",
                    self.settings.project.is_none(),
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings.project = None;
                    this.settings.worktree_editor = None;
                    this.settings.picker = false;
                    cx.notify();
                })),
            );
            for project in env.projects.iter().filter(|pr| pr.auto_selectable) {
                let id = project.id.clone();
                let checked = self
                    .settings
                    .project
                    .as_ref()
                    .is_some_and(|(o, k)| *o == owner && *k == id);
                projects = projects.child(
                    p.choice(
                        format!("settings-project-{owner}-{id}"),
                        project.title.clone(),
                        &project.root,
                        checked,
                        true,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.settings.owner = Some(owner);
                        app.settings.project = Some((owner, id.clone()));
                        app.settings.worktree_editor = None;
                        app.settings.picker = false;
                        cx.notify();
                    })),
                );
            }
            body = body.child(p.section(self.local("Projects"), projects));
        }
        body
    }
    fn settings_home(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let query = self
            .settings
            .search
            .as_ref()
            .map(|input| crate::search::Query::new(&input.read(cx).text()))
            .filter(|query| !query.is_empty());
        let matches = query.map(|query| {
            let terms: Vec<Vec<String>> = GROUPS
                .iter()
                .flat_map(|&(heading, items)| items.iter().map(move |item| (heading, item)))
                .map(|(heading, &(page, _, label, ..))| {
                    let mut terms = vec![self.local(label), label.into()];
                    for term in std::iter::once(&heading).chain(page.search_terms()) {
                        terms.extend([self.local(term), (*term).into()]);
                    }
                    terms.dedup();
                    terms
                })
                .collect();
            crate::search::match_terms(&terms, &query)
        });
        let mut index = 0;
        let mut body = column().gap(px(14.));
        let mut found = false;
        for &(heading, items) in GROUPS {
            let mut section_rows = p.group();
            let mut any = false;
            for &(page, id, label, symbol, icon) in items {
                let title = self.local(label);
                let shown = matches.as_ref().is_none_or(|matches| matches[index]);
                index += 1;
                if !shown {
                    continue;
                }
                any = true;
                found = true;
                let key = format!("settings-{id}");
                let value = (page == Page::Environments)
                    .then(|| p.muted(self.environments.len().to_string()));
                section_rows = section_rows.child(
                    disclosure_row(
                        key,
                        title,
                        Some(icon.settings(symbol, p.text)),
                        value,
                        p.muted,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.dismiss_virtual_keyboard();
                        window.blur(cx);
                        if page == Page::Projects {
                            this.navigate(Screen::Projects, window, cx);
                        } else {
                            this.settings_page(page, cx);
                        }
                    })),
                );
            }
            if any {
                body = body.child(if heading.is_empty() {
                    section_rows
                } else {
                    p.section(self.local(heading), section_rows)
                });
            }
        }
        if !found {
            body = body.child(p.muted(self.local("No results")));
        }
        body
    }
    pub(super) fn settings_screen(&mut self, page: Option<Page>, cx: &mut Context<Self>) -> Div {
        let title = match page {
            None => self.local("Settings"),
            Some(Page::Diagnostics) => self.local("Diagnostics"),
            Some(Page::ClientStorage) => self.local("Client Storage"),
            Some(Page::Language) => self.local("Language"),
            Some(Page::Scheduled) => self.local(self.scheduled.title()),
            Some(Page::Environment(id)) => self
                .environments
                .iter()
                .find(|e| e.id == id)
                .map(name)
                .unwrap_or_else(|| "Environment".into()),
            Some(p) => self.local(
                GROUPS
                    .iter()
                    .flat_map(|(_, items)| *items)
                    .find(|r| r.0 == p)
                    .unwrap()
                    .2,
            ),
        };
        let palette = self.settings.prefs.appearance.palette();
        let themed = !matches!(
            page,
            Some(Page::Scheduled | Page::Environments | Page::Environment(_) | Page::Providers)
        );
        let (surface, ink) = if themed && palette.light {
            (0xffffff, palette.label())
        } else {
            (0x262628, TEXT)
        };
        let filter = header_button(
            "settings-filter",
            Icon::Filter.render().text_color(rgb(ink)),
            self.local("Filter environments"),
        )
        .bg(rgb(surface))
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings.picker = !this.settings.picker;
            cx.notify();
        }));
        let mut header = div()
            .h(px(48.))
            .flex_none()
            .flex()
            .px(px(17.5))
            .items_center()
            .gap_2();
        if page.is_none() {
            header = header
                .child(div().flex_1().font_weight(crate::MEDIUM).child(title))
                .child(
                    div()
                        .flex()
                        .rounded_full()
                        .bg(rgb(surface))
                        .child(filter)
                        .child(
                            header_button(
                                "settings-find",
                                Icon::Search.render().text_color(rgb(ink)),
                                self.local("Search settings"),
                            )
                            .bg(rgb(surface))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.settings.scroll.set_offset(Default::default());
                                    if this.settings.search.take().is_some() {
                                        window.dismiss_virtual_keyboard();
                                        window.blur(cx);
                                    } else {
                                        let field =
                                            cx.new(|cx| TextInput::new("Search settings", "", cx));
                                        window.focus(&field.focus_handle(cx), cx);
                                        window.request_virtual_keyboard();
                                        cx.subscribe(&field, |this, _, _: &Edited, cx| {
                                            this.settings.scroll.set_offset(Default::default());
                                            cx.notify();
                                        })
                                        .detach();
                                        this.settings.search = Some(field);
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
        } else {
            header = header
                .child(self.back_button("settings-back", "Back", cx))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_center()
                        .text_size(px(
                            if page == Some(Page::Scheduled) && !self.scheduled.editing() {
                                16.
                            } else {
                                18.
                            },
                        ))
                        .font_weight(FontWeight(800.))
                        .child(title),
                );
            header = match page {
                Some(Page::Environments) => header.child(
                    header_button(
                        "add-environment",
                        Icon::Plus.render(),
                        self.local("Add environment"),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.add_environment(window, cx))),
                ),
                Some(
                    Page::Providers
                    | Page::Threads
                    | Page::Maintenance
                    | Page::SourceControl
                    | Page::Worktrees,
                ) => header.child(filter),
                Some(Page::Scheduled) => header
                    .when(self.scheduled.can_filter(), |d| d.child(filter))
                    .child(self.scheduled_actions(cx)),
                _ => header.child(div().w(px(44.))),
            };
        }
        let root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(if themed { palette.bg } else { 0x0a0a0a }))
            .text_color(rgb(if themed { palette.text } else { TEXT }))
            .text_size(px(16.))
            .line_height(px(23.))
            .when(themed, |d| {
                let a = &self.settings.prefs.appearance;
                d.text_size(px(a.text_size()))
                    .line_height(px(a.text_size() + 7.))
                    .font_family(a.font())
            })
            .child(header)
            .when(self.settings.save_failed, |d| {
                d.child(
                    palette
                        .muted("Could not save preferences on this device.")
                        .px_4(),
                )
            });
        if page == Some(Page::Scheduled) {
            return root
                .when(self.settings.picker, |d| {
                    d.child(
                        div()
                            .id("task-scopes")
                            .max_h(px(240.))
                            .px_4()
                            .overflow_y_scroll()
                            .restrict_scroll_to_axis()
                            .child(self.scope_picker(cx)),
                    )
                })
                .child(self.scheduled_screen(cx));
        }
        let body = match page {
            None => self.settings_home(cx),
            Some(Page::Environments) => self.environment_panel(cx),
            Some(Page::Environment(owner)) => self.environment_detail(owner, cx),
            Some(Page::Providers) => self.providers_panel(cx),
            Some(Page::Appearance) => self.appearance_panel(cx),
            Some(Page::ThreadRows) => self.thread_rows_panel(cx),
            Some(Page::Archive) => self.archive_panel(cx),
            Some(Page::Worktrees) => self.worktrees_panel(cx),
            Some(Page::Maintenance | Page::SourceControl) => {
                self.server_preferences_panel(page == Some(Page::Maintenance), cx)
            }
            Some(Page::Labs) => self.labs_panel(cx),
            Some(Page::About) => self.about_panel(cx),
            Some(Page::Diagnostics) => self.diagnostics_panel(cx),
            Some(Page::ClientStorage) => self.client_storage_panel(cx),
            Some(Page::Threads) => self.threads_panel(cx),
            Some(other) => self.local_panel(other, cx),
        };
        let id = page.map_or("settings-home", Page::key);
        root.when(page.is_none(), |d| {
            d.when_some(self.settings.search.clone(), |d, field| {
                d.child(div().px_4().child(field))
            })
        })
        .child(
            div()
                .id(id)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .when(page.is_none(), |d| {
                    d.track_scroll(&self.settings.scroll)
                        .mb(px(TAB_BAR_HEIGHT + 4.))
                })
                .px(px(17.5))
                .pt(px(14.))
                .pb(px(28.))
                .child(
                    panel()
                        .when(self.settings.picker, |d| d.child(self.scope_picker(cx)))
                        .children(self.project_banner(cx))
                        .child(body),
                ),
        )
        .when(page == Some(Page::ThreadRows), |d| {
            d.children(self.thread_form_sheet(cx))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{draw, tap};
    use super::*;
    use crate::shell_model::Shell;

    #[gpui::test]
    fn project_selector_changes_and_resets_only_the_selected_checkout(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, rx) = async_channel::unbounded();
        let (view,ref mut cx)=cx.add_window_view(|window,cx|{
window.resize(gpui::size(px(390.),px(840.)));
let mut app=App::new(tx,window,cx);
let mut env=Environment::new(1,"https://example.test".into());
env.status=Status::Connected;
env.access=Access{read:true,settings_write:true,epoch:3,..Default::default()};
let mut shell=Shell::default();
shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"a","title":"Alpha","workspaceRoot":"/alpha"}],"threads":[]}}));
env.projects=shell.projects();
env.info=Some(Box::new(crate::environment_settings::Info::decode(&json!({"settings":{"defaultAutoPull":false,"projectSettingsOverrides":{"a":{"defaultAutoPull":true,"branchNamePrefix":"feature/"}}}}))));
app.environments.push(env);
app.screen=Screen::SettingsPage(Page::SourceControl);
app
});
        draw(cx);
        tap(cx, "settings-filter");
        tap(cx, "settings-project-1-a");
        tap(cx, "defaultAutoPull-1");
        let (1, Command::ProjectSetting { epoch: 3, edit }) = rx.try_recv().unwrap() else {
            panic!("expected a project change")
        };
        assert_eq!(edit.project, "a");
        assert_eq!(edit.change.unwrap().value, false);
        view.update(cx, |app, cx| {
            app.settings.pending = None;
            cx.notify();
        });
        draw(cx);
        tap(cx, "reset-project-settings");
        let (1, Command::ProjectSetting { epoch: 3, edit }) = rx.try_recv().unwrap() else {
            panic!("expected a project reset")
        };
        assert_eq!(edit.project, "a");
        assert!(edit.change.is_none());
        view.update(cx, |app, cx| {
            app.settings.pending = None;
            cx.notify();
        });
        draw(cx);
        tap(cx, "settings-filter");
        tap(cx, "settings-all-projects");
        tap(cx, "defaultAutoPull-1");
        assert!(
            matches!(rx.try_recv(),Ok((1,Command::ThreadSetting{change,..})) if change.value==true)
        );
    }
    #[test]
    fn new_defaults_preserve_explicit_legacy_choices() {
        let fresh: Preferences = serde_json::from_str("{}").unwrap();
        assert!(fresh.grouping == Grouping::Repository && fresh.use_last && fresh.working());
        assert_eq!(fresh.language, "en");
        let saved: Preferences =
            serde_json::from_value(json!({"grouping":"Separate","language":"","use_last":false}))
                .unwrap();
        assert!(
            saved.grouping == Grouping::Separate && !saved.use_last && saved.language.is_empty()
        );
        assert!(Page::General.search_terms().contains(&"last project"));
    }
    #[gpui::test]
    fn grouping_combines_threads_but_keeps_launch_destinations_explicit(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, _rx) = async_channel::unbounded();
        let (view,ref mut cx) = cx.add_window_view(|window,cx|{
            window.resize(gpui::size(px(390.),px(770.)));
            let mut app = App::new(tx,window,cx);
            let mut shell = Shell::default();
            let projects:Vec<_> = [("a","/first","/first/ui"),("b","C:\\second","C:\\second\\ui"),("c","/third","/third/api"),("d","/fourth","/fourth-other/ui")]
            .into_iter().map(|(id,root,path)|json!({"id":id,"title":id,"workspaceRoot":path,
                "repositoryIdentity":{"canonicalKey":id,"rootPath":root,"origin":{"canonicalKey":"shared"}}})).collect();
            let threads:Vec<_> = ["a","b","c","d"].into_iter().map(|id|json!({"id":id,"title":id,"projectId":id})).collect();
            shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":projects,"threads":threads}}));
            let mut env=Environment::new(1,"https://one.test".into());
            env.status=Status::Connected;
            env.access=Access{read:true, operate:true,..Default::default()};
            env.projects=shell.projects();
            env.rows=shell.rows();
            assert_eq!(Grouping::Separate.groups(&env.projects).len(),4);
            assert_eq!(Grouping::Repository.groups(&env.projects).len(),1);
            app.environments.push(env);
            app.screen=Screen::Settings;
            app
        });
        draw(cx);
        tap(cx, "settings-find");
        cx.simulate_input("gener");
        draw(cx);
        assert!(cx.debug_bounds("settings-appearance").is_none());
        tap(cx, "settings-general");
        tap(cx, "group-path");
        tap(cx, "working");
        view.update(cx, |app, _| {
            let saved = serde_json::to_vec(&app.settings.prefs).unwrap();
            let prefs: Preferences = serde_json::from_slice(&saved).unwrap();
            assert!(!prefs.working() && prefs.grouping == Grouping::Path);
        });
        tap(cx, "settings-back");
        tap(cx, "projects");
        assert!(cx.debug_bounds("project-1-b").is_none());
        assert!(cx.debug_bounds("project-1-c").is_some());
        assert!(cx.debug_bounds("project-1-d").is_some());
        tap(cx, "project-1-a");
        assert!(cx.debug_bounds("thread-1-a").is_some());
        assert!(cx.debug_bounds("thread-1-b").is_some());
        assert!(cx.debug_bounds("thread-1-c").is_none());
        tap(cx, "new-thread");
        assert!(cx.debug_bounds("project-1-b").is_some());
    }

    #[gpui::test]
    fn thread_defaults_only_write_and_refresh_the_selected_writable_server(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, rx) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(740.)));
            let mut app = App::new(tx, window, cx);
            for id in [1, 2] {
                let mut env = Environment::new(id, format!("https://server-{id}.test"));
                env.status = Status::Connected;
                env.access = Access {
                    epoch: id,
                    read: true,
                    settings_write: id == 2,
                    ..Default::default()
                };
                env.info = Some(Box::new(crate::environment_settings::Info::decode(
                    &json!({"settings":{"defaultThreadEnvMode":"local"}}),
                )));
                app.environments.push(env);
            }
            app.filter = Some(1);
            app.screen = Screen::SettingsPage(Page::Threads);
            app
        });
        draw(cx);
        tap(cx, "defaultThreadEnvMode-worktree");
        assert!(rx.is_empty());
        tap(cx, "settings-filter");
        tap(cx, "settings-owner-2");
        tap(cx, "defaultThreadEnvMode-worktree");
        assert!(
            matches!(rx.try_recv(),Ok((2,Command::ThreadSetting{epoch:2,change})) if change.payload()==json!({"patch":{"defaultThreadEnvMode":"worktree"}}))
        );
        view.update(cx, |app, cx| {
            app.settings.refreshed(2, true);
            assert_eq!(app.settings.pending, Some(2));
            app.apply(1, Update::SettingSaved(true), cx)
        });
        assert!(rx.is_empty());
        view.update(cx, |app, cx| app.apply(2, Update::SettingSaved(true), cx));
        assert!(matches!(
            rx.try_recv(),
            Ok((2, Command::RefreshEnvironment { epoch: 2 }))
        ));
        view.update(cx, |app, cx| {
            app.apply(2, Update::Models(vec![], None), cx);
            assert!(app.settings.pending.is_none());
            assert!(app.settings.error.is_some());
        });
    }
}
