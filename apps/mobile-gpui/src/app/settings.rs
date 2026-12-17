use super::usage_screen::{BG, MUTED, PANEL, TEXT};
use super::*;
use crate::icons::Icon;
use crate::thread_controls::{Change, Key};
use gpui::{Div, Stateful};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod panels;
mod threads;

const BLUE: u32 = 0x3478ff;
pub(super) const SHOW_USAGE_CONSUMED: &str = "Show usage consumed";
pub(super) const USAGE_CONSUMED_DESCRIPTION: &str =
    "Fill usage limit bars from 0% to 100% used instead of draining the remaining allowance.";
const USAGE_SEARCH_TERMS: &[&str] = &[
    SHOW_USAGE_CONSUMED,
    "usage limits",
    "usage bars",
    "bar direction",
    "used",
    "remaining",
    "quota",
    "percent",
];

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
}

impl Page {
    pub(super) fn key(self) -> &'static str {
        match self {
            Page::Environment(_) => "env-detail",
            Page::Language => "language",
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

type MenuLink = (Page, &'static str, &'static str, Icon);
const GROUPS: &[(&str, &[MenuLink])] = &[
    (
        "Connections",
        &[
            (Page::Account, "account", "T3 Account", Icon::Account),
            (
                Page::Environments,
                "environments",
                "Environments",
                Icon::Monitor,
            ),
            (
                Page::Notifications,
                "notifications",
                "Notifications",
                Icon::Bell,
            ),
        ],
    ),
    (
        "",
        &[
            (Page::General, "general", "General", Icon::Settings),
            (Page::Appearance, "appearance", "Appearance", Icon::Brush),
            (Page::ThreadRows, "thread-rows", "Thread rows", Icon::Rows),
            (Page::Chat, "chat", "Chat", Icon::Threads),
            (
                Page::Navigation,
                "navigation",
                "Navigation tabs",
                Icon::Filter,
            ),
            (Page::Keyboard, "keyboard", "Keyboard", Icon::Keyboard),
            (Page::Voice, "voice", "Voice", Icon::Mic),
        ],
    ),
    (
        "Agents",
        &[
            (Page::Providers, "providers", "Providers", Icon::Account),
            (Page::Threads, "threads", "Threads", Icon::Projects),
            (Page::Scheduled, "scheduled", "Scheduled tasks", Icon::Clock),
        ],
    ),
    (
        "Code",
        &[(Page::Projects, "projects", "Projects", Icon::Projects)],
    ),
];

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub(super) appearance: appearance::Preferences,
    pub(super) usage_limits_show_used: bool,
    pub(super) hide_usage: bool,
    pub(super) hide_projects: bool,
    working: Option<bool>,
    pub(super) working_expanded: bool,
    pub(super) snoozed_expanded: bool,
    pub(super) settled_expanded: bool,
    pub(super) queue: bool,
    pub(super) newline: bool,
    pub(super) grouping: Grouping,
    language: String,
    last_project: Option<(String, String)>,
    use_last: bool,
    pub(super) notifications: bool,
    transcribe_on: Option<String>,
    microphones: Vec<String>,
}

impl Preferences {
    pub(super) fn working(&self) -> bool {
        self.working.unwrap_or(true)
    }
}

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub(super) enum Grouping {
    Repository,
    Path,
    #[default]
    Separate,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) prefs: Preferences,
    pub(super) owner: Option<Owner>,
    search: Option<Entity<TextInput>>,
    picker: bool,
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
        self.previous = None;
        self.picker = false;
        self.search = None;
        self.scroll.set_offset(Default::default());
    }
    pub(super) fn offline(&mut self, owner: Owner) {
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
    column().gap(px(16.))
}
fn group() -> Div {
    column().bg(rgb(PANEL)).rounded(px(21.)).overflow_hidden()
}
fn muted(s: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(14.))
        .line_height(px(18.))
        .text_color(rgb(MUTED))
        .child(s.into())
}
fn section(title: impl Into<SharedString>, children: Div) -> Div {
    column()
        .gap(px(7.))
        .child(muted(title).px(px(6.)))
        .child(children)
}
fn row(id: impl Into<String>, title: impl Into<SharedString>, detail: &str) -> Stateful<Div> {
    let id = id.into();
    let title = title.into();
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Button)
        .aria_label(title.clone())
        .min_h(px(48.))
        .flex_none()
        .flex()
        .items_center()
        .px(px(14.))
        .py(px(10.))
        .gap(px(10.))
        .child(
            column()
                .flex_1()
                .gap(px(3.))
                .child(title)
                .when(!detail.is_empty(), |d| d.child(muted(detail.to_string()))),
        )
}
fn check(on: bool) -> Div {
    div()
        .size(px(22.))
        .flex_none()
        .when(on, |d| d.child(Icon::Check.render().text_color(rgb(BLUE))))
}
fn toggle(on: bool) -> Div {
    div()
        .w(px(59.))
        .h(px(28.))
        .flex_none()
        .p(px(2.))
        .rounded_full()
        .bg(rgb(if on { BLUE } else { 0x424248 }))
        .flex()
        .when(on, |d| d.justify_end())
        .child(div().w(px(35.)).h_full().bg(rgb(0xffffff)).rounded_full())
}
pub(super) fn button(id: &'static str, icon: Icon, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(44.))
        .flex_none()
        .rounded_full()
        .bg(rgb(0x262628))
        .flex()
        .items_center()
        .justify_center()
        .child(icon.render())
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
        self.settings.previous = match (&self.screen, page) {
            (Screen::SettingsPage(Page::Appearance), Page::ThreadRows) => Some(Page::Appearance),
            (_, Page::Language) => Some(Page::General),
            (_, Page::Environment(_)) => Some(Page::Environments),
            _ => None,
        };
        self.show_screen(Screen::SettingsPage(page), cx);
        if page == Page::Scheduled {
            self.open_scheduled(cx);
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
    fn scope_picker(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.settings.owner.or(self.filter);
        let mut menu = group();
        for env in &self.environments {
            let owner = env.id;
            menu = menu.child(
                row(format!("settings-owner-{owner}"), name(env), "")
                    .child(check(Some(owner) == selected))
                    .on_click(cx.listener(move |this, _, _, cx| {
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
        section("Environment", menu)
    }
    fn settings_home(&self, cx: &mut Context<Self>) -> Div {
        let query = self
            .settings
            .search
            .as_ref()
            .map(|input| input.read(cx).text().trim().to_lowercase())
            .unwrap_or_default();
        let mut body = column().gap(px(14.));
        let mut found = false;
        for &(heading, items) in GROUPS {
            let mut section_rows = group();
            let mut any = false;
            for &(page, id, label, icon) in items {
                let title = self.local(label);
                let matches = query.is_empty()
                    || title.to_lowercase().contains(&query)
                    || label.to_lowercase().contains(&query)
                    || heading.to_lowercase().contains(&query)
                    || (page == Page::Appearance
                        && USAGE_SEARCH_TERMS.iter().any(|term| {
                            term.to_lowercase().contains(&query)
                                || self.local(term).to_lowercase().contains(&query)
                        }));
                if !matches {
                    continue;
                }
                any = true;
                found = true;
                let key = format!("settings-{id}");
                let value = match page {
                    Page::Environments => self.environments.len().to_string(),
                    _ => String::new(),
                };
                section_rows = section_rows.child(
                    div()
                        .id(key.clone())
                        .debug_selector(|| key)
                        .role(gpui::Role::Button)
                        .aria_label(title.clone())
                        .flex_none()
                        .min_h(px(48.))
                        .py(px(10.))
                        .px(px(14.))
                        .gap(px(10.))
                        .flex()
                        .items_center()
                        .child(icon.render().size(px(19.)))
                        .child(div().flex_1().child(title))
                        .when(!value.is_empty(), |d| d.child(muted(value)))
                        .child(Icon::Next.render().size(px(16.)).text_color(rgb(0x555559)))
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
                    section(self.local(heading), section_rows)
                });
            }
        }
        if !found {
            body = body.child(muted("No matching settings"));
        }
        body
    }
    pub(super) fn settings_screen(&mut self, page: Option<Page>, cx: &mut Context<Self>) -> Div {
        let title = match page {
            None => self.local("Settings"),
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
        let filter = button("settings-filter", Icon::Filter, "Filter environments").on_click(
            cx.listener(|this, _, _, cx| {
                this.settings.picker = !this.settings.picker;
                cx.notify();
            }),
        );
        let mut header = div()
            .h(px(56.))
            .flex_none()
            .flex()
            .px(px(18.))
            .items_center()
            .gap_2();
        if page.is_none() {
            header = header
                .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .flex()
                        .rounded_full()
                        .bg(rgb(0x262628))
                        .child(filter)
                        .child(
                            button("settings-find", Icon::Search, "Search settings").on_click(
                                cx.listener(|this, _, window, cx| {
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
                                }),
                            ),
                        ),
                );
        } else {
            header = header
                .child(
                    button("settings-back", Icon::Back, "Back")
                        .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_center()
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                );
            header = match page {
                Some(Page::Environments) => header.child(
                    button("add-environment", Icon::Plus, "Add environment").on_click(
                        cx.listener(|this, _, window, cx| this.add_environment(window, cx)),
                    ),
                ),
                Some(Page::Providers | Page::Threads) => header.child(filter),
                Some(Page::Scheduled) => header
                    .when(self.scheduled.can_filter(), |d| d.child(filter))
                    .child(self.scheduled_actions(cx)),
                _ => header.child(div().w(px(44.))),
            };
        }
        let palette = self.settings.prefs.appearance.palette();
        let themed = matches!(page, Some(Page::Appearance | Page::ThreadRows));
        let root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(if themed { palette.bg } else { BG }))
            .text_color(rgb(if themed { palette.text } else { TEXT }))
            .text_size(px(16.))
            .line_height(px(22.))
            .child(header)
            .when(self.settings.save_failed, |d| {
                d.child(muted("Could not save preferences on this device.").px_4())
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
                .px(px(18.))
                .pt(px(14.))
                .pb(px(28.))
                .child(
                    panel()
                        .when(self.settings.picker, |d| d.child(self.scope_picker(cx)))
                        .child(body),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{draw, tap};
    use super::*;
    use crate::shell_model::Shell;

    #[gpui::test]
    fn grouping_combines_threads_but_keeps_launch_destinations_explicit(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, _rx) = async_channel::unbounded();
        let (view,cx) = cx.add_window_view(|window,cx|{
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
        let (view, cx) = cx.add_window_view(|window, cx| {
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
