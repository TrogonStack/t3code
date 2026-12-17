use super::*;
use crate::shell_model::{PullRequestBadge, PullRequestState};
use gpui::{Div, TouchPhase, canvas, linear_color_stop, linear_gradient, relative};
use serde::{Deserialize, Serialize};
mod rows;

pub(super) fn register_fonts(_cx: &mut Context<App>) {
    #[cfg(not(test))]
    {
        use std::borrow::Cow;
        let _ = _cx.text_system().add_fonts(vec![
            Cow::Borrowed(include_bytes!(
                "../../../mobile-nitro/src/assets/fonts/DMSans_400Regular.ttf"
            )),
            Cow::Borrowed(include_bytes!(
                "../../../mobile-nitro/src/assets/fonts/DMSans_500Medium.ttf"
            )),
            Cow::Borrowed(include_bytes!(
                "../../../mobile-nitro/src/assets/fonts/DMSans_700Bold.ttf"
            )),
            Cow::Borrowed(include_bytes!(
                "../../../mobile/assets/fonts/MesloLGS-NF-Regular.ttf"
            )),
            Cow::Borrowed(include_bytes!(
                "../../../mobile/assets/fonts/MesloLGS-NF-Bold.ttf"
            )),
        ]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    System,
    Light,
    Dark,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Theme {
    Code,
    Chat,
    Grove,
    Ocean,
    Ember,
    Iris,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Tools {
    All,
    Failed,
    Hidden,
    Zen,
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) bg: u32,
    pub(super) card: u32,
    pub(super) panel: u32,
    pub(super) text: u32,
    pub(super) muted: u32,
    pub(super) line: u32,
    pub(super) accent: u32,
    tertiary: u32,
    warning: u32,
    danger: u32,
    orb: u32,
}

impl Theme {
    // Native sRGB values from getMobileThemeVariables and getMobileThemePreviewColors.
    fn colors(self, light: bool) -> Palette {
        let [bg, panel, text, muted, line, accent, orb] = match (self, light) {
            (Self::Code, true) => [
                0xfcfcfc, 0xf4f4f5, 0x27272a, 0x6f6f79, 0xe4e4e7, 0x1b4ed8, 0x4f46e5,
            ],
            (Self::Code, false) => [
                0x0a0a0a, 0x1a1b1b, 0xf5f5f5, 0x838383, 0x191919, 0x346bf1, 0x8b9cff,
            ],
            (Self::Chat, true) => [
                0xfdf7fd, 0xf3e6f5, 0x501854, 0x8d1255, 0xeee1ed, 0xdb2777, 0xdb2777,
            ],
            (Self::Chat, false) => [
                0x1f1a24, 0x29232d, 0xf9f8fb, 0xe7d0dd, 0x27242c, 0xa3004c, 0xa3004c,
            ],
            (Self::Grove, true) => [
                0xf3f7f4, 0xe6f0ea, 0x241523, 0x6d686e, 0xcbd5d1, 0x8f6410, 0x1b7d50,
            ],
            (Self::Grove, false) => [
                0x1b2821, 0x253e31, 0xfffaff, 0xacb2b0, 0x415f4f, 0xe3b34e, 0x69d69a,
            ],
            (Self::Ocean, true) => [
                0xf5f7f8, 0xe8eff4, 0x241523, 0x6f6873, 0xcdd4dc, 0x0a6f75, 0x2672af,
            ],
            (Self::Ocean, false) => [
                0x17212b, 0x233544, 0xfffaff, 0xa2a7b0, 0x405567, 0x5bd0d6, 0x70b9ee,
            ],
            (Self::Ember, true) => [
                0xf9f7f5, 0xf4ede9, 0x241523, 0x73686e, 0xddd2ce, 0xb23535, 0xae552a,
            ],
            (Self::Ember, false) => [
                0x291e1a, 0x432e23, 0xfffaff, 0xafa5a2, 0x664c3f, 0xf78a7a, 0xf09a64,
            ],
            (Self::Iris, true) => [
                0xf8f7f9, 0xf0edf6, 0x241523, 0x716773, 0xd6d1de, 0xa82c87, 0x7253b9,
            ],
            (Self::Iris, false) => [
                0x1d1929, 0x2d2643, 0xfffaff, 0xa19cab, 0x4d4366, 0xf099d8, 0x9d7df2,
            ],
        };
        let [tertiary, warning, danger] = match (self, light) {
            (Self::Code, true) => [0x71717b, 0xbb4d00, 0xc10007],
            (Self::Code, false) => [0x818181, 0xffb900, 0xff6467],
            (Self::Chat, true) => [0xac1668, 0xb05109, 0x9d174d],
            (Self::Chat, false) => [0xe7d0dd, 0xfbbf24, 0xfbd0e8],
            (Self::Grove, true) => [0x746c73, 0xb64a00, 0xc10007],
            (Self::Grove, false) => [0x919595, 0xffb900, 0xff6668],
            (Self::Ocean, true) => [0x746c75, 0xb74b00, 0xc10007],
            (Self::Ocean, false) => [0x8d8f97, 0xffb900, 0xff6467],
            (Self::Ember, true) => [0x766c74, 0xb84b00, 0xc10007],
            (Self::Ember, false) => [0x968e8f, 0xffb900, 0xff6467],
            (Self::Iris, true) => [0x766c76, 0xb84b00, 0xc10007],
            (Self::Iris, false) => [0x8e8a95, 0xffb900, 0xff6467],
        };
        Palette {
            tertiary,
            warning,
            danger,
            bg,
            card: match (self, light) {
                (Self::Code, true) => 0xffffff,
                (Self::Code, false) => 0x111111,
                (Self::Chat, true) => 0xfaf3fb,
                (Self::Chat, false) => panel,
                _ => bg,
            },
            panel,
            text,
            muted,
            line,
            accent,
            orb,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Field {
    Icon,
    Title,
    Time,
    Environment,
    Space,
    PullRequest,
    Provider,
    Project,
    Branch,
    Issues,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Layout {
    lanes: [Vec<Field>; 4],
    equal: bool,
    wrap: bool,
    short_host: bool,
    short_branch: bool,
}

impl Default for Layout {
    fn default() -> Self {
        use Field::*;
        Self {
            lanes: [
                vec![Icon, Title, Time],
                vec![],
                vec![Environment, Space, PullRequest, Provider],
                vec![Project, Branch, Issues],
            ],
            equal: true,
            wrap: true,
            short_host: false,
            short_branch: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    mode: Mode,
    light: Theme,
    dark: Theme,
    size: u8,
    dm_sans: bool,
    meslo: bool,
    math: bool,
    word_break: bool,
    terminal: Option<u8>,
    code: Option<u8>,
    tools: Tools,
    layout: Layout,
    #[serde(skip)]
    system_light: bool,
    #[serde(skip)]
    multiple: bool,
    #[serde(skip)]
    sample: usize,
    #[serde(skip)]
    moving: Option<(usize, usize)>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            mode: Mode::System,
            light: Theme::Code,
            dark: Theme::Code,
            size: 16,
            dm_sans: false,
            meslo: false,
            math: false,
            word_break: true,
            terminal: None,
            code: None,
            tools: Tools::All,
            layout: Layout::default(),
            system_light: false,
            multiple: false,
            sample: 0,
            moving: None,
        }
    }
}

impl Preferences {
    pub(super) fn set_system_light(&mut self, light: bool) {
        self.system_light = light
    }
    pub(super) fn is_light(&self) -> bool {
        self.mode == Mode::Light || (self.mode == Mode::System && self.system_light)
    }
    pub(super) fn palette(&self) -> Palette {
        if self.is_light() {
            self.light.colors(true)
        } else {
            self.dark.colors(false)
        }
    }
    pub(super) fn text_size(&self) -> f32 {
        self.size.clamp(11, 22) as f32
    }
    pub(super) fn font(&self) -> &'static str {
        if self.dm_sans {
            "DM Sans"
        } else {
            ".SystemUIFont"
        }
    }
    fn mono(&self) -> &'static str {
        if self.meslo { "MesloLGS NF" } else { "Menlo" }
    }
    pub(super) fn shows_work(&self, _text: &str) -> bool {
        // Work entries currently carry only a label. Unknown outcomes must stay visible under Hide successful.
        matches!(self.tools, Tools::All | Tools::Failed)
    }
    fn move_field(&mut self, to: usize) {
        let Some((lane, index)) = self.moving.take() else {
            return;
        };
        let item = self.layout.lanes[lane].remove(index);
        if to != 3 || item != Field::Space {
            self.layout.lanes[to].push(item);
        }
    }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0().flex_none()
}
fn row() -> Div {
    div().flex().items_center().min_w_0().flex_none()
}
fn panel(p: Palette) -> Div {
    column()
        .bg(rgb(p.panel))
        .rounded(px(22.))
        .px_3()
        .overflow_hidden()
}
fn caption(p: Palette, s: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(p.muted))
        .child(s.into())
}
fn section(p: Palette, title: &'static str, content: Div) -> Div {
    column()
        .gap_2()
        .child(caption(p, title).px_1())
        .child(content)
}
fn button(id: impl Into<String>) -> gpui::Stateful<Div> {
    let id = id.into();
    row()
        .id(id.clone())
        .debug_selector(move || id)
        .role(gpui::Role::Button)
        .min_h(px(44.))
        .gap_2()
}
fn toggle(
    p: Palette,
    id: &'static str,
    label: impl IntoElement,
    enabled: bool,
) -> gpui::Stateful<Div> {
    button(id)
        .role(gpui::Role::Switch)
        .aria_toggled(enabled.into())
        .justify_between()
        .child(label)
        .child(
            row()
                .w(px(54.))
                .h(px(26.))
                .rounded_full()
                .bg(rgb(if enabled { p.accent } else { 0x56565b }))
                .px(px(2.))
                .when(enabled, |d| d.justify_end())
                .child(div().w(px(32.)).h(px(22.)).rounded_full().bg(rgb(0xffffff))),
        )
}

fn handset(mode: Mode) -> Div {
    let mut phone = column()
        .w(px(38.))
        .h(px(70.))
        .rounded(px(11.))
        .border_2()
        .border_color(rgb(0x030303))
        .overflow_hidden()
        .relative();
    for light in [true, false] {
        if (mode == Mode::Light && !light) || (mode == Mode::Dark && light) {
            continue;
        }
        phone = phone.child(
            column()
                .absolute()
                .top_0()
                .bottom_0()
                .when(light, |d| d.left_0())
                .when(!light, |d| d.right_0())
                .w(if mode == Mode::System {
                    px(17.)
                } else {
                    px(34.)
                })
                .bg(rgb(if light { 0xfdfdfd } else { 0x121212 }))
                .overflow_hidden()
                .child(
                    column()
                        .absolute()
                        .w(px(34.))
                        .when(light, |d| d.left_0())
                        .when(!light, |d| d.right_0())
                        .p_1()
                        .gap_1()
                        .child(
                            row()
                                .gap_1()
                                .child(div().size(px(5.)).rounded_full().bg(rgb(0x346bf1)))
                                .child(div().w(px(17.)).h(px(4.)).rounded_full().bg(rgb(0x66666c))),
                        )
                        .child(div().h(px(22.)))
                        .child(div().h(px(10.)).rounded_full().bg(gpui::rgba(0x88888822)))
                        .child(
                            div()
                                .h(px(4.))
                                .w(px(14.))
                                .rounded_full()
                                .bg(gpui::rgba(0x88888855)),
                        )
                        .child(
                            div()
                                .h(px(3.))
                                .w(px(11.))
                                .self_center()
                                .rounded_full()
                                .bg(rgb(0x888888)),
                        ),
                ),
        );
    }
    phone
}

#[derive(Clone, Copy)]
enum Size {
    Text,
    Terminal,
    Code,
}
impl Size {
    fn range(self) -> (u8, u8) {
        match self {
            Self::Text => (11, 22),
            Self::Terminal => (8, 24),
            Self::Code => (8, 18),
        }
    }
    fn value(self, p: &Preferences) -> u8 {
        let (min, max) = self.range();
        let scaled = (p.text_size() * 0.75).round() as u8;
        match self {
            Self::Text => p.size,
            Self::Code => p.code.unwrap_or(scaled),
            Self::Terminal => p.terminal.unwrap_or(scaled),
        }
        .clamp(min, max)
    }
    fn set(self, p: &mut Preferences, n: u8) {
        match self {
            Self::Text => p.size = n,
            Self::Code => p.code = Some(n),
            Self::Terminal => p.terminal = Some(n),
        }
    }
}
impl App {
    fn appearance_change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Preferences)) {
        edit(&mut self.settings.prefs.appearance);
        self.scroll.remeasure();
        self.save_preferences(cx);
    }
    fn font_slider(&self, size: Size, id: &'static str, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs.appearance;
        let p = prefs.palette();
        let n = size.value(prefs);
        let (min, max) = size.range();
        let ratio = (n - min) as f32 / (max - min) as f32;
        let set = cx.listener(move |app, next: &u8, _, cx| {
            if size.value(&app.settings.prefs.appearance) != *next {
                app.appearance_change(cx, |p| size.set(p, *next));
            }
        });
        let slider = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, Default::default()),
            move |bounds, hit, window, _| {
                window.on_mouse_event(move |event: &gpui::TouchDragEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble
                        || !hit.is_hovered_at(event.start_position, window)
                    {
                        return;
                    }
                    if event.phase == TouchPhase::Started {
                        window.prevent_default();
                    }
                    if matches!(
                        event.phase,
                        TouchPhase::Started | TouchPhase::Moved | TouchPhase::Ended
                    ) {
                        let x =
                            ((event.position.x - bounds.left()) / bounds.size.width).clamp(0., 1.);
                        let next = min + (x * (max - min) as f32).round() as u8;
                        set(&next, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full();
        column()
            .pt_2()
            .child(
                row()
                    .justify_between()
                    .child("ᴀA   Text size")
                    .child(caption(p, format!("{n} pt"))),
            )
            .child(
                row()
                    .child(
                        button(format!("{id}-less"))
                            .w(px(32.))
                            .text_size(px(12.))
                            .child("A")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.appearance_change(cx, |p| {
                                    size.set(p, n.saturating_sub(1).max(min))
                                })
                            })),
                    )
                    .child(
                        row()
                            .id(id)
                            .debug_selector(move || id.to_owned())
                            .flex_1()
                            .relative()
                            .h(px(44.))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(5.))
                                    .bg(gpui::rgba(0x88888844))
                                    .rounded_full()
                                    .child(
                                        div()
                                            .w(relative(ratio))
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(p.accent)),
                                    ),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(ratio))
                                    .ml(px(-15.))
                                    .w(px(30.))
                                    .h(px(20.))
                                    .bg(rgb(0xffffff))
                                    .rounded_full(),
                            )
                            .child(slider),
                    )
                    .child(
                        button(format!("{id}-more"))
                            .w(px(32.))
                            .justify_end()
                            .text_size(px(20.))
                            .child("A")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.appearance_change(cx, |p| size.set(p, (n + 1).min(max)))
                            })),
                    ),
            )
    }
    pub(super) fn appearance_panel(&self, cx: &mut Context<Self>) -> Div {
        let a = &self.settings.prefs.appearance;
        let p = a.palette();
        let modes = row()
            .gap_2()
            .children([Mode::System, Mode::Light, Mode::Dark].map(|mode| {
                let selected = mode == a.mode;
                button(format!("mode-{mode:?}"))
                    .aria_selected(selected)
                    .flex_1()
                    .flex_col()
                    .py_2()
                    .rounded(px(22.))
                    .bg(rgb(if selected { p.bg } else { p.panel }))
                    .border_2()
                    .border_color(rgb(if selected { p.accent } else { p.panel }))
                    .text_color(rgb(if selected { p.text } else { p.muted }))
                    .child(handset(mode))
                    .child(format!("{mode:?}"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.appearance_change(cx, |p| p.mode = mode)
                    }))
            }));
        let themes = column().gap_2().children(
            [
                [(Theme::Code, "T3 Code"), (Theme::Chat, "T3 Chat")],
                [(Theme::Grove, "Grove"), (Theme::Ocean, "Ocean")],
                [(Theme::Ember, "Ember"), (Theme::Iris, "Iris")],
            ]
            .map(|pair| {
                row().gap_2().children(pair.map(|(theme, title)| {
                    column()
                        .flex_1()
                        .rounded(px(22.))
                        .bg(rgb(p.panel))
                        .pt_3()
                        .child(row().justify_center().gap_1().children([true, false].map(
                            |light| {
                                let colors = theme.colors(light);
                                let selected = theme == if light { a.light } else { a.dark };
                                button(format!("theme-{theme:?}-{light}"))
                                    .aria_label(format!(
                                        "{title} {}",
                                        if light { "light" } else { "dark" }
                                    ))
                                    .aria_selected(selected)
                                    .size(px(58.))
                                    .justify_center()
                                    .relative()
                                    .rounded_full()
                                    .border_2()
                                    .border_color(rgb(if selected { p.accent } else { p.panel }))
                                    .child(div().size(px(44.)).rounded_full().bg(linear_gradient(
                                        if light { 30. } else { 210. },
                                        linear_color_stop(rgb(colors.bg), 0.),
                                        linear_color_stop(rgb(colors.orb), 1.),
                                    )))
                                    .when(selected, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .bottom_0()
                                                .right_0()
                                                .size(px(16.))
                                                .rounded_full()
                                                .bg(rgb(p.panel))
                                                .text_size(px(11.))
                                                .child(if light { "☼" } else { "☾" }),
                                        )
                                    })
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.appearance_change(cx, |p| {
                                            if light {
                                                p.light = theme
                                            } else {
                                                p.dark = theme
                                            }
                                        })
                                    }))
                            },
                        )))
                        .child(
                            button(format!("theme-{theme:?}"))
                                .px_3()
                                .child(title)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.appearance_change(cx, |p| {
                                        p.light = theme;
                                        p.dark = theme;
                                    })
                                })),
                        )
                }))
            }),
        );
        let text = panel(p)
            .child(
                column()
                    .py_3()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(a.text_size()))
                            .font_family(a.font())
                            .child("The quick brown fox jumps over the lazy dog."),
                    )
                    .child(caption(
                        p,
                        "Messages, labels, and headings scale with this size.",
                    )),
            )
            .child(self.font_slider(Size::Text, "text-size", cx))
            .child(
                button("text-font")
                    .justify_between()
                    .child("Aa   Font")
                    .child(caption(
                        p,
                        if a.dm_sans {
                            "DM Sans  ›"
                        } else {
                            "System  ›"
                        },
                    ))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.appearance_change(cx, |p| p.dm_sans = !p.dm_sans)
                    })),
            )
            .child(
                button("mono-font")
                    .justify_between()
                    .child("‹/›   Monospace font")
                    .child(caption(
                        p,
                        if a.meslo {
                            "MesloLGS NF  ›"
                        } else {
                            "System  ›"
                        },
                    ))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.appearance_change(cx, |p| p.meslo = !p.meslo)
                    })),
            )
            .child(
                toggle(p, "render-math", "±   Render math", a.math).on_click(
                    cx.listener(|app, _, _, cx| app.appearance_change(cx, |p| p.math = !p.math)),
                ),
            )
            .when(a.math, |d| {
                d.child(
                    div()
                        .pb_3()
                        .font_family("Times New Roman")
                        .child("∑ᵢ xᵢ²  =  ‖x‖²"),
                )
            });
        let terminal = panel(p)
            .child(
                column()
                    .py_3()
                    .font_family(a.mono())
                    .text_size(px(Size::Terminal.value(a) as f32))
                    .child(
                        div()
                            .text_color(rgb(p.orb))
                            .child("❯ t3code git(main) ✗ vp dev"),
                    )
                    .child("VITE ready in 1.24s")
                    .child(div().text_color(rgb(p.accent)).child("➜ Local preview"))
                    .child(
                        div()
                            .text_color(rgb(0x22a66a))
                            .child("✓ 86 passed  ⚠ 2 warnings"),
                    )
                    .child("READY  Watching for changes ▏"),
            )
            .child(
                toggle(
                    p,
                    "terminal-custom",
                    "▣   Custom font size",
                    a.terminal.is_some(),
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.appearance_change(cx, |p| {
                        p.terminal = p.terminal.is_none().then(|| Size::Terminal.value(p))
                    })
                })),
            )
            .when(a.terminal.is_some(), |d| {
                d.child(self.font_slider(Size::Terminal, "terminal-size", cx))
            });
        let code = panel(p)
            .child(
                column()
                    .py_3()
                    .font_family(a.mono())
                    .text_size(px(Size::Code.value(a) as f32))
                    .child(
                        div()
                            .text_color(rgb(p.accent))
                            .child("1  function formatUser(user) {"),
                    )
                    .child(
                        div()
                            .when(!a.word_break, |d| d.truncate())
                            .child("2    return user.name // demonstrates how long lines behave"),
                    )
                    .child("3  }"),
            )
            .child(
                toggle(p, "code-custom", "‹/›   Custom font size", a.code.is_some()).on_click(
                    cx.listener(|app, _, _, cx| {
                        app.appearance_change(cx, |p| {
                            p.code = p.code.is_none().then(|| Size::Code.value(p))
                        })
                    }),
                ),
            )
            .when(a.code.is_some(), |d| {
                d.child(self.font_slider(Size::Code, "code-size", cx))
            })
            .child(
                toggle(p, "word-break", "☷   Word break", a.word_break).on_click(cx.listener(
                    |app, _, _, cx| app.appearance_change(cx, |p| p.word_break = !p.word_break),
                )),
            );
        let tools = panel(p).children(
            [
                (Tools::All, "Show all"),
                (Tools::Failed, "Hide successful"),
                (Tools::Hidden, "Hide all"),
                (Tools::Zen, "Zen"),
            ]
            .map(|(choice, name)| {
                button(format!("tools-{choice:?}"))
                    .justify_between()
                    .aria_selected(choice == a.tools)
                    .child(name)
                    .when(choice == a.tools, |d| {
                        d.child(crate::icons::Icon::Check.render().text_color(rgb(p.accent)))
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.appearance_change(cx, |p| p.tools = choice)
                    }))
            }),
        );
        let usage_title = self.local(settings::SHOW_USAGE_CONSUMED);
        let usage_detail = self.local(settings::USAGE_CONSUMED_DESCRIPTION);
        let usage = toggle(
            p,
            "usage-limits-show-used",
            column()
                .flex_1()
                .gap(px(3.))
                .child(usage_title.clone())
                .child(caption(p, usage_detail.clone())),
            self.settings.prefs.usage_limits_show_used,
        )
        .py(px(10.))
        .aria_label(usage_title)
        .aria_description(usage_detail)
        .on_click(cx.listener(|app, _, _, cx| {
            let prefs = &mut app.settings.prefs;
            prefs.usage_limits_show_used = !prefs.usage_limits_show_used;
            app.save_preferences(cx);
        }));
        column().gap(px(21.)).text_color(rgb(p.text)).text_size(px(15.)).child(section(p,"Color scheme",modes)).child(section(p,"Themes",themes))
            .child(section(p,"Text",text)).child(section(p,"Terminal",terminal)).child(section(p,"Code & Diffs",code))
            .child(section(p,"Tool calls in chat",tools).child(caption(p,"Hide all and Zen hide commands, edits, and searches. Hide successful keeps actions with unknown outcomes visible.").px_2()))
            .child(panel(p).child(usage).child(button("appearance-thread-rows").justify_between().child("☰   Thread rows").child("›")
                .on_click(cx.listener(|app,_,_,cx|app.settings_page(settings::Page::ThreadRows,cx)))))
    }
}
type Targets = std::rc::Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>;
impl App {
    fn layout_chip(
        &self,
        field: Field,
        lane: usize,
        index: usize,
        targets: Targets,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let a = &self.settings.prefs.appearance;
        let p = a.palette();
        let label = match field {
            Field::Icon => "T3",
            Field::Title if a.layout.wrap => "Title · Wrap ⌄",
            Field::Title => "Title · Line ⌄",
            Field::Time => "3h",
            Field::Space => "↔ Spacer",
            Field::Project => "Project",
            Field::PullRequest => "↱ 18642",
            Field::Provider => "Agent",
            Field::Branch if a.layout.short_branch => "Branch ⌄",
            Field::Branch => "t3/mobile ⌄",
            Field::Environment if a.layout.short_host => "Mac ⌄",
            Field::Environment => "Studio Mac ⌄",
            Field::Issues => "◉ +2",
        };
        let active = a.moving == Some((lane, index));
        let listener = cx.listener(move |app, phase: &(TouchPhase, Option<usize>), _, cx| {
            let prefs = &mut app.settings.prefs.appearance;
            match *phase {
                (TouchPhase::Started, _) => prefs.moving = Some((lane, index)),
                (TouchPhase::Ended, Some(destination)) => {
                    app.appearance_change(cx, |p| p.move_field(destination));
                }
                (TouchPhase::Ended | TouchPhase::Cancelled, _) => prefs.moving = None,
                _ => return,
            }
            cx.notify();
        });
        let drag = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, Default::default()),
            move |_, hit, window, _| {
                window.on_mouse_event(move |event: &gpui::LongPressEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble
                        || !hit.is_hovered_at(event.start_position, window)
                    {
                        return;
                    }
                    if event.phase == TouchPhase::Started {
                        window.prevent_default();
                    }
                    let to = targets
                        .borrow()
                        .iter()
                        .position(|bounds| bounds.contains(&event.position));
                    listener(&(event.phase, to), window, cx);
                });
            },
        )
        .absolute()
        .size_full();
        row()
            .relative()
            .id(format!("layout-{lane}-{index}"))
            .debug_selector(move || format!("layout-{lane}-{index}"))
            .h(px(32.))
            .rounded_full()
            .bg(rgb(if active { p.accent } else { p.bg }))
            .text_size(px(12.))
            .text_color(rgb(if active { 0xffffff } else { p.text }))
            .child(div().px_2().child(label))
            .child(drag)
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.appearance_change(cx, |p| {
                    if p.moving == Some((lane, index)) {
                        match field {
                            Field::Title => p.layout.wrap = !p.layout.wrap,
                            Field::Branch => p.layout.short_branch = !p.layout.short_branch,
                            Field::Environment => p.layout.short_host = !p.layout.short_host,
                            _ => {}
                        }
                        p.moving = None;
                    } else {
                        p.moving = Some((lane, index));
                    }
                })
            }))
    }

    pub(super) fn thread_rows_panel(&self, cx: &mut Context<Self>) -> Div {
        let a = &self.settings.prefs.appearance;
        let p = a.palette();
        let preview_tabs = row().gap_1().children(
            [(false, "One environment"), (true, "Multiple environments")].map(|(many, label)| {
                let selected = a.multiple == many;
                row()
                    .id(format!("preview-{many}"))
                    .debug_selector(move || format!("preview-{many}"))
                    .aria_selected(selected)
                    .h(px(32.))
                    .flex_1()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(if selected { p.accent } else { p.panel }))
                    .text_size(px(12.))
                    .text_color(rgb(if selected { p.text } else { p.muted }))
                    .child(label)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.settings.prefs.appearance.multiple = many;
                        cx.notify();
                    }))
            }),
        );
        let titles = [
            "Add dynamic workflows to mobile",
            "Rename the settings sections",
            "Fix the flaky deploy check",
            "Upgrade the editor to the new API",
            "Review the onboarding copy",
            "Improve offline support",
            "Update the command palette",
        ];
        let now = now_ms();
        let preview = column().px_2().children(
            ["Working", "Input", "Done", "Approval", "Woke"]
                .into_iter()
                .enumerate()
                .map(|(i, state)| {
                    let sample = ThreadRow {
                        title: titles[(a.sample + i) % titles.len()].to_owned(),
                        project: if i % 2 == 0 { "T3 Code" } else { "Workspace" }.to_owned(),
                        provider: "codex".into(),
                        state: Some(state),
                        updated_ms: Some(now - 240_000),
                        working_since_ms: Some(now - 240_000),
                        pull_request: [Some(18642), None, Some(18630), Some(18668), None][i].map(
                            |number| PullRequestBadge {
                                label: number.to_string(),
                                state: PullRequestState::Open,
                                stack: false,
                            },
                        ),
                        issues: i % 3,
                        branch: Some("t3/mobile".to_owned()),
                        ..Default::default()
                    };
                    let host = if i % 2 == 0 { "Studio Mac" } else { "Laptop" };
                    row()
                        .py_2()
                        .when(i > 0, |d| d.border_t_1().border_color(rgb(p.line)))
                        .child(self.preview_thread_row(&sample, a.multiple.then_some(host), now))
                }),
        );
        let targets = Targets::default();
        let areas = targets.clone();
        let lanes = column()
            .on_children_prepainted(move |bounds, _, _| {
                *areas.borrow_mut() = bounds;
            })
            .children(
                ["Top", "Middle", "Bottom", "Hidden"]
                    .into_iter()
                    .enumerate()
                    .map(|(lane, name)| {
                        let fields = &a.layout.lanes[lane];
                        button(format!("lane-{lane}"))
                            .py_1()
                            .child(caption(p, name).w(px(54.)))
                            .child(
                                row()
                                    .flex_1()
                                    .flex_wrap()
                                    .gap_1()
                                    .when(fields.is_empty(), |d| {
                                        d.child(caption(p, "Drag an item here."))
                                    })
                                    .children(fields.iter().enumerate().map(|(i, field)| {
                                        self.layout_chip(*field, lane, i, targets.clone(), cx)
                                    })),
                            )
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.appearance_change(cx, |p| p.move_field(lane))
                            }))
                    }),
            );
        let heights =
            row()
                .gap_2()
                .children([(false, "Fit each thread"), (true, "Same height")].map(
                    |(equal, label)| {
                        let selected = a.layout.equal == equal;
                        button(format!("height-{equal}"))
                            .flex_1()
                            .flex_col()
                            .items_start()
                            .p_2()
                            .rounded(px(20.))
                            .border_2()
                            .border_color(rgb(if selected { p.accent } else { p.panel }))
                            .bg(rgb(p.panel))
                            .child(
                                column()
                                    .w_full()
                                    .rounded(px(10.))
                                    .bg(rgb(p.bg))
                                    .p_1()
                                    .gap_1()
                                    .children([3, 1, 2].map(|count| {
                                        column()
                                            .gap(px(3.))
                                            .p_1()
                                            .rounded_md()
                                            .bg(rgb(p.panel))
                                            .when(equal, |d| d.h(px(23.)))
                                            .children(
                                                [0.52, 0.84, 0.67].into_iter().take(count).map(
                                                    |w| {
                                                        div()
                                                            .h(px(3.))
                                                            .w(relative(w))
                                                            .rounded_full()
                                                            .bg(rgb(p.muted))
                                                    },
                                                ),
                                            )
                                    })),
                            )
                            .child(
                                row()
                                    .text_size(px(13.))
                                    .gap_1()
                                    .child(if selected { "◉" } else { "○" })
                                    .child(label),
                            )
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.appearance_change(cx, |p| p.layout.equal = equal)
                            }))
                    },
                ));
        column().text_color(rgb(p.text)).gap(px(12.))
            .child(row().justify_between().child(caption(p,"Preview"))
                .child(button("randomize-preview").text_size(px(13.)).text_color(rgb(p.accent)).child("↻ Randomize")
                    .on_click(cx.listener(move|app,_,_,cx|{let a=&mut app.settings.prefs.appearance;a.sample=(a.sample+1+now_ms() as usize%6)%7;cx.notify();}))))
            .child(preview_tabs).child(preview)
            .child(row().justify_between().child(caption(p,"Layout"))
                .child(button("add-spacer").text_size(px(13.)).text_color(rgb(p.accent)).child("+ Spacer")
                    .on_click(cx.listener(|app,_,_,cx|app.appearance_change(cx,|p|{
                        let lane=&mut p.layout.lanes[0];
                        lane.push(Field::Space);p.moving=Some((0,lane.len()-1));
                    })))))
            .child(panel(p).py_2().child(lanes))
            .child(caption(p,"Hold and drag an item to a line, or tap it and then tap the line. Move a spacer to Hidden to remove it. Tap the title, branch or environment twice to change its display.").px_2())
            .child(section(p,"Row height",heights))
            .child(button("reset-thread-layout").bg(rgb(p.panel)).rounded_full().justify_center().child("Reset to default")
                .on_click(cx.listener(|app,_,_,cx|app.appearance_change(cx,|p|{p.layout=Layout::default();p.moving=None;}))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};

    #[gpui::test]
    fn appearance_controls_and_thread_rows_share_the_saved_preferences(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, _) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(2350.)));
            let mut app = App::new(commands, window, cx);
            app.settings.prefs = serde_json::from_str(r#"{"queue":true}"#).unwrap();
            app.screen = Screen::Settings;
            app
        });
        draw(cx);
        tap(cx, "settings-find");
        cx.simulate_input("usage limits");
        draw(cx);
        tap(cx, "settings-appearance");
        assert!(!view.read_with(cx, |app, _| app.settings.prefs.usage_limits_show_used));
        tap(cx, "usage-limits-show-used");
        tap(cx, "mode-Dark");
        tap(cx, "theme-Ocean-false");
        tap(cx, "text-size-more");
        tap(cx, "terminal-custom");
        tap(cx, "word-break");
        tap(cx, "appearance-thread-rows");
        view.update(cx, |app, _| {
            let prefs = &app.settings.prefs.appearance;
            assert_eq!(prefs.mode, Mode::Dark);
            assert_eq!(prefs.dark, Theme::Ocean);
            assert_eq!(prefs.light, Theme::Code);
            assert_eq!(prefs.size, 17);
            assert!(prefs.terminal.is_some() && !prefs.word_break);
        });
        tap(cx, "preview-true");
        tap(cx, "layout-3-0");
        tap(cx, "lane-1");
        tap(cx, "height-false");
        view.update(cx, |app, _| {
            let prefs = &app.settings.prefs.appearance;
            assert!(prefs.multiple && !prefs.layout.equal);
            assert_eq!(prefs.layout.lanes[1], [Field::Project]);
        });
        tap(cx, "reset-thread-layout");
        view.update(cx, |app, _| {
            let saved = serde_json::to_vec(&app.settings.prefs).unwrap();
            let loaded: settings::Preferences = serde_json::from_slice(&saved).unwrap();
            assert!(loaded.usage_limits_show_used && loaded.queue);
            let prefs = &app.settings.prefs.appearance;
            assert!(prefs.layout.equal && prefs.layout.lanes[1].is_empty());
            assert_eq!(prefs.size, 17);
        });
    }

    #[test]
    fn layout_and_themes_round_trip_without_preview_or_drag_state() {
        let mut prefs = Preferences {
            dark: Theme::Ocean,
            light: Theme::Grove,
            multiple: true,
            moving: Some((3, 0)),
            ..Default::default()
        };
        prefs.move_field(1);
        prefs.moving = Some((0, 0));
        let mut loaded: Preferences =
            serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(loaded.layout.lanes[1], [Field::Project]);
        assert!(loaded.moving.is_none() && !loaded.multiple);
        assert_eq!(loaded.palette().bg, 0x17212b);
        loaded.set_system_light(true);
        assert_eq!(loaded.palette().bg, 0xf3f7f4);
        loaded.mode = Mode::Dark;
        assert_eq!(loaded.palette().bg, 0x17212b);
    }
}
