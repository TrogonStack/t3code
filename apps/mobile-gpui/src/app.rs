use crate::input::{Edited, Submit, TextInput};
use crate::net::{Command, Target, Update};
use crate::shell_model::{ThreadRow, matching_threads, relative_time};
use crate::thread::{Entry, Kind};
use async_channel::Sender;
use gpui::{
    BackGesturePhase, ClickEvent, Context, Entity, Focusable, FontWeight, Render, ScrollHandle,
    SharedString, Window, div, prelude::*, px, rgb,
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
    search: Option<Entity<TextInput>>,
    list_scroll: ScrollHandle,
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
    pub fn new(commands: Sender<Command>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        cx.subscribe_in(&url, window, |this, _, _: &Submit, _, cx| this.connect(cx))
            .detach();
        cx.subscribe_in(&token, window, |this, _, _: &Submit, _, cx| {
            this.connect(cx)
        })
        .detach();
        let auto = launch_value("T3CODE_GPUI_AUTOCONNECT").is_some();
        let mut app = Self {
            screen: Screen::Connect,
            status: Status::Idle,
            url,
            token,
            rows: Vec::new(),
            search: None,
            list_scroll: ScrollHandle::new(),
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
        let base = self
            .url
            .read(cx)
            .text()
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let token = self.token.read(cx).text().trim().to_owned();
        if base.is_empty() {
            self.status = Status::Failed("Enter a server URL".into());
            cx.notify();
            return;
        }
        self.status = Status::Connecting;
        let token = (!token.is_empty()).then_some(token);
        let _ = self
            .commands
            .try_send(Command::Connect(Target { base, token }));
        cx.notify();
    }

    fn open(&mut self, row: &ThreadRow, cx: &mut Context<Self>) {
        self.screen = Screen::Thread {
            id: row.id.clone(),
            title: row.title.clone(),
        };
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

    fn start_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextInput::new("Thread or project", "", cx));
        cx.subscribe(&input, |this, _, _: &Edited, cx| {
            this.list_scroll.set_offset(Default::default());
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&input, window, |_, _, _: &Submit, window, cx| {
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
        self.list_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn list_screen(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();
        let env = environment_initials(&self.url.read(cx).text());
        let query = self
            .search
            .as_ref()
            .map(|input| input.read(cx).text())
            .unwrap_or_default();
        let rows: Vec<_> = matching_threads(&self.rows, &query)
            .enumerate()
            .map(|(index, row)| {
                let target = row.clone();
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
                    .id(format!("thread-{}", row.id))
                    .debug_selector(|| format!("thread-{}", row.id))
                    .mx_4()
                    .py_3()
                    .flex()
                    .gap_3()
                    .when(index > 0, |d| d.border_t_1().border_color(rgb(LINE)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        window.dismiss_virtual_keyboard();
                        window.blur(cx);
                        this.open(&target, cx);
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
                            ),
                    )
            })
            .collect();
        let status = match &self.status {
            Status::Connecting => Some("Reconnecting...".to_owned()),
            Status::Failed(message) => Some(message.clone()),
            _ => None,
        };
        let empty = if self.rows.is_empty() {
            "No threads yet"
        } else {
            "No matching threads"
        };
        let no_results = rows.is_empty();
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
                        .child(pill("All environments"))
                        .child(pill("All projects")),
                )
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
                            .debug_selector(|| "back".into())
                            .px_3()
                            .py_1()
                            .rounded_lg()
                            .bg(rgb(PANEL))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx)))
                            .child("Back"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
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
    fn project_navigation_scopes_duplicate_titles_and_settings_returns_to_the_list(cx: &mut gpui::TestAppContext) {
        let (commands, _calls) = async_channel::unbounded();
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "projects":[{"id":"p","title":"Shared"},{"id":"q","title":"Shared"}],
            "threads":[{"id":"a","projectId":"p","title":"First"},{"id":"b","projectId":"q","title":"Second"}]
        }}));
        let (_, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            app.apply(Update::Connected, cx);
            app.apply(Update::Threads(shell.rows()), cx);
            app
        });
        draw(cx);
        tap(cx, "projects");
        tap(cx, "project-1-q");
        assert!(cx.debug_bounds("thread-a").is_none());
        assert!(cx.debug_bounds("thread-b").is_some());
        tap(cx, "settings");
        tap(cx, "threads-tab");
        assert!(cx.debug_bounds("thread-a").is_none());
        tap(cx, "filter-project");
        tap(cx, "all-projects");
        assert!(cx.debug_bounds("thread-a").is_some());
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
            app.apply(Update::Connected, cx);
            app.apply(Update::Threads(shell.rows()), cx);
            app
        });
        draw(cx);
        tap(cx, "find");
        cx.simulate_input("sec");
        draw(cx);
        assert!(cx.debug_bounds("thread-a").is_none());
        tap(cx, "thread-b");
        assert!(matches!(calls.try_recv(), Ok(Command::Open(id)) if id == "b"));
        tap(cx, "back");
        assert!(matches!(calls.try_recv(), Ok(Command::Close)));
        assert!(cx.debug_bounds("thread-a").is_none());
        tap(cx, "clear-search");
        assert!(cx.debug_bounds("thread-a").is_some());
        cx.simulate_input("missing");
        draw(cx);
        assert!(cx.debug_bounds("thread-b").is_none());
        tap(cx, "cancel-search");
        assert!(cx.debug_bounds("thread-b").is_some());
        assert!(cx.debug_bounds("find").is_some());
        assert!(calls.is_empty());
    }
}
