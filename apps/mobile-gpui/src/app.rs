use crate::input::{Edited, Submit, TextInput};
use crate::net::{Access, Command, Destination, Owner, Target, Update};
use crate::shell_model::{Project, ThreadRow, relative_time};
use crate::thread::{Entry, Kind};
use crate::{
    compose::Model,
    search::{self, History, Results},
};
use async_channel::Sender;
use gpui::{
    BackGesturePhase, ClickEvent, Context, Entity, Focusable, FontWeight, Render, ScrollHandle,
    SharedString, Window, div, prelude::*, px, rgb,
};
use std::time::{SystemTime, UNIX_EPOCH};

mod messaging;
mod navigation;

const BG: u32 = 0x101622;
const PANEL: u32 = 0x1a2234;
const LINE: u32 = 0x232d44;
const TEXT: u32 = 0xf5f7ff;
const MUTED: u32 = 0x8b96b0;
const ACCENT: u32 = 0x246bfd;
const ERROR: u32 = 0xff7a7a;
const TAB_BAR_HEIGHT: f32 = 56.;

#[derive(Clone, PartialEq)]
enum Status {
    Idle,
    Connecting,
    Connected,
    Failed(String),
}

struct Environment {
    id: Owner,
    base: String,
    status: Status,
    access: Access,
    projects: Vec<Project>,
    rows: Vec<ThreadRow>,
    models: Vec<Model>,
    results: Results,
    search_failed: bool,
    history: History,
}

impl Environment {
    fn new(id: Owner, base: String) -> Self {
        Self {
            id,
            base,
            status: Status::Connecting,
            access: Access::default(),
            projects: vec![],
            rows: vec![],
            models: vec![],
            results: Results::default(),
            search_failed: false,
            history: History::default(),
        }
    }
}

#[derive(Clone, PartialEq)]
enum Screen {
    Connect,
    List,
    Environments,
    Projects,
    Settings,
    ChooseProject,
    New {
        owner: Owner,
        project: String,
    },
    Thread {
        owner: Owner,
        id: String,
        title: String,
    },
}

pub struct App {
    screen: Screen,
    status: Status,
    url: Entity<TextInput>,
    token: Entity<TextInput>,
    next_owner: Owner,
    connecting: Option<Owner>,
    environments: Vec<Environment>,
    filter: Option<Owner>,
    project: Option<String>,
    input: Entity<TextInput>,
    pending: Option<Owner>,
    send_error: Option<String>,
    model: Option<Model>,
    show_models: bool,
    generation: u64,
    search_task: Option<gpui::Task<()>>,
    search: Option<Entity<TextInput>>,
    list_scroll: ScrollHandle,
    transcript: Option<Vec<Entry>>,
    thread_error: Option<String>,
    scroll: ScrollHandle,
    stick: bool,
    commands: Sender<(Owner, Command)>,
}

fn environment_initials(url: &str) -> String {
    let host = url
        .split("://")
        .last()
        .unwrap_or_default()
        .split(['/', ':'])
        .next()
        .unwrap_or_default();
    if host.is_empty() || host == "localhost" || host.starts_with("127.") || host == "::1" {
        return "LO".to_owned();
    }
    host.chars()
        .filter(|c| c.is_alphabetic())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl App {
    pub fn new(
        commands: Sender<(Owner, Command)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let launch_value = |name: &str| {
            if cfg!(test) {
                None
            } else {
                std::env::var(name).ok()
            }
        };
        let url = launch_value("T3CODE_GPUI_SERVER_URL")
            .unwrap_or_else(|| "http://127.0.0.1:16030".into());
        let token = launch_value("T3CODE_GPUI_PAIRING_TOKEN").unwrap_or_default();
        let url = cx.new(|cx| TextInput::new("Server URL", &url, cx));
        let token = cx.new(|cx| TextInput::new("Pairing token", &token, cx));
        for field in [&url, &token] {
            cx.subscribe_in(field, window, |this, _, _: &Submit, window, cx| {
                this.submit_connection(window, cx)
            })
            .detach();
        }
        let auto = launch_value("T3CODE_GPUI_AUTOCONNECT").is_some();
        let mut app = Self {
            screen: Screen::Connect,
            status: Status::Idle,
            url,
            token,
            environments: vec![],
            next_owner: 1,
            connecting: None,
            filter: None,
            project: None,
            input: cx.new(|cx| TextInput::new("Message", "", cx)),
            pending: None,
            send_error: None,
            model: None,
            show_models: false,
            generation: 0,
            search_task: None,
            search: None,
            list_scroll: ScrollHandle::new(),
            transcript: None,
            thread_error: None,
            scroll: ScrollHandle::new(),
            stick: true,
            commands,
        };
        if auto {
            app.submit_connection(window, cx);
        }
        app
    }

    pub fn apply(&mut self, owner: Owner, update: Update, cx: &mut Context<Self>) {
        let Some(env) = self.environments.iter_mut().find(|e| e.id == owner) else {
            return;
        };
        match update {
            Update::Connecting => env.status = Status::Connecting,
            Update::Connected(access) => {
                env.status = Status::Connected;
                env.access = access;
                if self.connecting == Some(owner) {
                    self.connecting = None;
                    self.status = Status::Idle;
                    self.screen = Screen::List;
                    self.filter = Some(owner);
                    self.project = None;
                }
                if self.search.is_some() {
                    self.refresh_search(cx);
                }
            }
            Update::Failed(message) => {
                env.status = Status::Failed(message.clone());
                env.access = Access::default();
                env.models.clear();
                env.results = Results::default();
                env.rows.clear();
                env.projects.clear();
                if matches!(self.screen, Screen::Thread {owner: id,..} if id == owner) {
                    self.transcript = None;
                    self.thread_error = Some(message.clone());
                }
                if self.pending == Some(owner) {
                    self.pending = None;
                    self.send_error =
                        Some("Connection lost. Check the thread before retrying.".into());
                }
                if self.connecting == Some(owner) {
                    self.status = Status::Failed(message);
                }
            }
            Update::Models(models) => env.models = models,
            Update::Sent(result) if self.pending == Some(owner) => {
                self.pending = None;
                match result {
                    Ok(launched) => {
                        if let Some(id) = launched {
                            self.open(owner, id, "New thread".into(), cx);
                        } else {
                            self.reset_input(cx);
                        }
                    }
                    Err(message) => self.send_error = Some(message),
                }
            }
            Update::Sent(_) => return,
            Update::Matches(generation, matches) => {
                if self.generation != generation || self.search.is_none() {
                    return;
                }
                env.search_failed = matches.is_err();
                env.results = matches.unwrap_or_default();
            }
            Update::Threads(projects, rows) => {
                env.projects = projects;
                env.rows = rows;
                if let Screen::Thread {
                    owner: current,
                    id,
                    title,
                } = &mut self.screen
                    && *current == owner
                    && let Some(row) = env.rows.iter().find(|row| row.id == *id)
                {
                    title.clone_from(&row.title);
                }
            }
            Update::Transcript(id, entries) => {
                if matches!(&self.screen, Screen::Thread { owner: current, id: open, .. } if *current == owner && *open == id)
                {
                    let (offset, max) = (self.scroll.offset().y, self.scroll.max_offset().y);
                    self.stick = self.transcript.is_none() || offset <= -max + px(48.);
                    self.transcript = Some(entries);
                    self.thread_error = None;
                }
            }
            Update::ThreadFailed(id, message) => {
                if matches!(&self.screen, Screen::Thread { owner: current, id: open, .. } if *current == owner && *open == id)
                {
                    self.thread_error = Some(message);
                }
            }
        }
        cx.notify();
    }

    fn submit_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.connect(cx);
        if self.status == Status::Connecting {
            self.token.update(cx, |field, cx| field.clear(window, cx));
        }
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let base = self
            .url
            .read(cx)
            .text()
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let token = self.token.read(cx).text().trim().to_owned();
        let Ok(url) = url::Url::parse(&base) else {
            self.status = Status::Failed("Enter an HTTP or HTTPS server URL.".into());
            cx.notify();
            return;
        };
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            self.status = Status::Failed(
                "Use the server URL without credentials or pairing parameters.".into(),
            );
            cx.notify();
            return;
        }
        let base = url.as_str().trim_end_matches('/').to_owned();
        self.cancel_connect();
        if let Some(env) = self.environments.iter().find(|e| e.base == base) {
            self.status = Status::Failed(format!(
                "Already added. Select it in Environments or disconnect it first ({}).",
                env.base
            ));
            cx.notify();
            return;
        }
        let owner = self.next_owner;
        self.next_owner += 1;
        self.environments
            .push(Environment::new(owner, base.clone()));
        self.connecting = Some(owner);
        self.status = Status::Connecting;
        let token = (!token.is_empty()).then_some(token);
        let _ = self
            .commands
            .try_send((owner, Command::Connect(Target { base, token })));
        cx.notify();
    }

    fn cancel_connect(&mut self) {
        if let Some(owner) = self.connecting.take() {
            self.environments.retain(|e| e.id != owner);
            let _ = self.commands.try_send((owner, Command::Disconnect));
        }
    }

    fn open(&mut self, owner: Owner, id: String, title: String, cx: &mut Context<Self>) {
        self.screen = Screen::Thread {
            owner,
            id: id.clone(),
            title,
        };
        self.reset_input(cx);
        self.transcript = None;
        self.thread_error = None;
        self.stick = true;
        let _ = self.commands.try_send((owner, Command::Open(id)));
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        if let Screen::Thread { owner, .. } = self.screen {
            self.transcript = None;
            let _ = self.commands.try_send((owner, Command::Close));
        }
        if self.screen == Screen::Connect {
            self.cancel_connect();
        }
        self.screen = if self.environments.is_empty() {
            Screen::Connect
        } else {
            Screen::List
        };
        cx.notify();
    }

    fn connect_screen(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (text, color) = match &self.status {
            Status::Idle => ("Not connected".to_owned(), MUTED),
            Status::Connecting => ("Connecting...".to_owned(), MUTED),
            Status::Connected => ("Connected".to_owned(), MUTED),
            Status::Failed(message) => (message.clone(), ERROR),
        };
        div()
            .id("connection-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .pt_8()
            .child(
                div()
                    .text_size(px(28.))
                    .font_weight(FontWeight::BOLD)
                    .child("T3 Code"),
            )
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child("Pair with a T3 Code server"),
            )
            .when(
                self.environments
                    .iter()
                    .any(|e| Some(e.id) != self.connecting),
                |d| {
                    d.child(
                        div()
                            .id("cancel-connect")
                            .debug_selector(|| "cancel-connect".into())
                            .py_2()
                            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
                            .child("Cancel"),
                    )
                },
            )
            .child(label("Server URL"))
            .child(self.url.clone())
            .child(label("Pairing token"))
            .child(self.token.clone())
            .child(
                div()
                    .id("connect")
                    .debug_selector(|| "connect".into())
                    .h(px(46.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(rgb(ACCENT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.submit_connection(window, cx)
                    }))
                    .child("Connect"),
            )
            .child(div().text_color(rgb(color)).child(text))
    }

    fn start_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextInput::new("Threads and messages", "", cx));
        cx.subscribe(&input, |this, _, _: &Edited, cx| {
            this.list_scroll.set_offset(Default::default());
            this.refresh_search(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&input, window, |this, _, _: &Submit, window, cx| {
            this.remember_query(cx);
            window.dismiss_virtual_keyboard();
            window.blur(cx);
        })
        .detach();
        window.focus(&input.focus_handle(cx), cx);
        window.request_virtual_keyboard();
        self.search = Some(input);
        cx.notify();
    }

    fn cancel_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.search = None;
        self.refresh_search(cx);
        self.list_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn list_screen(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();

        let query = self
            .search
            .as_ref()
            .map(|input| input.read(cx).text())
            .unwrap_or_default();
        let mut visible = Vec::new();
        for environment in self.scoped() {
            let rows = environment
                .rows
                .iter()
                .filter(|row| self.project.as_ref().is_none_or(|id| *id == row.project_id));
            for (rank, row) in environment
                .results
                .ranked(rows, &query, now)
                .into_iter()
                .enumerate()
            {
                visible.push((rank, environment, row));
            }
        }
        visible.sort_by_key(|(rank, _, row)| {
            (
                if query.is_empty() { 0 } else { *rank },
                std::cmp::Reverse(row.updated_ms),
            )
        });
        let rows: Vec<_> = visible
            .into_iter()
            .enumerate()
            .map(|(index, (_, environment, row))| {
                let owner = environment.id;
                let env = environment_initials(&environment.base);
                let id = row.id.clone();
                let title = row.title.clone();
                let (state_bg, state_fg) = match row.state {
                    Some("Working") => (0x1d3a6e, 0x7fb0ff),
                    Some("Waiting") => (0x4a3a12, 0xf2c14e),
                    Some("Failed") => (0x4a1f24, ERROR),
                    _ => (0x16382a, 0x5fd08e),
                };
                let provider = row
                    .provider
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string());
                div()
                    .id(format!("thread-{owner}-{}", row.id))
                    .debug_selector(|| format!("thread-{owner}-{}", row.id))
                    .mx_4()
                    .py_3()
                    .flex()
                    .gap_3()
                    .when(index > 0, |d| d.border_t_1().border_color(rgb(LINE)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        window.dismiss_virtual_keyboard();
                        window.blur(cx);
                        this.remember_query(cx);
                        this.open(owner, id.clone(), title.clone(), cx);
                    }))
                    .child(
                        div()
                            .mt_0p5()
                            .size(px(32.))
                            .flex_none()
                            .rounded_lg()
                            .bg(rgb(0x2b3f73))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(0xb7c8ff))
                            .child(env),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_start()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .max_h(px(44.))
                                            .overflow_hidden()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(row.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(13.))
                                            .text_color(rgb(MUTED))
                                            .child(relative_time(row.updated_ms, now)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(13.))
                                    .text_color(rgb(MUTED))
                                    .child(div().min_w_0().truncate().child(
                                        if self.filter.is_none() {
                                            format!("{} · {}", environment.base, row.project)
                                        } else {
                                            row.project.clone()
                                        },
                                    ))
                                    .children(row.state.map(|label| {
                                        div()
                                            .flex_none()
                                            .px_2()
                                            .rounded_full()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .bg(rgb(state_bg))
                                            .text_color(rgb(state_fg))
                                            .child(label)
                                    }))
                                    .child(div().flex_1())
                                    .children(row.pinned.then(|| {
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(rgb(ACCENT))
                                            .child("Pin")
                                    }))
                                    .children(provider.map(|letter| {
                                        div()
                                            .flex_none()
                                            .size(px(18.))
                                            .rounded_full()
                                            .bg(rgb(PANEL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::BOLD)
                                            .child(letter)
                                    })),
                            )
                            .when_some(environment.results.snippet(row), |d, snippet| {
                                d.child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(rgb(MUTED))
                                        .truncate()
                                        .child(snippet.to_owned()),
                                )
                            }),
                    )
            })
            .collect();
        let status = self.scoped().find_map(|env| match &env.status {
            Status::Connecting => Some(format!("Reconnecting to {}", env.base)),
            Status::Failed(message) => Some(message.clone()),
            _ if env.search_failed => {
                Some("Message search unavailable. Showing local matches.".into())
            }
            _ => None,
        });
        let empty = if query.trim().is_empty() {
            "No threads yet"
        } else {
            "No matching threads"
        };
        let no_results = rows.is_empty();
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .when_some(self.search.clone(), |d, input| {
                d.on_back_gesture(cx.listener(
                    |this, event: &gpui::BackGestureEvent, window, cx| {
                        if event.phase == BackGesturePhase::Committed {
                            this.cancel_search(window, cx);
                        }
                    },
                ))
                .child(
                    div()
                        .p_4()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(input.clone()))
                        .when(!query.is_empty(), |d| {
                            d.child(
                                div()
                                    .id("clear-search")
                                    .debug_selector(|| "clear-search".into())
                                    .py_3()
                                    .px_1()
                                    .text_color(rgb(MUTED))
                                    .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                                        input.update(cx, |field, cx| field.clear(window, cx));
                                        window.focus(&input.focus_handle(cx), cx);
                                        window.request_virtual_keyboard();
                                    }))
                                    .child("Clear"),
                            )
                        })
                        .child(
                            div()
                                .id("cancel-search")
                                .debug_selector(|| "cancel-search".into())
                                .py_3()
                                .px_1()
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.cancel_search(window, cx);
                                }))
                                .child("Cancel"),
                        ),
                )
            })
            .when(self.search.is_none(), |d| {
                d.child(
                    div()
                        .px_4()
                        .pt_3()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(30.))
                                        .font_weight(FontWeight::BOLD)
                                        .child("T3 Code"),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .rounded_md()
                                        .bg(rgb(PANEL))
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(MUTED))
                                        .child("BETA"),
                                ),
                        )
                        .child(
                            div()
                                .id("find")
                                .debug_selector(|| "find".into())
                                .size(px(44.))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.start_search(window, cx);
                                }))
                                .rounded_full()
                                .bg(rgb(PANEL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child("Find"),
                        ),
                )
                .child(
                    div()
                        .px_4()
                        .py_3()
                        .flex()
                        .gap_2()
                        .child(self.filter_button(false, cx))
                        .child(self.filter_button(true, cx)),
                )
            })
            .when(self.search.is_some() && query.is_empty(), |d| {
                d.child(self.recent(cx))
            })
            .children(status.map(|text| div().px_4().py_2().text_color(rgb(ERROR)).child(text)))
            .child(
                div()
                    .id("threads")
                    .track_scroll(&self.list_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(no_results, |d| {
                        d.child(div().p_4().text_color(rgb(MUTED)).child(empty))
                    })
                    .child(div().h(px(TAB_BAR_HEIGHT + 24.))),
            )
            .child(self.tabs(cx))
    }

    fn thread_screen(
        &mut self,
        owner: Owner,
        title: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let server = self
            .environments
            .iter()
            .find(|e| e.id == owner)
            .map(|e| e.base.clone())
            .unwrap_or_default();
        if self.stick && self.transcript.is_some() {
            self.scroll.scroll_to_bottom();
            self.stick = false;
        }
        let entries = self.transcript.clone().unwrap_or_default();
        let body = entries.iter().map(|entry| match &entry.kind {
            Kind::HtmlRender(reference) => div()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(PANEL))
                .child(div().truncate().child(reference.title.clone()))
                .child(label("HTML preview unavailable on iOS"))
                .into_any_element(),
            Kind::User => div()
                .flex()
                .justify_end()
                .child(
                    div()
                        .max_w(px(300.))
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(rgb(ACCENT))
                        .child(SharedString::from(entry.text.to_string())),
                )
                .into_any_element(),
            Kind::Assistant => div()
                .px_1()
                .child(SharedString::from(entry.text.to_string()))
                .into_any_element(),
            Kind::Work => div()
                .px_1()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .truncate()
                .child(SharedString::from(entry.text.to_string()))
                .into_any_element(),
        });
        let note = match (&self.thread_error, &self.transcript) {
            (Some(error), _) => Some((error.clone(), ERROR)),
            (None, None) => Some(("Loading...".to_owned(), MUTED)),
            (None, Some(entries)) if entries.is_empty() => Some(("No messages".to_owned(), MUTED)),
            _ => None,
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_back_gesture(
                cx.listener(|this, event: &gpui::BackGestureEvent, window, cx| {
                    if event.phase == BackGesturePhase::Committed {
                        this.back(window, cx);
                    }
                }),
            )
            .child(
                div()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("back")
                            .debug_selector(|| "back".into())
                            .px_3()
                            .py_1()
                            .rounded_lg()
                            .bg(rgb(PANEL))
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.back(window, cx)
                                }),
                            )
                            .child("Back"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(server),
                            ),
                    ),
            )
            .child(
                div()
                    .id("transcript")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .p_4()
                            .children(body)
                            .children(
                                note.map(|(text, color)| div().text_color(rgb(color)).child(text)),
                            ),
                    ),
            )
            .child(self.composer(cx))
    }
}

fn label(text: &'static str) -> impl IntoElement {
    div().text_size(px(13.)).text_color(rgb(MUTED)).child(text)
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let insets = window.insets();
        let screen = match &self.screen {
            Screen::Connect => self.connect_screen(cx).into_any_element(),
            Screen::List => self.list_screen(cx).into_any_element(),
            Screen::Thread { owner, title, .. } => {
                let title = title.clone();
                self.thread_screen(*owner, title, cx).into_any_element()
            }
            Screen::New { .. } => self.new_thread_screen(cx).into_any_element(),
            _ => self.navigation_screen(cx).into_any_element(),
        };
        let bottom = insets.safe_area.bottom.max(insets.ime.bottom);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_size(px(15.))
            .pt(insets.safe_area.top)
            .pb(bottom)
            .child(screen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_model::Shell;

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        });
        cx.run_until_parked();
    }

    fn tap(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        draw(cx);
    }

    #[gpui::test]
    fn cancelling_a_second_connection_drops_late_replies(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            App::new(commands, window, cx)
        });
        draw(cx);
        tap(cx, "connect");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Connect(_)))));
        view.update(cx, |app, cx| {
            app.apply(1, Update::Connected(Access::default()), cx)
        });
        draw(cx);
        tap(cx, "settings");
        tap(cx, "add-environment");
        cx.update(|window, cx| {
            view.read(cx).url.clone().update(cx, |input, cx| {
                input.set_text("https://second.test", window, cx)
            });
        });
        draw(cx);
        tap(cx, "connect");
        assert!(
            matches!(calls.try_recv(),Ok((2,Command::Connect(target))) if target.base=="https://second.test" && target.token.is_none())
        );
        tap(cx, "cancel-connect");
        assert!(matches!(calls.try_recv(), Ok((2, Command::Disconnect))));
        view.update(cx, |app, cx| {
            app.apply(2, Update::Connected(Access::default()), cx);
            assert_eq!(app.filter, Some(1));
            assert_eq!(app.environments.len(), 1);
        });
    }

    #[gpui::test]
    fn colliding_ids_search_and_send_on_the_selected_environment(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "projects":[{"id":"p","title":"Project"}],
            "threads":[{"id":"a","projectId":"p","title":"First"}]
        }}));
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            for owner in [1, 2] {
                app.environments.push(Environment::new(
                    owner,
                    format!("https://server-{owner}.test"),
                ));
                app.connecting = Some(owner);
                app.apply(
                    owner,
                    Update::Connected(Access {
                        epoch: 5,
                        read: true,
                        operate: owner == 2,
                    }),
                    cx,
                );
                app.apply(owner, Update::Threads(shell.projects(), shell.rows()), cx);
            }
            app
        });
        draw(cx);
        tap(cx, "filter-environment");
        tap(cx, "all-environments");
        assert!(cx.debug_bounds("thread-1-a").is_some());
        assert!(cx.debug_bounds("thread-2-a").is_some());
        tap(cx, "filter-environment");
        tap(cx, "environment-2");
        tap(cx, "find");
        cx.simulate_input("topic");
        draw(cx);
        cx.read(|app| app.background_executor().clone())
            .advance_clock(std::time::Duration::from_millis(121));
        cx.run_until_parked();
        let Ok((
            2,
            Command::Search {
                generation, query, ..
            },
        )) = calls.try_recv()
        else {
            panic!("scoped search")
        };
        assert_eq!(query, "topic");
        assert!(calls.is_empty());
        let hits = || {
            Results::decode(&serde_json::json!({"matches":[{
                "threadId":"a","projectId":"p","source":"user","snippet":"topic"
            }]}))
        };
        view.update(cx, |app, cx| {
            app.apply(2, Update::Matches(generation - 1, hits()), cx)
        });
        draw(cx);
        assert!(cx.debug_bounds("thread-2-a").is_none());
        view.update(cx, |app, cx| {
            app.apply(2, Update::Matches(generation, hits()), cx)
        });
        draw(cx);
        tap(cx, "thread-2-a");
        assert!(matches!(calls.try_recv(),Ok((2,Command::Open(id))) if id=="a"));
        view.update(cx, |app, cx| {
            app.apply(1, Update::Transcript("a".into(), vec![]), cx)
        });
        draw(cx);
        assert!(cx.debug_bounds("send").is_none());
        view.update(cx, |app, cx| {
            app.apply(2, Update::Transcript("a".into(), vec![]), cx)
        });
        draw(cx);
        tap(cx, "message-input");
        cx.simulate_input("reply");
        draw(cx);
        tap(cx, "send");
        assert!(
            matches!(calls.try_recv(),Ok((2,Command::Send {epoch:5,destination:Destination::Thread(id),text})) if id=="a" && text=="reply")
        );
        view.update(cx, |app, cx| app.apply(1, Update::Sent(Ok(None)), cx));
        draw(cx);
        assert!(cx.debug_bounds("send").is_none());
        view.update(cx, |app, cx| {
            app.apply(2, Update::Sent(Err("Retry".into())), cx)
        });
        draw(cx);
        tap(cx, "send");
        assert!(matches!(calls.try_recv(),Ok((2,Command::Send {text,..})) if text=="reply"));
        view.update(cx, |app, cx| app.apply(2, Update::Sent(Ok(None)), cx));
        draw(cx);
        tap(cx, "send");
        assert!(calls.is_empty());
        tap(cx, "back");
        assert!(matches!(calls.try_recv(), Ok((2, Command::Close))));
        tap(cx, "clear-search");
        tap(cx, "recent-0");
        tap(cx, "cancel-search");
        tap(cx, "settings");
        tap(cx, "clear-history-2");
        tap(cx, "disconnect-2");
        assert!(matches!(calls.try_recv(), Ok((2, Command::Disconnect))));
        view.update(cx, |app, cx| {
            app.apply(2, Update::Threads(shell.projects(), shell.rows()), cx)
        });
        tap(cx, "threads-tab");
        assert!(cx.debug_bounds("thread-2-a").is_none());
        assert!(cx.debug_bounds("thread-1-a").is_some());
        assert!(cx.debug_bounds("new-thread").is_none());
    }

    #[gpui::test]
    fn launch_waits_for_confirmation_and_uses_an_empty_project_and_selected_model(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(320.), px(640.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.connecting = Some(1);
            app.apply(
                1,
                Update::Connected(Access {
                    epoch: 3,
                    read: true,
                    operate: true,
                }),
                cx,
            );
            app.apply(
                1,
                Update::Threads(
                    vec![Project {
                        id: "p".into(),
                        title: "Empty".into(),
                        root: "/fixture".into(),
                        default_model: None,
                    }],
                    vec![],
                ),
                cx,
            );
            app.apply(
                1,
                Update::Models(
                    ["first", "second"]
                        .into_iter()
                        .map(|slug| Model {
                            instance_id: "provider".into(),
                            slug: slug.into(),
                            label: slug.into(),
                        })
                        .collect(),
                ),
                cx,
            );
            app
        });
        draw(cx);
        tap(cx, "new-thread");
        tap(cx, "project-1-p");
        tap(cx, "pick-model");
        tap(cx, "model-1");
        tap(cx, "message-input");
        cx.simulate_input("hello");
        draw(cx);
        tap(cx, "send");
        assert!(
            matches!(calls.try_recv(), Ok((1,Command::Send{epoch:3,destination:Destination::New{project,model},text})) if project=="p" && model.slug=="second" && text=="hello")
        );
        assert!(calls.is_empty());
        view.update(cx, |app, cx| {
            app.apply(1, Update::Sent(Ok(Some("launched".into()))), cx)
        });
        draw(cx);
        assert!(matches!(calls.try_recv(), Ok((1, Command::Open(id))) if id=="launched"));
        assert!(cx.debug_bounds("back").is_some());
    }

    #[gpui::test]
    fn project_navigation_scopes_duplicate_titles_and_settings_returns_to_the_list(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, _calls) = async_channel::unbounded();
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "projects":[{"id":"p","title":"Shared"},{"id":"q","title":"Shared"}],
            "threads":[{"id":"a","projectId":"p","title":"First"},{"id":"b","projectId":"q","title":"Second"}]
        }}));
        let (_, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.connecting = Some(1);
            app.next_owner = 2;
            app.apply(
                1,
                Update::Connected(Access {
                    epoch: 1,
                    read: false,
                    operate: false,
                }),
                cx,
            );
            app.apply(1, Update::Threads(shell.projects(), shell.rows()), cx);
            app
        });
        draw(cx);
        tap(cx, "projects");
        tap(cx, "project-1-q");
        assert!(cx.debug_bounds("thread-1-a").is_none());
        assert!(cx.debug_bounds("thread-1-b").is_some());
        tap(cx, "settings");
        tap(cx, "threads-tab");
        assert!(cx.debug_bounds("thread-1-a").is_none());
        tap(cx, "filter-project");
        tap(cx, "all-projects");
        assert!(cx.debug_bounds("thread-1-a").is_some());
    }

    #[gpui::test]
    fn find_opens_the_matching_thread_and_survives_back_until_cleared(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "threads":[{"id":"a","title":"First"},{"id":"b","title":"Second"}]
        }}));
        let (_, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.connecting = Some(1);
            app.next_owner = 2;
            app.apply(
                1,
                Update::Connected(Access {
                    epoch: 1,
                    read: false,
                    operate: false,
                }),
                cx,
            );
            app.apply(1, Update::Threads(shell.projects(), shell.rows()), cx);
            app
        });
        draw(cx);
        tap(cx, "find");
        cx.simulate_input("sec");
        draw(cx);
        assert!(cx.debug_bounds("thread-1-a").is_none());
        tap(cx, "thread-1-b");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Open(id))) if id == "b"));
        tap(cx, "back");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Close))));
        assert!(cx.debug_bounds("thread-1-a").is_none());
        tap(cx, "clear-search");
        assert!(cx.debug_bounds("thread-1-a").is_some());
        cx.simulate_input("missing");
        draw(cx);
        assert!(cx.debug_bounds("thread-1-b").is_none());
        tap(cx, "cancel-search");
        assert!(cx.debug_bounds("thread-1-b").is_some());
        assert!(cx.debug_bounds("find").is_some());
        assert!(calls.is_empty());
    }
}
