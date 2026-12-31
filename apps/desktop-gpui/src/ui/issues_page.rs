//! The web's `IssuesPage`, reduced to a read-only list: the issues of the projects on each
//! connected environment, a state filter, and the selected issue's read-only detail. Writes,
//! comments, filters and saved views stay with the web client.

use super::*;
use crate::issue::{self, List, ListEntry, Tracker};
use gpui::{UniformListScrollHandle, uniform_list};
use gpui_component::Disableable;
use std::ops::Range;

/// Call tokens, above the cards and below every other surface.
pub const TOKEN_BASE: u64 = 1 << 29;
const ROW_HEIGHT: f32 = 56.;
const DETAIL_WIDTH: f32 = 480.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    Open,
    Closed,
    All,
}

impl Filter {
    const ALL: [Self; 3] = [Self::Open, Self::Closed, Self::All];

    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Closed => "Closed",
            Self::All => "All",
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::All => "all",
        }
    }
}

/// Whether one environment can answer the Issues reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Ready,
    Unknown,
    Denied,
    Offline,
}

/// One environment's read channel. The sender is absent when the environment is not connected,
/// so a reply can never be sent through another environment's connection.
#[derive(Clone)]
pub struct Target {
    pub environment: String,
    pub label: String,
    pub access: Access,
    pub sender: Option<ActionSender>,
}

enum Load {
    Loading,
    Failed { message: String, refreshing: bool },
    Loaded(List),
}

#[derive(Clone)]
struct Row {
    environment: String,
    environment_label: String,
    entry: ListEntry,
}

#[derive(Clone)]
struct Selected {
    environment: String,
    entry: ListEntry,
}

#[derive(Clone)]
enum Detail {
    Empty,
    Loading,
    Failed { message: String },
    Loaded(Box<issue::Detail>),
}

enum Request {
    List(String),
    Detail,
}

#[derive(Clone)]
struct Group {
    key: String,
    tracker: String,
    host: String,
    label: String,
    project_count: u64,
    configured: bool,
    detail: Option<String>,
    scopes: Vec<String>,
    errors: Vec<issue::ListError>,
    rows: Vec<Row>,
}

pub struct IssuesPage {
    filter: Filter,
    targets: Vec<Target>,
    loads: HashMap<String, Load>,
    tokens: HashMap<u64, Request>,
    next_token: u64,
    selected: Option<Selected>,
    detail: Detail,
    scrolls: HashMap<String, UniformListScrollHandle>,
}

impl IssuesPage {
    pub fn new() -> Self {
        Self {
            filter: Filter::Open,
            targets: Vec::new(),
            loads: HashMap::new(),
            tokens: HashMap::new(),
            next_token: TOKEN_BASE,
            selected: None,
            detail: Detail::Empty,
            scrolls: HashMap::new(),
        }
    }

    /// Opens the destination against the environments that can serve it. Each environment keeps
    /// its own sender, so an issue is always read through the project's owner.
    pub fn open(&mut self, targets: Vec<Target>, cx: &mut Context<Self>) {
        self.targets = targets;
        self.selected = None;
        self.detail = Detail::Empty;
        self.reload(cx);
    }

    /// A permission or connection change replaces the channels without a page of stale rows.
    pub fn set_targets(&mut self, targets: Vec<Target>, cx: &mut Context<Self>) {
        self.targets = targets;
        self.selected = None;
        self.detail = Detail::Empty;
        self.reload(cx);
    }

    /// A reconnect drops what the old connection answered.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.detail = Detail::Empty;
        self.reload(cx);
    }

    /// Drops answers without asking again while the page is closed.
    pub fn forget(&mut self) {
        self.loads.clear();
        self.tokens.clear();
        self.selected = None;
        self.detail = Detail::Empty;
    }

    fn ready_targets(&self) -> impl Iterator<Item = &Target> {
        self.targets
            .iter()
            .filter(|target| target.access == Access::Ready && target.sender.is_some())
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loads.clear();
        self.tokens.clear();
        let targets: Vec<Target> = self.ready_targets().cloned().collect();
        for target in targets {
            self.request_list(&target);
        }
        cx.notify();
    }

    fn request_list(&mut self, target: &Target) {
        let Some(sender) = target.sender.clone() else {
            return;
        };
        self.next_token += 1;
        let token = self.next_token;
        self.tokens
            .insert(token, Request::List(target.environment.clone()));
        let previous = self.loads.remove(&target.environment);
        self.loads.insert(
            target.environment.clone(),
            match previous {
                Some(Load::Failed { message, .. }) => Load::Failed {
                    message,
                    refreshing: true,
                },
                Some(loaded @ Load::Loaded(_)) => loaded,
                _ => Load::Loading,
            },
        );
        let action = Action::Call {
            token,
            call: Call::IssuesList,
            payload: issue::list_payload(self.filter.wire(), issue::LIST_LIMIT),
        };
        if sender.try_send(action).is_err() {
            self.tokens.remove(&token);
            self.loads.insert(
                target.environment.clone(),
                Load::Failed {
                    message: "Could not send the request".to_owned(),
                    refreshing: false,
                },
            );
            eprintln!("[issues] could not send the list request");
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.selected = None;
        self.detail = Detail::Empty;
        self.reload(cx);
    }

    fn select(&mut self, row: Row, cx: &mut Context<Self>) {
        let selected = Selected {
            environment: row.environment.clone(),
            entry: row.entry,
        };
        self.selected = Some(selected.clone());
        self.detail = Detail::Loading;
        self.request_detail(selected, false, cx);
        cx.notify();
    }

    fn retry_detail(&mut self, cx: &mut Context<Self>) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        self.detail = Detail::Loading;
        self.request_detail(selected, true, cx);
        cx.notify();
    }

    fn request_detail(&mut self, selected: Selected, refresh: bool, cx: &mut Context<Self>) {
        let target = self
            .targets
            .iter()
            .find(|target| target.environment == selected.environment);
        let Some(target) = target else {
            self.detail = Detail::Failed {
                message: "This issue's environment is no longer available.".to_owned(),
            };
            return;
        };
        if target.access != Access::Ready {
            self.detail = Detail::Failed {
                message: access_message(target.access).to_owned(),
            };
            return;
        }
        let Some(sender) = target.sender.clone() else {
            self.detail = Detail::Failed {
                message: "This environment is not connected.".to_owned(),
            };
            return;
        };
        self.next_token += 1;
        let token = self.next_token;
        self.tokens.insert(token, Request::Detail);
        let mut payload = selected.entry.reference().payload();
        if refresh {
            payload["refresh"] = serde_json::Value::Bool(true);
        }
        if sender
            .try_send(Action::Call {
                token,
                call: Call::IssuesDetail,
                payload,
            })
            .is_err()
        {
            self.tokens.remove(&token);
            self.detail = Detail::Failed {
                message: "Could not send the request".to_owned(),
            };
            eprintln!("[issues] could not send the detail request");
        }
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some(request) = self.tokens.remove(&token) else {
            return;
        };
        match request {
            Request::List(environment) => {
                let load = match event {
                    CallEvent::Progress(_) => {
                        self.tokens.insert(token, Request::List(environment));
                        return;
                    }
                    CallEvent::Done(value) => match List::decode(&value) {
                        Some(list) => Load::Loaded(list),
                        None => Load::Failed {
                            message: "The server sent a list this app cannot read.".to_owned(),
                            refreshing: false,
                        },
                    },
                    CallEvent::Failed(message) => Load::Failed {
                        message,
                        refreshing: false,
                    },
                };
                self.loads.insert(environment, load);
            }
            Request::Detail => {
                self.detail = match event {
                    CallEvent::Progress(_) => {
                        self.tokens.insert(token, Request::Detail);
                        return;
                    }
                    CallEvent::Done(value) => match issue::Detail::decode(&value) {
                        Some(detail) => Detail::Loaded(Box::new(detail)),
                        None => Detail::Failed {
                            message: "The server sent an issue this app cannot read.".to_owned(),
                        },
                    },
                    CallEvent::Failed(message) => Detail::Failed { message },
                };
            }
        }
        cx.notify();
    }

    fn groups(&self) -> (Vec<Group>, Vec<issue::ListError>) {
        let mut groups: Vec<Group> = Vec::new();
        let mut errors = Vec::new();
        for target in &self.targets {
            let Some(Load::Loaded(list)) = self.loads.get(&target.environment) else {
                continue;
            };
            let mut index: HashMap<String, usize> = HashMap::new();
            for (position, group) in groups.iter().enumerate() {
                index.insert(group.key.clone(), position);
            }
            let mut ensure = |groups: &mut Vec<Group>, tracker: &Tracker, host: &str| {
                let key = format!("{} {}", tracker.tracker, host.to_ascii_lowercase());
                if let Some(position) = index.get(&key).copied() {
                    return position;
                }
                let position = groups.len();
                index.insert(key.clone(), position);
                groups.push(Group {
                    key,
                    tracker: tracker.tracker.clone(),
                    host: host.to_owned(),
                    label: tracker_label(&tracker.tracker),
                    project_count: tracker.project_count,
                    configured: tracker.configured,
                    detail: tracker.detail.clone(),
                    scopes: Vec::new(),
                    errors: Vec::new(),
                    rows: Vec::new(),
                });
                position
            };
            for tracker in &list.trackers {
                let position = ensure(&mut groups, tracker, &tracker.host);
                let group = &mut groups[position];
                group.project_count = group.project_count.max(tracker.project_count);
                group.configured |= tracker.configured;
                if group.detail.is_none() {
                    group.detail = tracker.detail.clone();
                }
            }
            for scope in &list.scopes {
                let host = scope.host.clone().unwrap_or_default();
                let position = if host.is_empty() {
                    let existing = groups.iter().position(|group| {
                        group.tracker == scope.tracker
                            && group.host.eq_ignore_ascii_case(
                                list.trackers
                                    .iter()
                                    .find(|tracker| tracker.tracker == scope.tracker)
                                    .map(|tracker| tracker.host.as_str())
                                    .unwrap_or(group.host.as_str()),
                            )
                    });
                    match existing {
                        Some(position) => position,
                        None => {
                            let tracker = Tracker {
                                tracker: scope.tracker.clone(),
                                host: host.clone(),
                                project_count: 1,
                                capabilities: None,
                                configured: true,
                                detail: None,
                            };
                            ensure(&mut groups, &tracker, &host)
                        }
                    }
                } else {
                    let tracker = Tracker {
                        tracker: scope.tracker.clone(),
                        host: host.clone(),
                        project_count: 1,
                        capabilities: None,
                        configured: true,
                        detail: None,
                    };
                    ensure(&mut groups, &tracker, &host)
                };
                let group = &mut groups[position];
                if !group.scopes.contains(&scope.scope) {
                    group.scopes.push(scope.scope.clone());
                }
            }
            for entry in &list.entries {
                let tracker = Tracker {
                    tracker: entry.tracker.clone(),
                    host: entry.host.clone(),
                    project_count: 1,
                    capabilities: None,
                    configured: true,
                    detail: None,
                };
                let position = ensure(&mut groups, &tracker, &entry.host);
                groups[position].rows.push(Row {
                    environment: target.environment.clone(),
                    environment_label: target.label.clone(),
                    entry: entry.clone(),
                });
            }
            for error in &list.errors {
                let key = list
                    .entries
                    .iter()
                    .find(|entry| entry.project_id == error.project_id)
                    .map(|entry| format!("{} {}", entry.tracker, entry.host.to_ascii_lowercase()))
                    .or_else(|| {
                        list.scopes
                            .iter()
                            .find(|scope| scope.project_id == error.project_id)
                            .map(|scope| {
                                let host = scope.host.clone().unwrap_or_else(|| {
                                    list.trackers
                                        .iter()
                                        .find(|tracker| tracker.tracker == scope.tracker)
                                        .map(|tracker| tracker.host.clone())
                                        .unwrap_or_default()
                                });
                                format!("{} {}", scope.tracker, host.to_ascii_lowercase())
                            })
                    });
                match key.and_then(|key| groups.iter().position(|group| group.key == key)) {
                    Some(position) => groups[position].errors.push(error.clone()),
                    None => errors.push(error.clone()),
                }
            }
        }
        let mut seen_urls = HashSet::new();
        for group in &mut groups {
            group
                .rows
                .retain(|row| seen_urls.insert(row.entry.url.clone()));
            group.rows.sort_by_key(|row| {
                std::cmp::Reverse(crate::shell::timestamp_ms(&row.entry.updated_at).unwrap_or(0))
            });
        }
        groups.retain(|group| {
            !group.rows.is_empty()
                || !group.errors.is_empty()
                || !group.scopes.is_empty()
                || group.project_count > 0
        });
        groups.sort_by(|left, right| left.key.cmp(&right.key));
        (groups, errors)
    }

    fn row(&self, row: &Row, show_scope: bool, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, foreground, accent, dark) = (
            theme.muted_foreground,
            theme.foreground,
            theme.accent,
            theme.is_dark(),
        );
        let state = &row.entry.state;
        let tone = if state.category == issue::StateCategory::Open {
            pr_color(PrState::Open, dark).unwrap_or(muted)
        } else if state.completed() {
            pr_color(PrState::Merged, dark).unwrap_or(muted)
        } else {
            pr_color(PrState::Draft, dark).unwrap_or(muted)
        };
        let icon = if state.category == issue::StateCategory::Open {
            Icons::CircleDot
        } else if state.completed() {
            Icons::CircleCheck
        } else {
            Icons::CircleSlash
        };
        let mut meta = vec![row.entry.project_title.clone()];
        if let Some(author) = &row.entry.author {
            meta.push(author.login.clone());
        }
        if show_scope {
            meta.push(row.entry.scope.clone());
        }
        if self.targets.len() > 1 {
            meta.push(row.environment_label.clone());
        }
        if let Some(updated) = crate::shell::timestamp_ms(&row.entry.updated_at) {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_millis() as i64);
            meta.push(format!(
                "updated {}",
                crate::pull_request::relative_age(updated, now)
            ));
        }
        let selected = self.selected.as_ref().is_some_and(|selected| {
            selected.environment == row.environment && selected.entry.url == row.entry.url
        });
        let chosen = row.clone();
        let url = row.entry.url.clone();
        v_flex()
            .id(SharedString::from(format!("issue-row-{index}")))
            .debug_selector(move || format!("issue-row-{index}"))
            .h(px(ROW_HEIGHT))
            .px_4()
            .gap_1()
            .justify_center()
            .cursor_pointer()
            .when(selected, |row| row.bg(accent))
            .hover(move |style| style.bg(accent))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Icon::new(icon)
                            .size(px(14.))
                            .flex_shrink_0()
                            .text_color(tone),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(muted)
                            .child(row.entry.display_key.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_sm()
                            .text_color(foreground)
                            .child(row.entry.title.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("issue-open-{index}")))
                            .debug_selector(move || format!("issue-open-{index}"))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .child(
                                Icon::new(Icons::ExternalLink)
                                    .size(px(14.))
                                    .text_color(muted),
                            )
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                cx.open_url(&url);
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .pl(px(22.))
                    .text_xs()
                    .text_color(muted)
                    .child(div().min_w_0().flex_1().truncate().child(meta.join(" · "))),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.select(chosen.clone(), cx)))
            .into_any_element()
    }

    fn note(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
        div()
            .p_4()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(text.into())
    }

    fn unavailable(
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        retry: bool,
        refreshing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .text_center()
            .child(
                div()
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(Icon::new(Icons::CircleDot).size(px(18.))),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.into()),
            )
            .child(
                div()
                    .max_w(px(384.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(message.into()),
            )
            .when(retry, |column| {
                column.child(
                    div().debug_selector(|| "issues-retry".to_owned()).child(
                        Button::new("issues-retry")
                            .label("Retry")
                            .icon(Icon::new(Icons::RefreshCw))
                            .outline()
                            .small()
                            .disabled(refreshing)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
                )
            })
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.targets.is_empty() {
            return Self::unavailable(
                "Issues unavailable",
                "Update this environment's T3 Code server to browse issues.",
                false,
                false,
                cx,
            );
        }
        let ready: Vec<&Target> = self.ready_targets().collect();
        if ready.is_empty() {
            let access = self
                .targets
                .iter()
                .map(|target| target.access)
                .min_by_key(|access| match access {
                    Access::Denied => 0,
                    Access::Offline => 1,
                    Access::Unknown => 2,
                    Access::Ready => 3,
                })
                .unwrap_or(Access::Offline);
            let message = access_message(access);
            return div()
                .id("issues-permission")
                .debug_selector(|| "issues-permission".to_owned())
                .size_full()
                .child(Self::unavailable(
                    "Issues unavailable",
                    message,
                    false,
                    false,
                    cx,
                ))
                .into_any_element();
        }
        let loading = ready.iter().all(|target| {
            matches!(
                self.loads.get(&target.environment),
                None | Some(Load::Loading)
            )
        });
        if loading {
            return Self::note("Loading issues...", cx).into_any_element();
        }
        let failures: Vec<&Target> = ready
            .iter()
            .copied()
            .filter(|target| {
                matches!(
                    self.loads.get(&target.environment),
                    Some(Load::Failed { .. })
                )
            })
            .collect();
        let all_failed = failures.len() == ready.len();
        if all_failed {
            let message = failures
                .first()
                .and_then(|target| match self.loads.get(&target.environment) {
                    Some(Load::Failed { message, .. }) => Some(message.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| "Could not load issues.".to_owned());
            let refreshing = failures.iter().any(|target| {
                matches!(
                    self.loads.get(&target.environment),
                    Some(Load::Failed {
                        refreshing: true,
                        ..
                    })
                )
            });
            return Self::unavailable("Could not load issues", message, true, refreshing, cx);
        }
        let (groups, global_errors) = self.groups();
        if groups.is_empty() {
            return v_flex()
                .id("issues-empty")
                .debug_selector(|| "issues-empty".to_owned())
                .size_full()
                .items_center()
                .justify_center()
                .gap_1()
                .p_6()
                .text_center()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::MEDIUM)
                        .child("No trackers to read"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Add a project whose remote is on a supported tracker."),
                )
                .into_any_element();
        }
        let mut column = v_flex().size_full().min_h_0();
        if !failures.is_empty() || !global_errors.is_empty() {
            let mut banner = v_flex().px_4().py_2().gap_1();
            for target in &failures {
                if let Some(Load::Failed { message, .. }) = self.loads.get(&target.environment) {
                    banner = banner.child(
                        div()
                            .text_xs()
                            .text_color(super::settings::tokens::Tokens::of(cx).destructive)
                            .child(format!("{}: {message}", target.label)),
                    );
                }
            }
            for error in &global_errors {
                banner = banner.child(
                    div()
                        .text_xs()
                        .text_color(super::settings::tokens::Tokens::of(cx).destructive)
                        .child(format!("{}: {}", error.project_title, error.message)),
                );
            }
            banner = banner.child(
                div().debug_selector(|| "issues-retry".to_owned()).child(
                    Button::new("issues-retry-partial")
                        .label("Retry")
                        .icon(Icon::new(Icons::RefreshCw))
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                ),
            );
            column = column.child(banner);
        }
        let mut row_offset = 0;
        for group in &groups {
            column = column.child(self.group(group, row_offset, cx));
            row_offset += group.rows.len();
        }
        div()
            .id("issues-scroll")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .child(column)
            .into_any_element()
    }

    fn group(&self, group: &Group, row_offset: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let icon = match group.tracker.as_str() {
            "linear" | "jira" => {
                crate::assets::source_control_icon(&format!("tracker-{}", group.tracker), dark)
            }
            _ => crate::assets::source_control_icon(&group.tracker, dark),
        };
        let mark = match icon {
            Some(path) => div()
                .size(px(14.))
                .flex_shrink_0()
                .child(img(path).size_full())
                .into_any_element(),
            None => Icon::new(Icons::CircleDot)
                .size(px(14.))
                .text_color(theme.muted_foreground)
                .into_any_element(),
        };
        let host = if group.label.eq_ignore_ascii_case(&group.host) {
            String::new()
        } else {
            format!(" · {}", group.host)
        };
        let mut section = v_flex().gap_1().pb_3().child(
            h_flex()
                .gap_1p5()
                .px_4()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(mark)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(group.label.clone()),
                )
                .child(div().min_w_0().flex_1().truncate().child(format!(
                    "{host} · {} project{}",
                    group.project_count,
                    if group.project_count == 1 { "" } else { "s" }
                ))),
        );
        if !group.configured {
            section =
                section.child(
                    div()
                        .px_4()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(group.detail.clone().unwrap_or_else(|| {
                            "This tracker cannot be read right now.".to_owned()
                        })),
                );
        }
        for error in &group.errors {
            section = section.child(
                div()
                    .px_4()
                    .text_xs()
                    .text_color(super::settings::tokens::Tokens::of(cx).destructive)
                    .child(format!("{}: {}", error.project_title, error.message)),
            );
        }
        if group.configured && group.rows.is_empty() && group.errors.is_empty() {
            section = section.child(
                div()
                    .id(SharedString::from(format!("issue-empty-{}", group.key)))
                    .debug_selector(|| "issues-group-empty".to_owned())
                    .px_4()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No issues under these filters."),
            );
        }
        if !group.rows.is_empty() {
            let rows = group.rows.clone();
            let key = group.key.clone();
            let show_scope = rows
                .iter()
                .map(|row| row.entry.scope.as_str())
                .collect::<HashSet<_>>()
                .len()
                > 1;
            let scroll = self
                .scrolls
                .get(&key)
                .cloned()
                .unwrap_or_else(UniformListScrollHandle::new);
            let height = rows.len() as f32 * ROW_HEIGHT;
            section = section.child(
                uniform_list(
                    SharedString::from(format!("issue-rows-{key}")),
                    rows.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .map(|index| this.row(&rows[index], show_scope, row_offset + index, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&scroll)
                .h(px(height)),
            );
        }
        section.into_any_element()
    }

    fn detail_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let header = h_flex()
            .h_8()
            .flex_shrink_0()
            .px_2()
            .justify_between()
            .child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Issue"),
            )
            .child(
                ghost_icon_button(
                    "close-issue-detail",
                    Icon::new(IconName::Close).size_4(),
                    "Close".into(),
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.selected = None;
                    this.detail = Detail::Empty;
                    cx.notify();
                })),
            );
        let body = match &self.detail {
            Detail::Empty | Detail::Loading => {
                Self::note("Loading issue...", cx).into_any_element()
            }
            Detail::Failed { message } => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .p_4()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(message.clone()),
                )
                .child(
                    Button::new("issues-detail-retry")
                        .label("Retry")
                        .icon(Icon::new(Icons::RefreshCw))
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.retry_detail(cx))),
                )
                .into_any_element(),
            Detail::Loaded(detail) => {
                let entry = &detail.entry;
                let state = &entry.state;
                let state_tone = if state.category == issue::StateCategory::Open {
                    pr_color(PrState::Open, theme.is_dark()).unwrap_or(theme.muted_foreground)
                } else if state.completed() {
                    pr_color(PrState::Merged, theme.is_dark()).unwrap_or(theme.muted_foreground)
                } else {
                    pr_color(PrState::Draft, theme.is_dark()).unwrap_or(theme.muted_foreground)
                };
                let mut meta = vec![entry.project_title.clone()];
                if let Some(author) = &entry.author {
                    meta.push(author.login.clone());
                }
                meta.push(entry.scope.clone());
                let url = entry.url.clone();
                let mut content = v_flex()
                    .size_full()
                    .min_h_0()
                    .gap_2()
                    .p_4()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(state_tone)
                                    .child(state.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(entry.display_key.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .child(entry.title.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(meta.join(" · ")),
                    )
                    .child(
                        div()
                            .debug_selector(|| "issues-detail-open".to_owned())
                            .child(
                                Button::new("issues-detail-open")
                                    .label(crate::pull_request::open_label(&entry.url))
                                    .icon(Icon::new(Icons::ExternalLink))
                                    .outline()
                                    .small()
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            ),
                    );
                if !detail.body.trim().is_empty() {
                    content = content.child(
                        div()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(detail.body.clone()),
                    );
                }
                for comment in &detail.comments {
                    let who = comment
                        .author
                        .as_ref()
                        .map(|author| author.login.clone())
                        .unwrap_or_else(|| "Unknown".to_owned());
                    content = content.child(
                        v_flex()
                            .gap_1()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                if comment.internal {
                                    format!("{who} · internal note")
                                } else {
                                    who
                                },
                            ))
                            .child(div().text_sm().child(comment.body.clone())),
                    );
                }
                div()
                    .id("issues-detail-scroll")
                    .size_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content)
                    .into_any_element()
            }
        };
        v_flex()
            .w(px(DETAIL_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(border)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

impl Render for IssuesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, foreground, muted) = (theme.border, theme.foreground, theme.muted_foreground);
        let filters = Filter::ALL.into_iter().enumerate().map(|(index, filter)| {
            let selected = filter == self.filter;
            h_flex()
                .id(("issue-filter", index))
                .h_6()
                .px_2()
                .rounded(px(6.))
                .cursor_pointer()
                .text_xs()
                .text_color(if selected { foreground } else { muted })
                .when(selected, |tab| tab.bg(foreground.opacity(0.06)))
                .hover(move |style| style.bg(foreground.opacity(0.06)))
                .child(filter.label())
                .on_click(cx.listener(move |this, _, _, cx| this.set_filter(filter, cx)))
        });
        let strip = h_flex()
            .h(px(40.))
            .flex_shrink_0()
            .px_4()
            .gap_1()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .mr_2()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Issues"),
            )
            .children(filters)
            .child(div().flex_1())
            .child(
                header_icon_button(
                    "refresh-issues",
                    Icons::RefreshCw,
                    "Refresh issues".into(),
                    true,
                    cx,
                )
                .debug_selector(|| "refresh-issues".to_owned())
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            );
        let detail = self.selected.is_some().then(|| self.detail_pane(cx));
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(cx.theme().background)
            .child(strip)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().flex_1().min_w_0().h_full().child(self.list(cx)))
                    .children(detail),
            )
    }
}

fn tracker_label(tracker: &str) -> String {
    match tracker {
        "github" => "GitHub".to_owned(),
        "gitlab" => "GitLab".to_owned(),
        "gitcafe" => "GitCafe".to_owned(),
        "forgejo" => "Forgejo".to_owned(),
        "bitbucket" => "Bitbucket".to_owned(),
        "azure-devops" => "Azure DevOps".to_owned(),
        "linear" => "Linear".to_owned(),
        "jira" => "Jira".to_owned(),
        other => other.to_owned(),
    }
}

fn access_message(access: Access) -> &'static str {
    match access {
        Access::Ready => "This environment is ready.",
        Access::Unknown => "Checking permissions…",
        Access::Denied => "This connection lacks permission to read issues.",
        Access::Offline => "This environment is not connected.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(environment: &str, access: Access) -> Target {
        Target {
            environment: environment.to_owned(),
            label: environment.to_owned(),
            access,
            sender: None,
        }
    }

    fn list() -> List {
        List::decode(&serde_json::json!({
            "viewers": {},
            "trackers": [{
                "tracker": "linear", "host": "linear.app", "projectCount": 1,
                "capabilities": null, "configured": true, "detail": null
            }],
            "entries": [],
            "errors": [],
            "nextCursors": {},
            "scopes": [{"projectId": "p1", "tracker": "linear", "scope": "ENG"}]
        }))
        .unwrap()
    }

    #[test]
    fn a_bound_scope_keeps_its_group_when_no_issue_matches() {
        let page = IssuesPage {
            targets: vec![target("primary", Access::Ready)],
            loads: HashMap::from([("primary".to_owned(), Load::Loaded(list()))]),
            ..IssuesPage::new()
        };
        let (groups, errors) = page.groups();
        assert!(errors.is_empty());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "Linear");
        assert_eq!(groups[0].scopes, vec!["ENG".to_owned()]);
        assert!(groups[0].rows.is_empty());
    }

    #[test]
    fn rows_keep_the_environment_that_owns_their_project() {
        let list = List::decode(&serde_json::json!({
            "viewers": {},
            "trackers": [{
                "tracker": "github", "host": "github.com", "projectCount": 1,
                "capabilities": null, "configured": true, "detail": null
            }],
            "entries": [{
                "tracker": "github", "host": "github.com", "scope": "owner/repo", "key": "7",
                "displayKey": "#7", "title": "A bug", "url": "https://github.com/owner/repo/issues/7",
                "author": null, "state": {"category": "open", "name": "Open"},
                "createdAt": "2026-12-14T10:00:00.000Z",
                "updatedAt": "2026-12-14T11:00:00.000Z", "closedAt": null,
                "assignees": [], "labels": [], "commentCount": 0,
                "projectId": "linked-project", "projectTitle": "Linked"
            }],
            "errors": [], "nextCursors": {},
            "scopes": [{"projectId": "linked-project", "tracker": "github", "host": "github.com", "scope": "owner/repo"}]
        }))
        .unwrap();
        let page = IssuesPage {
            targets: vec![target("linked", Access::Ready)],
            loads: HashMap::from([("linked".to_owned(), Load::Loaded(list))]),
            ..IssuesPage::new()
        };
        let (groups, _) = page.groups();
        assert_eq!(groups[0].rows[0].environment, "linked");
        assert_eq!(groups[0].rows[0].entry.project_id, "linked-project");
    }
}
