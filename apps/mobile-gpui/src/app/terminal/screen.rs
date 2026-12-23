//! The page: the cells, the keys above the keyboard, and what stands in their place.
use super::surface::{self, Look, Painted};
use super::*;
use crate::app::conversation::HEADER;
use crate::app::files::Notice;
use crate::app::header_actions::Slot;
use crate::app::review::Offline;
use crate::icons;
use crate::terminal_screen::Palette;
use gpui::{AnyElement, Div, FontFeatures, Hsla, Stateful, fill, linear_color_stop};

/// What a key above the keyboard does.
#[derive(Clone, Copy)]
pub(super) enum Key {
    Send(&'static str),
    Hold(Modifier),
    Clear,
}

const KEYS: [(&str, Key); 5] = [
    ("↑", Key::Send("\x1b[A")),
    ("↓", Key::Send("\x1b[B")),
    ("←", Key::Send("\x1b[D")),
    ("→", Key::Send("\x1b[C")),
    ("esc", Key::Send("\x1b")),
];
const MAC: [(&str, Key); 2] = [
    ("cmd", Key::Hold(Modifier::Meta)),
    ("ctrl", Key::Hold(Modifier::Ctrl)),
];
const OTHER: [(&str, Key); 2] = [
    ("ctrl", Key::Hold(Modifier::Ctrl)),
    ("alt", Key::Hold(Modifier::Meta)),
];
const SIGNS: [(&str, Key); 6] = [
    ("tab", Key::Send("\t")),
    ("clear", Key::Clear),
    ("~", Key::Send("~")),
    ("|", Key::Send("|")),
    ("/", Key::Send("/")),
    ("-", Key::Send("-")),
];
const FADE: f32 = 18.;

enum Stand {
    Opening,
    Offline(Offline),
    Note(String, String),
    Cells { operate: bool },
}

fn key(id: impl Into<gpui::ElementId>, label: String, p: appearance::Palette) -> Stateful<Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_none()
        .h(px(44.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(appearance::tint(p.line, 0.7))
        .bg(rgb(p.subtle))
        .active(|d| d.opacity(0.72))
}

/// Darkens the side of the keys that hides more of them. It reads the scroll while painting,
/// because the handle is one layout old before that.
fn fade(keys: gpui::ScrollHandle, bg: u32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (at, most) = (-keys.offset().x, keys.max_offset().x);
            let solid: Hsla = rgb(bg).into();
            let clear = solid.opacity(0.);
            let wide = gpui::size(px(FADE), bounds.size.height);
            let mut side = |origin, from, to| {
                window.paint_quad(fill(
                    Bounds::new(origin, wide),
                    gpui::linear_gradient(
                        90.,
                        linear_color_stop(from, 0.),
                        linear_color_stop(to, 1.),
                    ),
                ));
            };
            if at > px(4.) {
                side(bounds.origin, solid, clear);
            }
            if most - at > px(4.) {
                let end = bounds.top_right() - gpui::point(px(FADE), px(0.));
                side(end, clear, solid);
            }
        },
    )
    .absolute()
    .inset_0()
}

impl App {
    fn terminal_stand(&self) -> Stand {
        let note = |title: &str, detail: String| Stand::Note(self.local(title), detail);
        if matches!(self.thread_page(), Some(thread_state::Page::Missing(_))) {
            return note(
                "Thread unavailable",
                self.local("This terminal route needs an active thread and workspace."),
            );
        }
        let Screen::Thread { owner, .. } = &self.screen else {
            return Stand::Opening;
        };
        let env = self.environments.iter().find(|env| env.id == *owner);
        let Some(env) = env else {
            return Stand::Opening;
        };
        let offline = self.offline(
            env,
            "The terminal will load as soon as the environment is ready.",
            "Reconnect the environment to load the terminal.",
        );
        if self.thread_detail().is_none() {
            return offline.map_or(Stand::Opening, Stand::Offline);
        }
        if self.thread_folder().is_none() {
            return note(
                "Terminal unavailable",
                self.local(
                    "This thread does not have a workspace root yet, so there is nowhere to open a shell.",
                ),
            );
        }
        if let Some(offline) = offline {
            return Stand::Offline(offline);
        }
        let access = &env.access;
        let operate = access.terminal_operate;
        if !access.terminal_read && !operate {
            return note(
                "Terminal access unavailable",
                self.local("This connection does not have permission to view terminals."),
            );
        }
        let Some(session) = &self.terminal.session else {
            return Stand::Opening;
        };
        if session.run.terminal.is_none() {
            return match self.terminal_list() {
                Some(Err(error)) => note("Could not load terminals", self.local(error)),
                Some(Ok(_)) if !operate => note(
                    "No terminal sessions",
                    self.local(
                        "Existing terminals will appear here when another client opens one.",
                    ),
                ),
                _ => note(
                    "Loading terminals",
                    self.local("Reading existing terminal sessions."),
                ),
            };
        }
        let buffer = &session.run.buffer;
        match &buffer.error {
            Some(error) if !operate || buffer.status == session::Status::Error => {
                note("Terminal unavailable", self.local(error))
            }
            _ => Stand::Cells { operate },
        }
    }

    pub(super) fn terminal_look(&self) -> Look {
        let prefs = &self.settings.prefs.appearance;
        let p = prefs.palette();
        let black = if p.light { 0x1f1f21 } else { 0x141415 };
        let ansi = [
            black, 0xff2e3f, 0x0dbe4e, 0xffca00, 0x009fff, 0xc635e4, 0x08c0ef, 0xc6c6c8,
        ]
        .map(surface::color);
        Look {
            font: gpui::Font {
                features: FontFeatures::disable_ligatures(),
                ..gpui::font(prefs.mono())
            },
            size: prefs.terminal_size(),
            palette: Palette {
                foreground: surface::color(p.text),
                background: surface::color(p.bg),
                ansi: std::array::from_fn(|at| ansi[at % ansi.len()]),
            },
            cursor: prefs.terminal_cursor(),
        }
    }

    fn terminal_cells(&mut self, operate: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = self.terminal_look();
        let label = self.local("Terminal");
        let Some(session) = &mut self.terminal.session else {
            return div().into_any_element();
        };
        let run = &mut session.run;
        if run
            .painted
            .as_ref()
            .is_none_or(|painted| painted.look != look)
        {
            let rows = run.buffer.rows(&look.palette);
            let shape = run.buffer.cursor_shape();
            run.painted = Some(Rc::new(Painted::new(look, rows, shape)));
        }
        let painted = run.painted.clone();
        let (area, fitted) = (session.area.clone(), run.buffer.fitted());
        let app = cx.weak_entity();
        let cells = gpui::canvas(
            move |bounds, window, cx| {
                area.set(bounds);
                let grid = painted
                    .as_ref()
                    .and_then(|painted| painted.look.cell(window).fit(bounds.size));
                if let Some(grid) = grid.filter(|grid| Some(*grid) != fitted) {
                    let app = app.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = app.update(cx, |app, cx| app.fit_terminal(grid, cx));
                    });
                }
                (painted, window.insert_hitbox(bounds, Default::default()))
            },
            {
                let app = cx.weak_entity();
                move |bounds, (painted, hit): (Option<Rc<Painted>>, gpui::Hitbox), window, cx| {
                    if let Some(painted) = painted {
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            painted.paint(bounds, window, cx)
                        });
                    }
                    window.on_mouse_event(
                        move |event: &gpui::LongPressEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Bubble
                                && event.phase == TouchPhase::Started
                                && hit.is_hovered_at(event.start_position, window)
                            {
                                window.prevent_default();
                                let at = event.start_position;
                                let _ = app.update(cx, |app, _| app.hold_terminal(at));
                            }
                        },
                    );
                }
            },
        )
        .size_full();
        div()
            .id("terminal-cells")
            .debug_selector(|| "terminal-cells".into())
            .role(gpui::Role::Terminal)
            .aria_label(label)
            .flex_1()
            .min_h_0()
            .w_full()
            .when(operate, |d| {
                d.on_click(cx.listener(|app, _, _, _| app.show_terminal_keyboard()))
            })
            .child(cells)
            .into_any_element()
    }

    fn show_terminal_keyboard(&self) {
        let field = self
            .terminal
            .session
            .as_ref()
            .and_then(|s| s.field.as_ref());
        if let Some(field) = field {
            field.focus(true);
        }
    }

    /// A finger that rests on the cells offers their text.
    fn hold_terminal(&self, at: gpui::Point<Pixels>) {
        let Some(session) = &self.terminal.session else {
            return;
        };
        let Some(field) = &session.field else { return };
        let prefs = &self.settings.prefs.appearance;
        let text = session.run.buffer.visible();
        crate::phone::selection_tick();
        field.menu(input::Menu {
            at,
            text: Some(text.as_str()).filter(|text| !text.trim().is_empty()),
            family: prefs.mono(),
            size: prefs.terminal_size().max(14.),
            light: prefs.is_light(),
            labels: [
                self.local("Select Text"),
                self.local("Terminal text"),
                self.local("Copy All"),
                self.local("Terminal output"),
            ],
        });
    }

    pub(super) fn press_terminal_key(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        if let Key::Hold(modifier) = key {
            session.modifier = (session.modifier != Some(modifier)).then_some(modifier);
            return cx.notify();
        }
        if let Some(field) = &session.field {
            field.reset();
        }
        match key {
            Key::Send(data) => self.type_terminal(data.to_owned(), cx),
            Key::Clear => self.clear_terminal(cx),
            Key::Hold(_) => {}
        }
    }

    fn terminal_keys(&self, p: appearance::Palette, cx: &Context<Self>) -> Option<Div> {
        let session = self.terminal.session.as_ref()?;
        let modifiers = if self.terminal_mac() { MAC } else { OTHER };
        let keys = KEYS.into_iter().chain(modifiers).chain(SIGNS);
        let keys = keys.map(|(name, what)| {
            let on = matches!(what, Key::Hold(modifier) if session.modifier == Some(modifier));
            let label = match what {
                Key::Send(_) => name.to_owned(),
                _ => name.to_uppercase(),
            };
            let multi = name.chars().count() > 1;
            key(name, name.to_owned(), p)
                .debug_selector(move || format!("terminal-key-{name}"))
                .when(matches!(what, Key::Hold(_)), |d| d.aria_selected(on))
                .min_w(px(if multi { 56. } else { 44. }))
                .max_w(px(120.))
                .px(px(12.25))
                .text_size(px(14.))
                .line_height(px(19.))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(if on { p.on_primary } else { p.text }))
                .when(on, |d| d.bg(rgb(p.accent)).border_color(rgb(p.accent)))
                .child(label)
                .on_click(cx.listener(move |app, _, _, cx| app.press_terminal_key(what, cx)))
        });
        let round = |id: &'static str, label: &str, icon| {
            key(id, self.local(label), p)
                .debug_selector(move || id.into())
                .w(px(44.))
                .child(icons::feed(icon, 16., p.text))
        };
        Some(
            div()
                .debug_selector(|| "terminal-keys".into())
                .flex_none()
                .w_full()
                .border_t_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.bg))
                .px(px(8.))
                .py(px(4.))
                .flex()
                .items_center()
                .gap(px(5.25))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id("terminal-key-row")
                                .w_full()
                                .overflow_x_scroll()
                                .restrict_scroll_to_axis()
                                .track_scroll(&session.keys)
                                .flex()
                                .gap(px(8.))
                                .pr(px(2.))
                                .children(keys),
                        )
                        .child(fade(session.keys.clone(), p.bg)),
                )
                .child(
                    round("terminal-paste", "Paste", "doc.on.clipboard").on_click(cx.listener(
                        |app, _, _, cx| {
                            let session = app.terminal.session.as_ref();
                            if let Some(field) = session.and_then(|s| s.field.as_ref()) {
                                field.reset();
                            }
                            app.paste_clipboard(cx);
                        },
                    )),
                )
                .child(
                    round(
                        "terminal-hide-keyboard",
                        "Dismiss keyboard",
                        "keyboard.chevron.compact.down",
                    )
                    .on_click(cx.listener(|app, _, _, _| {
                        let session = app.terminal.session.as_ref();
                        if let Some(field) = session.and_then(|s| s.field.as_ref()) {
                            field.focus(false);
                        }
                    })),
                ),
        )
    }

    fn keyboard_button(
        &self,
        p: appearance::Palette,
        glass: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .id("terminal-show-keyboard")
            .debug_selector(|| "terminal-show-keyboard".into())
            .role(gpui::Role::Button)
            .aria_label(self.local("Show keyboard"))
            .absolute()
            .right(px(16.))
            .bottom(px(16.))
            .size(px(48.))
            .rounded_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .active(|d| d.opacity(0.72))
            .map(|d| {
                if glass {
                    d.child(
                        glass::Layer::Keyboard {
                            light: p.light,
                            tint: p.text,
                        }
                        .element(),
                    )
                } else {
                    d.bg(rgb(p.bg)).child(icons::feed("keyboard", 20., p.text))
                }
            })
            .on_click(cx.listener(|app, _, _, _| app.show_terminal_keyboard()))
            .into_any_element()
    }

    pub(in crate::app) fn terminal_screen(
        &mut self,
        glass: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let top = motion::safe_area(window, cx).top + px(HEADER);
        let below = motion::bottom_inset(window, cx);
        let session = self.terminal.session.as_ref();
        if session.is_some_and(|session| session.run.ended) {
            cx.defer_in(window, |app, window, cx| {
                let session = app.terminal.session.as_ref();
                if session.is_some_and(|s| s.run.ended) && app.face() == Screen::Terminal {
                    app.back(window, cx);
                }
            });
        }
        let keyboard = session.is_some_and(|session| session.keyboard);
        let body: AnyElement = match self.terminal_stand() {
            Stand::Opening => self
                .notice_view(Notice::Loading("Opening terminal…"), cx)
                .into_any_element(),
            Stand::Offline(offline) => self.offline_view(offline, cx).into_any_element(),
            Stand::Note(title, detail) => div()
                .debug_selector(|| "terminal-note".into())
                .rounded(px(22.))
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.card))
                .p(px(17.5))
                .child(
                    div()
                        .text_size(px(18.))
                        .line_height(px(23.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(p.text))
                        .child(title),
                )
                .child(
                    div()
                        .mt(px(7.))
                        .text_size(px(14.))
                        .line_height(px(22.75))
                        .text_color(rgb(p.muted))
                        .child(detail),
                )
                .into_any_element(),
            Stand::Cells { operate } => {
                let cells = self.terminal_cells(operate, cx);
                let typing = keyboard && operate;
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(cells)
                    .map(|d| {
                        if typing {
                            return d
                                .children(self.terminal_keys(p, cx))
                                .child(div().flex_none().w_full().h(below));
                        }
                        d.child(
                            div()
                                .id("terminal-attach")
                                .debug_selector(|| "terminal-attach".into())
                                .role(gpui::Role::Button)
                                .flex_none()
                                .w_full()
                                .min_h(px(44.))
                                .px(px(14.))
                                .pt(px(7.))
                                .pb(px(8.) + below)
                                .text_size(px(16.))
                                .line_height(px(23.))
                                .text_color(rgb(p.text))
                                .child(self.local("Attach visible output"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.capture_terminal(window, cx);
                                })),
                        )
                    })
                    .when(operate && !keyboard, |d| {
                        d.child(self.keyboard_button(p, glass, cx))
                    })
                    .into_any_element()
            }
        };
        let env = self.thread_env();
        let ready = env.is_some_and(|env| env.status == Status::Connected);
        let slots = if ready {
            vec![Slot::TerminalOptions]
        } else {
            vec![]
        };
        let project = self
            .thread_detail()
            .map(|detail| detail.facts.project_title.clone())
            .unwrap_or_default();
        div()
            .debug_selector(|| "terminal-screen".into())
            .relative()
            .size_full()
            .bg(rgb(p.bg))
            .pt(top)
            .child(queue_sheet::touches(cx, App::pan_terminal))
            .child(body)
            .child(self.bar(
                ("Back", self.local("Terminal")),
                (project, false),
                (top, false),
                self.capsule(slots, glass, cx),
                glass,
                cx,
            ))
    }
}
