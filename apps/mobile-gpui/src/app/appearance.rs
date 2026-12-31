use super::*;
use crate::icons::{Chevron, refresh, symbol};
use crate::shell_model::{PullRequestBadge, PullRequestState};
use gpui::{Div, TouchPhase, canvas, linear_color_stop, linear_gradient, relative};
use serde::{Deserialize, Serialize};
pub(super) mod rows;

const SF_MONO: &str = ".AppleSystemUIFontMonospaced";
/// Regular, medium and bold.
#[cfg(not(test))]
pub(super) static DM_SANS: [&[u8]; 3] = [
    include_bytes!("../../../mobile-nitro/src/assets/fonts/DMSans_400Regular.ttf"),
    include_bytes!("../../../mobile-nitro/src/assets/fonts/DMSans_500Medium.ttf"),
    include_bytes!("../../../mobile-nitro/src/assets/fonts/DMSans_700Bold.ttf"),
];
static HAS_SF_MONO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub(super) fn register_fonts(_cx: &mut Context<App>) {
    HAS_SF_MONO.get_or_init(|| {
        let text = _cx.text_system();
        let id = text.resolve_font(&gpui::font(SF_MONO));
        let em = |ch| text.advance(id, px(100.), ch).map(|size| size.width);
        matches!((em('i'), em('m')), (Ok(i), Ok(m)) if i == m)
    });
    #[cfg(not(test))]
    {
        use std::borrow::Cow;
        let _ = _cx.text_system().add_fonts(vec![
            Cow::Borrowed(DM_SANS[0]),
            Cow::Borrowed(DM_SANS[1]),
            Cow::Borrowed(DM_SANS[2]),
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
pub(super) enum Tools {
    All,
    Failed,
    Hidden,
    Zen,
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) card_alt: u32,
    pub(super) input_border: u32,
    pub(super) bubble: u32,
    pub(super) bubble_text: u32,
    pub(super) code_bg: u32,
    pub(super) code_text: u32,
    pub(super) link: u32,
    pub(super) bg: u32,
    pub(super) card: u32,
    pub(super) panel: u32,
    pub(super) text: u32,
    pub(super) muted: u32,
    pub(super) placeholder: u32,
    pub(super) line: u32,
    pub(super) accent: u32,
    pub(super) tertiary: u32,
    pub(super) warning: u32,
    pub(super) danger: u32,
    pub(super) divider_card: u32,
    pub(super) divider: u32,
    pub(super) subtle: u32,
    pub(super) subtle_strong: u32,
    pub(super) on_primary: u32,
    pub(super) danger_bg: u32,
    pub(super) danger_border: u32,
    pub(super) warning_bg: u32,
    pub(super) warning_border: u32,
    pub(super) track: u32,
    pub(super) selected: u32,
    pub(super) selected_text: u32,
    pub(super) track_muted: u32,
    pub(super) light: bool,
    orb: u32,
}

pub(super) fn tint(color: u32, alpha: f32) -> gpui::Rgba {
    gpui::rgba((color << 8) | (alpha * 255.).round() as u32)
}

pub(super) fn mix(base: u32, over: u32, part: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let channel = |color: u32| (color >> shift & 0xff) as f32;
        let mixed = channel(base) * (1. - part) + channel(over) * part;
        color | (mixed.round() as u32) << shift
    })
}

impl Palette {
    pub(super) fn sky(&self) -> u32 {
        if self.light { 0x0084d1 } else { 0x00bcff }
    }

    // UIKit draws a segmented control's background under its own translucent track.
    pub(super) fn track_fill(&self) -> u32 {
        let alpha = if self.light { 0.12 } else { 0.24 };
        let [_, r, g, b] = self.track.to_be_bytes();
        let mix =
            |under: u8, over: f32| (f32::from(under) * (1. - alpha) + over * alpha).round() as u32;
        mix(r, 118.) << 16 | mix(g, 118.) << 8 | mix(b, 128.)
    }

    /// UIKit's label color, which native headers use instead of the theme's text color.
    pub(super) fn label(&self) -> u32 {
        if self.light { 0x000000 } else { 0xffffff }
    }

    /// UIKit's secondary label color, as it looks on the page background.
    pub(super) fn secondary_label(&self) -> u32 {
        mix(self.bg, if self.light { 0x3c3c43 } else { 0xebebf5 }, 0.6)
    }

    pub(super) fn on_accent(&self) -> u32 {
        let [_, r, g, b] = self.accent.to_be_bytes().map(u32::from);
        if r * 299 + g * 587 + b * 114 > 150_000 {
            0x18181b
        } else {
            0xffffff
        }
    }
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
        let placeholder = match (self, light) {
            (Self::Code, _) => muted,
            (Self::Chat, true) => 0x714e76,
            (Self::Chat, false) => 0x9d94a5,
            (Self::Grove, true) => 0x6f686f,
            (Self::Grove, false) => 0xafb1b1,
            (Self::Ocean, true) => 0x706870,
            (Self::Ocean, false) => 0xa6a6ad,
            (Self::Ember, true) => 0x726870,
            (Self::Ember, false) => 0xaca5a6,
            (Self::Iris, true) => 0x716871,
            (Self::Iris, false) => 0xa29ea8,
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
        let [bubble, bubble_text, code_bg, code_text, link] = match (self, light) {
            (Self::Code, true) => [0xefeff1, 0x27272a, 0xffffff, 0x27272a, 0x1b4ed8],
            (Self::Code, false) => [0x161616, 0xf5f5f5, 0x111111, 0xf5f5f5, 0x3b70f1],
            (Self::Chat, true) => [0xf7def2, 0x492c61, 0xf5ecf9, 0x673c8b, 0xd62675],
            (Self::Chat, false) => [0x2b2431, 0xf2ebfa, 0x1f1a24, 0xd8c3ef, 0xc66290],
            (Self::Grove, true) => [0xcce1d7, 0x241523, 0xeef1ef, 0x241523, 0x8f6410],
            (Self::Grove, false) => [0x37664d, 0xfffaff, 0x28342e, 0xfffaff, 0xe3b34e],
            (Self::Ocean, true) => [0xd0dfeb, 0x241523, 0xf0f1f3, 0x241523, 0x0a6f75],
            (Self::Ocean, false) => [0x375871, 0xfffaff, 0x252e38, 0xfffaff, 0x5bd0d6],
            (Self::Ember, true) => [0xebdad1, 0x241523, 0xf3f1f0, 0x241523, 0xb23535],
            (Self::Ember, false) => [0x704b34, 0xfffaff, 0x362b27, 0xfffaff, 0xf78a7a],
            (Self::Iris, true) => [0xe0d9ee, 0x241523, 0xf2f1f4, 0x241523, 0xa82c87],
            (Self::Iris, false) => [0x4b3d72, 0xfffaff, 0x2a2736, 0xfffaff, 0xf099d8],
        };
        let [card_alt, input_border] = match (self, light) {
            (Self::Code, true) => [0xfcfcfc, 0xd4d4d8],
            (Self::Code, false) => [0x111111, 0x1e1e1e],
            (Self::Chat, true) => [0xfdfafd, 0xe7c1dc],
            (Self::Chat, false) => [0x2c2631, 0x302029],
            (Self::Grove, true) => [0xecefed, 0xbecbc5],
            (Self::Grove, false) => [0x36413c, 0x4f725f],
            (Self::Ocean, true) => [0xedeff1, 0xc0c9d4],
            (Self::Ocean, false) => [0x333b45, 0x4f677b],
            (Self::Ember, true) => [0xf1efee, 0xd4c6c1],
            (Self::Ember, false) => [0x433835, 0x7a5d4d],
            (Self::Iris, true) => [0xf0eff2, 0xccc5d6],
            (Self::Iris, false) => [0x383443, 0x5d527b],
        };
        let [
            divider_card,
            divider,
            subtle,
            subtle_strong,
            on_primary,
            warning_bg,
            warning_border,
            danger_bg,
            danger_border,
            track,
            selected,
            selected_text,
            track_muted,
        ] = match (self, light) {
            (Self::Code, true) => [
                0xe9e9eb, 0xebebed, 0xfafafa, 0xfafafa, 0xffffff, 0xfcf4e8, 0xfdddab, 0xfcebec,
                0xfcb9bd, 0xededed, 0xfafafa, 0x27272a, 0x6b6b75,
            ],
            (Self::Code, false) => [
                0x191a1a, 0x151515, 0x111111, 0x111111, 0xffffff, 0x312108, 0x583807, 0x301214,
                0x571c1e, 0x222222, 0x555555, 0xf5f5f5, 0xacacac,
            ],
            (Self::Chat, true) => [
                0xf0e3ef, 0xf3e8f2, 0xeaa7cb, 0xf1c4e6, 0xffffff, 0xfcf0ea, 0xfadbb0, 0xfde4f1,
                0xfbabcf, 0xf1e7f1, 0xf1c4e6, 0x77347c, 0x8d1255,
            ],
            (Self::Chat, false) => [
                0x28242c, 0x25212a, 0x423a45, 0x362d3d, 0xfbd0e8, 0x412f20, 0x63441c, 0x331a2b,
                0x471931, 0x352c38, 0x655463, 0xf9f8fb, 0xe7d0dd,
            ],
            (Self::Grove, true) => [
                0xd3ddd9, 0xd7dfdc, 0xe6f0ea, 0xe2ede7, 0xfffaff, 0xf4f0e1, 0xf7d9a6, 0xf4e7e5,
                0xf6b6b7, 0xecede4, 0xe2ede7, 0x241523, 0x6d686e,
            ],
            (Self::Grove, false) => [
                0x395546, 0x364f41, 0x253e31, 0x2a4b39, 0x241523, 0x3f3a1c, 0x644c16, 0x3f2c28,
                0x63302e, 0x2f3626, 0x5b542f, 0xfffaff, 0xbec3c1,
            ],
            (Self::Ocean, true) => [
                0xd5dce3, 0xd9dfe4, 0xe8eff4, 0xe4ecf2, 0xfffaff, 0xf6efe4, 0xf8d9a9, 0xf5e6e9,
                0xf7b6ba, 0xe5edef, 0xe4ecf2, 0x241523, 0x6f6873,
            ],
            (Self::Ocean, false) => [
                0x374b5d, 0x344555, 0x233544, 0x293f52, 0x241523, 0x3c3424, 0x61481d, 0x3c2630,
                0x602b35, 0x1e333c, 0x2d5962, 0xfffaff, 0xbabdc4,
            ],
            (Self::Ember, true) => [
                0xe4dad6, 0xe5ddda, 0xf4ede9, 0xf3eae5, 0xfffaff, 0xf9efe2, 0xfbd9a7, 0xf9e7e6,
                0xfab6b8, 0xf4e9e8, 0xf3eae5, 0x241523, 0x72686e,
            ],
            (Self::Ember, false) => [
                0x5c4337, 0x543e34, 0x432e23, 0x513728, 0x241523, 0x4b3215, 0x6d4612, 0x4a2321,
                0x6c2929, 0x3e2924, 0x6b4139, 0xfffaff, 0xc0b9b6,
            ],
            (Self::Iris, true) => [
                0xded9e5, 0xe0dce6, 0xf0edf6, 0xedeaf4, 0xfffaff, 0xf8efe5, 0xfad9a9, 0xf8e6ea,
                0xf9b6bb, 0xf2e9f1, 0xedeaf4, 0x241523, 0x716773,
            ],
            (Self::Iris, false) => [
                0x433a5c, 0x3f3654, 0x2d2643, 0x362d51, 0x241523, 0x412e23, 0x65421c, 0x40202e,
                0x642634, 0x32263b, 0x614261, 0xfffaff, 0xb8b5c0,
            ],
        };
        Palette {
            card_alt,
            input_border,
            divider_card,
            divider,
            subtle,
            subtle_strong,
            on_primary,
            warning_bg,
            warning_border,
            danger_bg,
            danger_border,
            track,
            selected,
            selected_text,
            track_muted,
            light,
            bubble,
            bubble_text,
            code_bg,
            code_text,
            link,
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
            placeholder,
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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Layout {
    #[serde(deserialize_with = "Layout::read_lanes")]
    lanes: [Vec<Field>; 4],
    equal: bool,
    wrap: bool,
    short_host: bool,
    short_branch: bool,
}

impl Layout {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn read_lanes<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[Vec<Field>; 4], D::Error> {
        let mut lanes = <[Vec<Field>; 4]>::deserialize(deserializer)?;
        // Older builds let Title move to Hidden. Mobile restores that title to Middle.
        let hidden = lanes[3].contains(&Field::Title);
        lanes[3].retain(|field| *field != Field::Title);
        if !lanes[..3].iter().any(|line| line.contains(&Field::Title)) {
            let destination = if hidden { 1 } else { 0 };
            lanes[destination].push(Field::Title);
        }
        Ok(lanes)
    }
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
    pub(super) math: bool,
    pub(super) word_break: bool,
    terminal: Option<f32>,
    code: Option<u8>,
    pub(super) tools: Tools,
    #[serde(skip_serializing_if = "Layout::is_default")]
    layout: Layout,
    #[serde(skip)]
    form: Option<Field>,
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
            word_break: false,
            terminal: None,
            code: None,
            tools: Tools::All,
            layout: Layout::default(),
            form: None,
            system_light: false,
            multiple: false,
            sample: 0,
            moving: None,
        }
    }
}

impl Preferences {
    pub(super) fn close_form(&mut self) -> bool {
        self.form.take().is_some()
    }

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
    pub(super) fn transcript_code_size(&self) -> f32 {
        self.code
            .map_or_else(|| (0.9 * self.text_size()).max(10.), f32::from)
    }
    pub(super) fn code_size(&self) -> f32 {
        Size::Code.value(self)
    }
    pub(super) fn terminal_size(&self) -> f32 {
        Size::Terminal.value(self)
    }
    /// The terminal size `steps` away, within the sizes the setting offers.
    pub(super) fn terminal_size_after(&self, steps: f32) -> f32 {
        let (min, max, step) = Size::Terminal.range();
        (self.terminal_size() + steps * step).clamp(min, max)
    }
    pub(super) fn set_terminal_size(&mut self, size: f32) {
        Size::Terminal.set(self, size);
    }
    pub(super) fn terminal_cursor(&self) -> u32 {
        let light = self.is_light();
        let theme = if light { self.light } else { self.dark };
        match (theme, light) {
            (Theme::Code, true) => 0x26384e,
            (Theme::Code, false) => 0xb4cbff,
            (Theme::Chat, _) => 0xdb2777,
            _ => self.palette().orb,
        }
    }
    pub(super) fn wrap_code(&self) -> bool {
        self.word_break
    }
    pub(super) fn font(&self) -> &'static str {
        if self.dm_sans {
            "DM Sans"
        } else {
            ".SystemUIFont"
        }
    }
    pub(super) fn mono(&self) -> &'static str {
        if self.meslo {
            "MesloLGS NF"
        } else if HAS_SF_MONO.get() == Some(&true) {
            SF_MONO
        } else {
            "Menlo"
        }
    }
    fn move_field(&mut self, to: usize) {
        let Some((lane, index)) = self.moving.take() else {
            return;
        };
        if to == 3 && self.layout.lanes[lane][index] == Field::Title {
            return;
        }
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
pub(super) fn caption(p: Palette, s: impl Into<SharedString>) -> Div {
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

fn picture_choice(
    p: Palette,
    id: impl Into<String>,
    label: String,
    selected: bool,
    picture: Div,
) -> gpui::Stateful<Div> {
    let indicator = div()
        .flex_none()
        .size(px(17.5))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .when(selected, |d| {
            d.bg(rgb(p.accent)).child(symbol(
                "checkmark",
                12.,
                true,
                0xffffff,
                include_bytes!("../../resources/icons/check.svg"),
            ))
        })
        .when(!selected, |d| d.border_1().border_color(rgb(p.tertiary)));
    button(id)
        .role(gpui::Role::RadioButton)
        .aria_label(label.clone())
        .aria_toggled(selected.into())
        .flex_1()
        .flex_col()
        .items_start()
        .justify_between()
        .p(px(10.5))
        .rounded(px(22.))
        .border_2()
        .border_color(rgb(if selected { p.accent } else { p.panel }))
        .bg(rgb(p.panel))
        .child(picture)
        .child(
            row().w_full().gap(px(7.)).child(indicator).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        crate::MEDIUM
                    })
                    .text_color(rgb(if selected { p.text } else { p.muted }))
                    .child(label),
            ),
        )
}

enum SettingIcon {
    TextSize,
    Font,
    Code,
    Math,
    Terminal,
    WordBreak,
    ThreadRows,
}

impl SettingIcon {
    fn render(self, p: Palette) -> Div {
        macro_rules! icon {
            ($name:literal, $fallback:literal) => {
                symbol(
                    $name,
                    22.,
                    false,
                    p.text,
                    include_bytes!(concat!("../../resources/icons/", $fallback, ".svg")),
                )
            };
        }
        match self {
            Self::TextSize => icon!("textformat.size", "typography"),
            Self::Font => icon!("textformat", "letter-case"),
            Self::Code => icon!("chevron.left.forwardslash.chevron.right", "code"),
            Self::Math => icon!("plusminus", "plus-minus"),
            Self::Terminal => icon!("terminal", "terminal2"),
            Self::WordBreak => icon!("text.word.spacing", "letter-spacing"),
            Self::ThreadRows => icon!("text.alignleft", "align-left"),
        }
    }

    fn label(self, p: Palette, label: &'static str) -> Div {
        row()
            .flex_1()
            .gap(px(10.5))
            .child(self.render(p))
            .child(div().flex_1().min_w_0().child(label))
    }
}

fn disclosure(
    p: Palette,
    id: &'static str,
    icon: SettingIcon,
    label: &'static str,
    detail: Option<&'static str>,
) -> gpui::Stateful<Div> {
    controls::disclosure_row(
        id,
        label,
        Some(icon.render(p)),
        detail.map(|s| caption(p, s)),
        p.tertiary,
    )
    .px_0()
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
        .child(controls::switch_track(enabled, p.accent))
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
    fn range(self) -> (f32, f32, f32) {
        match self {
            Self::Text => (11., 22., 1.),
            Self::Terminal => (6., 14., 0.5),
            Self::Code => (8., 18., 1.),
        }
    }
    fn value(self, p: &Preferences) -> f32 {
        let (min, max, step) = self.range();
        let scale = p.text_size() / 16.;
        let value = match self {
            Self::Text => p.text_size(),
            Self::Code => p.code.map_or(12. * scale, f32::from),
            Self::Terminal => p.terminal.unwrap_or(10.5 * scale),
        };
        ((value / step).round() * step).clamp(min, max)
    }
    fn set(self, p: &mut Preferences, n: f32) {
        match self {
            Self::Text => p.size = n as u8,
            Self::Code => p.code = Some(n as u8),
            Self::Terminal => p.terminal = Some(n),
        }
    }
}
impl App {
    pub(super) fn appearance_change(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Preferences),
    ) {
        edit(&mut self.settings.prefs.appearance);
        self.scroll.remeasure();
        self.save_preferences(cx);
    }
    fn font_slider(&self, size: Size, id: &'static str, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs.appearance;
        let p = prefs.palette();
        let n = size.value(prefs);
        let (min, max, step) = size.range();
        let ratio = (n - min) / (max - min);
        let set = cx.listener(move |app, next: &f32, _, cx| {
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
                        let next = min + (x * (max - min) / step).round() * step;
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
                    .child(SettingIcon::TextSize.label(
                        p,
                        match size {
                            Size::Text => "Text size",
                            Size::Terminal | Size::Code => "Font size",
                        },
                    ))
                    .child(caption(
                        p,
                        match size {
                            Size::Terminal => format!("{n:.1} pt"),
                            Size::Text | Size::Code => format!("{n} pt"),
                        },
                    )),
            )
            .child(
                row()
                    .child(
                        button(format!("{id}-less"))
                            .w(px(32.))
                            .text_size(px(12.))
                            .child("A")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.appearance_change(cx, |p| size.set(p, (n - step).max(min)))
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
                                app.appearance_change(cx, |p| size.set(p, (n + step).min(max)))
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
                disclosure(
                    p,
                    "text-font",
                    SettingIcon::Font,
                    "Font",
                    Some(if a.dm_sans { "DM Sans" } else { "System" }),
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.appearance_change(cx, |p| p.dm_sans = !p.dm_sans)
                })),
            )
            .child(
                disclosure(
                    p,
                    "mono-font",
                    SettingIcon::Code,
                    "Monospace font",
                    Some(if a.meslo { "MesloLGS NF" } else { "System" }),
                )
                .on_click(
                    cx.listener(|app, _, _, cx| app.appearance_change(cx, |p| p.meslo = !p.meslo)),
                ),
            )
            .child(
                toggle(
                    p,
                    "render-math",
                    SettingIcon::Math.label(p, "Render math"),
                    a.math,
                )
                .on_click(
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
                    .text_size(px(Size::Terminal.value(a)))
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
                    SettingIcon::Terminal.label(p, "Custom font size"),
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
                    .text_size(px(Size::Code.value(a)))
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
                toggle(
                    p,
                    "code-custom",
                    SettingIcon::Code.label(p, "Custom font size"),
                    a.code.is_some(),
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.appearance_change(cx, |p| {
                        p.code = p.code.is_none().then(|| Size::Code.value(p) as u8)
                    })
                })),
            )
            .when(a.code.is_some(), |d| {
                d.child(self.font_slider(Size::Code, "code-size", cx))
            })
            .child(
                toggle(
                    p,
                    "word-break",
                    SettingIcon::WordBreak.label(p, "Word break"),
                    a.word_break,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.appearance_change(cx, |p| p.word_break = !p.word_break)
                })),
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
                        app.appearance_change(cx, |p| p.tools = choice);
                        app.refresh_feed();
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
            .child(section(p,"Tool calls in chat",tools).child(caption(p,"Hide successful keeps failed and unfinished calls visible. Zen shows your messages and answers.").px_2()))
            .child(panel(p).child(usage).child(disclosure(p, "appearance-thread-rows", SettingIcon::ThreadRows, "Thread rows", None)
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
            Field::Title if a.layout.wrap => "Title · Wrap",
            Field::Title => "Title · Line",
            Field::Time => "3h",
            Field::Space => "Spacer",
            Field::Project => "Project",
            Field::PullRequest => "18642",
            Field::Provider => "Agent",
            Field::Branch if a.layout.short_branch => "Branch",
            Field::Branch => "t3/mobile",
            Field::Environment if a.layout.short_host => "Mac",
            Field::Environment => "Studio Mac",
            Field::Issues => "+2",
        };
        let active = a.moving == Some((lane, index));
        let tint = if active { 0xffffff } else { p.tertiary };
        let content = row()
            .px_2()
            .gap(px(5.25))
            .map(|d| match field {
                Field::Space => d.child(symbol(
                    "arrow.left.arrow.right",
                    14.,
                    false,
                    tint,
                    include_bytes!("../../resources/icons/arrows-left-right.svg"),
                )),
                Field::PullRequest | Field::Issues => {
                    let glyph: &'static [u8] = if field == Field::PullRequest {
                        include_bytes!(
                            "../../../mobile-nitro/src/ui/icons/tabler-git-pull-request.svg"
                        )
                    } else {
                        include_bytes!("../../../mobile-nitro/src/ui/icons/tabler-circle-dot.svg")
                    };
                    d.child(
                        gpui::svg()
                            .data(glyph)
                            .flex_none()
                            .size(px(12.))
                            .text_color(rgb(tint)),
                    )
                }
                _ => d,
            })
            .child(label)
            .when(
                matches!(field, Field::Title | Field::Branch | Field::Environment),
                |d| d.child(Chevron::Chip.render(if active { 0xffffff } else { p.muted })),
            );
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
            .child(content)
            .child(drag)
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                let prefs = &mut app.settings.prefs.appearance;
                if matches!(field, Field::Title | Field::Branch | Field::Environment) {
                    prefs.moving = None;
                    prefs.form = Some(field);
                } else {
                    prefs.moving = (prefs.moving != Some((lane, index))).then_some((lane, index));
                }
                cx.notify();
            }))
    }

    pub(super) fn thread_form_sheet(&self, cx: &mut Context<Self>) -> Option<Div> {
        let prefs = &self.settings.prefs.appearance;
        let field = prefs.form?;
        let p = prefs.palette();
        let layout = &prefs.layout;
        let (name, wide) = match field {
            Field::Title => ("Thread title", layout.wrap),
            Field::Environment => ("Environment", !layout.short_host),
            Field::Branch => ("Branch and worktree", !layout.short_branch),
            _ => return None,
        };
        let name = self.local(name);
        let choices = row().gap(px(8.75)).children([false, true].map(|full| {
            let label = match (field, full) {
                (Field::Title, false) => "One line",
                (Field::Title, true) => "Wrap to two lines",
                (_, false) => "Icon only",
                (_, true) => "Icon and name",
            };
            let picture = row()
                .w_full()
                .h(px(56.))
                .px_2()
                .justify_center()
                .gap_1()
                .overflow_hidden()
                .bg(rgb(p.bg))
                .rounded(px(12.));
            let picture = if field == Field::Title {
                picture.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .line_clamp(if full { 2 } else { 1 })
                        .line_height(px(22.))
                        .child(self.local("Add dynamic workflows to mobile")),
                )
            } else {
                let (icon, text) = if field == Field::Branch {
                    (
                        symbol(
                            "arrow.triangle.branch",
                            14.,
                            false,
                            p.tertiary,
                            include_bytes!(
                                "../../../mobile-nitro/src/ui/icons/tabler-git-branch.svg"
                            ),
                        ),
                        "t3/mobile-workflows",
                    )
                } else {
                    (
                        symbol(
                            "laptopcomputer",
                            14.,
                            false,
                            p.tertiary,
                            include_bytes!("../../resources/icons/device-laptop.svg"),
                        ),
                        "Studio Mac",
                    )
                };
                picture.child(icon).when(full, |d| {
                    d.child(caption(p, text).min_w_0().truncate().text_ellipsis_middle())
                })
            };
            picture_choice(
                p,
                format!("thread-form-{full}"),
                self.local(label),
                wide == full,
                picture,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.appearance_change(cx, |prefs| match field {
                    Field::Title => prefs.layout.wrap = full,
                    Field::Environment => prefs.layout.short_host = !full,
                    Field::Branch => prefs.layout.short_branch = !full,
                    _ => {}
                })
            }))
        }));
        let close = |app: &mut App, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<App>| {
            app.settings.prefs.appearance.close_form();
            cx.notify();
        };
        let header = row()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .font_weight(FontWeight::BOLD)
                    .child(format!("Show {name} as")),
            )
            .child(
                button("thread-form-close")
                    .aria_label(self.local("Close"))
                    .w(px(44.))
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(p.panel))
                    .child(symbol(
                        "xmark",
                        16.,
                        true,
                        p.text,
                        include_bytes!("../../resources/icons/x.svg"),
                    ))
                    .on_click(cx.listener(close)),
            );
        let body = column()
            .occlude()
            .bg(rgb(p.bg))
            .rounded_t(px(28.))
            .p(px(17.5))
            .pb(px(32.))
            .gap(px(14.))
            .child(header)
            .child(choices)
            .when(
                field != Field::Title && !layout.lanes[3].contains(&field),
                |d| {
                    d.child(
                        button("thread-form-hide")
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(p.panel))
                            .child(format!("Hide {name}"))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.appearance_change(cx, |prefs| {
                                    prefs.close_form();
                                    for (lane, line) in prefs.layout.lanes[..3].iter().enumerate() {
                                        if let Some(index) = line.iter().position(|f| *f == field) {
                                            prefs.moving = Some((lane, index));
                                            prefs.move_field(3);
                                            break;
                                        }
                                    }
                                })
                            })),
                    )
                },
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .justify_end()
                .child(
                    div()
                        .id("thread-form-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(gpui::rgba(0x00000070))
                        .on_click(cx.listener(close)),
                )
                .child(body),
        )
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
                        picture_choice(
                            p,
                            format!("height-{equal}"),
                            self.local(label),
                            selected,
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
                                        .children([0.52, 0.84, 0.67].into_iter().take(count).map(
                                            |w| {
                                                div()
                                                    .h(px(3.))
                                                    .w(relative(w))
                                                    .rounded_full()
                                                    .bg(rgb(p.muted))
                                            },
                                        ))
                                })),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.appearance_change(cx, |p| p.layout.equal = equal)
                        }))
                    },
                ));
        let reset = button("reset-thread-layout")
            .bg(rgb(p.panel))
            .rounded_full()
            .justify_center()
            .child(self.local("Reset to default"))
            .when(a.layout.is_default(), |d| d.opacity(0.4))
            .when(!a.layout.is_default(), |d| {
                d.on_click(cx.listener(|app, _, _, cx| {
                    app.appearance_change(cx, |p| {
                        p.layout = Layout::default();
                        p.moving = None;
                    })
                }))
            });
        column().text_color(rgb(p.text)).gap(px(12.))
            .child(row().justify_between().child(caption(p,"Preview"))
                .child(button("randomize-preview").gap_1().text_size(px(13.)).text_color(rgb(p.accent))
                    .child(refresh(13., p.accent)).child("Randomize")
                    .on_click(cx.listener(move|app,_,_,cx|{let a=&mut app.settings.prefs.appearance;a.sample=(a.sample+1+now_ms() as usize%6)%7;cx.notify();}))))
            .child(preview_tabs).child(preview)
            .child(row().justify_between().child(caption(p,"Layout"))
                .child(button("add-spacer").text_size(px(13.)).text_color(rgb(p.accent)).child("+ Spacer")
                    .on_click(cx.listener(|app,_,_,cx|app.appearance_change(cx,|p|{
                        p.layout.lanes[2].push(Field::Space);
                        p.moving=None;
                    })))))
            .child(panel(p).py_2().child(lanes))
            .child(caption(p,self.local("Touch and hold an item to drag it to another line, or to Hidden to hide it. Tap the title, Branch or Environment to change how it shows. A thread's status, such as Working or Done, shows in place of its time. With the time hidden, the status stays at the end of the top line.")).px_2())
            .child(section(p,"Row height",heights))
            .child(reset)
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
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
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
        view.read_with(cx, |app, _| {
            let prefs = &app.settings.prefs.appearance;
            assert!(!prefs.word_break);
            assert_eq!(Size::Terminal.value(prefs), 10.5);
        });
        tap(cx, "usage-limits-show-used");
        tap(cx, "mode-Dark");
        tap(cx, "theme-Ocean-false");
        tap(cx, "text-size-more");
        tap(cx, "terminal-custom");
        tap(cx, "terminal-size-more");
        tap(cx, "word-break");
        tap(cx, "appearance-thread-rows");
        view.update(cx, |app, _| {
            let prefs = &app.settings.prefs.appearance;
            assert_eq!(prefs.mode, Mode::Dark);
            assert_eq!(prefs.dark, Theme::Ocean);
            assert_eq!(prefs.light, Theme::Code);
            assert_eq!(prefs.size, 17);
            assert_eq!(prefs.terminal, Some(11.5));
            assert!(prefs.word_break);
        });
        tap(cx, "layout-0-1");
        assert!(cx.debug_bounds("thread-form-hide").is_none());
        tap(cx, "thread-form-false");
        tap(cx, "thread-form-close");
        tap(cx, "layout-3-1");
        assert!(cx.debug_bounds("thread-form-hide").is_none());
        tap(cx, "thread-form-false");
        tap(cx, "thread-form-close");
        tap(cx, "layout-2-0");
        tap(cx, "thread-form-false");
        tap(cx, "thread-form-hide");
        view.read_with(cx, |app, _| {
            let prefs = &app.settings.prefs.appearance;
            assert!(prefs.form.is_none());
            let layout = &prefs.layout;
            assert!(!layout.wrap && layout.short_host && layout.short_branch);
            assert_eq!(layout.lanes[3].last(), Some(&Field::Environment));
        });
        tap(cx, "add-spacer");
        view.read_with(cx, |app, _| {
            let lanes = &app.settings.prefs.appearance.layout.lanes;
            assert_eq!(lanes[0][1], Field::Title);
            assert_eq!(lanes[2].last(), Some(&Field::Space));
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
            assert_eq!(loaded.appearance.terminal, Some(11.5));
            let prefs = &app.settings.prefs.appearance;
            assert!(prefs.layout.equal && prefs.layout.lanes[1].is_empty());
            assert!(prefs.layout.is_default());
            assert!(serde_json::to_value(prefs).unwrap().get("layout").is_none());
            assert_eq!(prefs.size, 17);
        });
    }

    #[test]
    fn saved_hidden_title_returns_to_middle_without_losing_user_preferences() {
        let prefs: Preferences = serde_json::from_str(
            r#"{"terminal":12,"word_break":true,"layout":{"lanes":[["Icon"],["Time"],[],["Project","Title"]]}}"#,
        )
        .unwrap();
        assert_eq!(prefs.layout.lanes[1], [Field::Time, Field::Title]);
        assert_eq!(prefs.layout.lanes[3], [Field::Project]);
        assert_eq!(Size::Terminal.value(&prefs), 12.);
        assert!(prefs.word_break);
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
