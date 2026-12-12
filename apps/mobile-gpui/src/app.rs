use crate::input::{Submit, TextInput};
use crate::net::{Command, Target, Update};
use crate::shell_model::{ThreadRow, relative_time};
use crate::thread::{Entry, Kind};
use async_channel::Sender;
use gpui::{
    BackGesturePhase, ClickEvent, Context, Entity, FontWeight, Render, ScrollHandle, SharedString,
    Window, div, prelude::*, px, rgb,
};
use std::time::{SystemTime, UNIX_EPOCH};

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

enum Screen {
    Connect,
    List,
    Thread { id: String, title: String },
}

pub struct App {
    screen: Screen,
    status: Status,
    url: Entity<TextInput>,
    token: Entity<TextInput>,
    rows: Vec<ThreadRow>,
    transcript: Option<Vec<Entry>>,
    thread_error: Option<String>,
    scroll: ScrollHandle,
    stick: bool,
    commands: Sender<Command>,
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
    host.chars().filter(|c| c.is_alphabetic()).take(2).collect::<String>().to_uppercase()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl App {
    pub fn new(commands: Sender<Command>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = std::env::var("T3CODE_GPUI_SERVER_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:16030".into());
        let token = std::env::var("T3CODE_GPUI_PAIRING_TOKEN").unwrap_or_default();
        let url = cx.new(|cx| TextInput::new("Server URL", &url, cx));
        let token = cx.new(|cx| TextInput::new("Pairing token", &token, cx));
        cx.subscribe_in(&url, window, |this, _, _: &Submit, _, cx| this.connect(cx)).detach();
        cx.subscribe_in(&token, window, |this, _, _: &Submit, _, cx| this.connect(cx)).detach();
        let auto = std::env::var("T3CODE_GPUI_AUTOCONNECT").is_ok();
        let mut app = Self {
            screen: Screen::Connect,
            status: Status::Idle,
            url,
            token,
            rows: Vec::new(),
            transcript: None,
            thread_error: None,
            scroll: ScrollHandle::new(),
            stick: true,
            commands,
        };
        if auto {
            app.connect(cx);
        }
        app
    }

    pub fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Connecting => self.status = Status::Connecting,
            Update::Connected => {
                self.status = Status::Connected;
                if matches!(self.screen, Screen::Connect) {
                    self.screen = Screen::List;
                }
            }
            Update::Failed(message) => self.status = Status::Failed(message),
            Update::Threads(rows) => self.rows = rows,
            Update::Transcript(id, entries) => {
                if matches!(&self.screen, Screen::Thread { id: open, .. } if *open == id) {
                    let (offset, max) = (self.scroll.offset().y, self.scroll.max_offset().y);
                    self.stick = self.transcript.is_none() || offset <= -max + px(48.);
                    self.transcript = Some(entries);
                    self.thread_error = None;
                }
            }
            Update::ThreadFailed(id, message) => {
                if matches!(&self.screen, Screen::Thread { id: open, .. } if *open == id) {
                    self.thread_error = Some(message);
                }
            }
        }
        cx.notify();
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let base = self.url.read(cx).text().trim().trim_end_matches('/').to_owned();
        let token = self.token.read(cx).text().trim().to_owned();
        if base.is_empty() {
            self.status = Status::Failed("Enter a server URL".into());
            cx.notify();
            return;
        }
        self.status = Status::Connecting;
        let token = (!token.is_empty()).then_some(token);
        let _ = self.commands.try_send(Command::Connect(Target { base, token }));
        cx.notify();
    }

    fn open(&mut self, row: &ThreadRow, cx: &mut Context<Self>) {
        self.screen = Screen::Thread { id: row.id.clone(), title: row.title.clone() };
        self.transcript = None;
        self.thread_error = None;
        self.stick = true;
        let _ = self.commands.try_send(Command::Open(row.id.clone()));
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if matches!(self.screen, Screen::Thread { .. }) {
            self.screen = Screen::List;
            self.transcript = None;
            let _ = self.commands.try_send(Command::Close);
            cx.notify();
        }
    }

    fn connect_screen(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (text, color) = match &self.status {
            Status::Idle => ("Not connected".to_owned(), MUTED),
            Status::Connecting => ("Connecting...".to_owned(), MUTED),
            Status::Connected => ("Connected".to_owned(), MUTED),
            Status::Failed(message) => (message.clone(), ERROR),
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .pt_8()
            .child(div().text_size(px(28.)).font_weight(FontWeight::BOLD).child("T3 Code"))
            .child(div().text_color(rgb(MUTED)).child("Pair with a T3 Code server"))
            .child(label("Server URL"))
            .child(self.url.clone())
            .child(label("Pairing token"))
            .child(self.token.clone())
            .child(
                div()
                    .id("connect")
                    .h(px(46.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(rgb(ACCENT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.connect(cx)))
                    .child("Connect"),
            )
            .child(div().text_color(rgb(color)).child(text))
    }

    fn list_screen(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();
        let env = environment_initials(&self.url.read(cx).text());
        let last = self.rows.len().saturating_sub(1);
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let target = row.clone();
                let (state_bg, state_fg) = match row.state {
                    Some("Working") => (0x1d3a6e, 0x7fb0ff),
                    Some("Waiting") => (0x4a3a12, 0xf2c14e),
                    Some("Failed") => (0x4a1f24, ERROR),
                    _ => (0x16382a, 0x5fd08e),
                };
                let provider = row.provider.chars().next().map(|c| c.to_uppercase().to_string());
                div()
                    .id(("thread", index))
                    .mx_4()
                    .py_3()
                    .flex()
                    .gap_3()
                    .when(index != last, |d| d.border_b_1().border_color(rgb(LINE)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open(&target, cx)))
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
                            .child(env.clone()),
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
                                    .child(div().min_w_0().truncate().child(row.project.clone()))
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
                                        div().flex_none().text_size(px(12.)).text_color(rgb(ACCENT)).child("Pin")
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
                            ),
                    )
            })
            .collect();
        let status = match &self.status {
            Status::Connecting => Some("Reconnecting...".to_owned()),
            Status::Failed(message) => Some(message.clone()),
            _ => None,
        };
        let pill = |label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_3()
                .py_1()
                .rounded_full()
                .bg(rgb(PANEL))
                .text_size(px(13.))
                .child(label)
                .child(div().text_size(px(10.)).text_color(rgb(MUTED)).child("v"))
        };
        let slot = |label: &'static str, active: bool| {
            div()
                .flex_1()
                .flex()
                .justify_center()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if active { TEXT } else { MUTED }))
                .child(label)
        };
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .child(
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
                            .child(div().text_size(px(30.)).font_weight(FontWeight::BOLD).child("T3 Code"))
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
                            .size(px(38.))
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
                    .child(pill("All environments"))
                    .child(pill("All projects")),
            )
            .children(status.map(|text| div().px_4().py_2().text_color(rgb(ERROR)).child(text)))
            .child(
                div()
                    .id("threads")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(self.rows.is_empty(), |d| {
                        d.child(div().p_4().text_color(rgb(MUTED)).child("No threads yet"))
                    })
                    .child(div().h(px(TAB_BAR_HEIGHT + 24.))),
            )
            .child(
                div()
                    .absolute()
                    .left_4()
                    .right_4()
                    .bottom_3()
                    .h(px(TAB_BAR_HEIGHT))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .px_3()
                            .rounded_full()
                            .bg(rgb(PANEL))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(slot("Threads", true))
                            .child(slot("Projects", false))
                            .child(slot("Settings", false)),
                    )
                    .child(
                        div()
                            .size(px(TAB_BAR_HEIGHT))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(28.))
                            .font_weight(FontWeight::BOLD)
                            .child("+"),
                    ),
            )
    }

    fn thread_screen(&mut self, title: String, cx: &mut Context<Self>) -> impl IntoElement {
        if self.stick && self.transcript.is_some() {
            self.scroll.scroll_to_bottom();
            self.stick = false;
        }
        let entries = self.transcript.clone().unwrap_or_default();
        let body = entries.iter().map(|entry| match entry.kind {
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
            .on_back_gesture(cx.listener(|this, event: &gpui::BackGestureEvent, _, cx| {
                if event.phase == BackGesturePhase::Committed {
                    this.back(cx);
                }
            }))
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
                            .px_3()
                            .py_1()
                            .rounded_lg()
                            .bg(rgb(PANEL))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx)))
                            .child("Back"),
                    )
                    .child(div().flex_1().truncate().font_weight(FontWeight::SEMIBOLD).child(title)),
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
                            .children(note.map(|(text, color)| div().text_color(rgb(color)).child(text))),
                    ),
            )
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
            Screen::Thread { title, .. } => {
                let title = title.clone();
                self.thread_screen(title, cx).into_any_element()
            }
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
