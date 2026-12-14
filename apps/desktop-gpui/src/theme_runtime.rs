use crate::settings_themes::{ThemeAppearance, default_colors, parse_css_color_alpha};
use gpui::{App, Global, Hsla, Rgba};
use gpui_component::{Theme, ThemeMode};
use std::collections::BTreeMap;

#[derive(PartialEq)]
pub(crate) struct Palette {
    mode: ThemeMode,
    colors: BTreeMap<String, Hsla>,
}

impl Global for Palette {}

impl Palette {
    pub(crate) fn apply(
        mode: ThemeMode,
        overrides: Option<&BTreeMap<String, String>>,
        cx: &mut App,
    ) {
        let appearance = if mode.is_dark() {
            ThemeAppearance::Dark
        } else {
            ThemeAppearance::Light
        };
        let mut colors = BTreeMap::new();
        for (role, value) in default_colors(appearance)
            .iter()
            .chain(overrides.into_iter().flatten())
        {
            if let Some(([r, g, b], a)) = parse_css_color_alpha(value) {
                colors.insert(role.clone(), Rgba { r, g, b, a }.into());
            }
        }
        let palette = Self { mode, colors };
        if cx.try_global::<Self>() == Some(&palette) && Theme::global(cx).mode == mode {
            return;
        }
        if Theme::global(cx).mode != mode {
            Theme::change(mode, None, cx);
        }
        Theme::update(cx, |theme| {
            let c = |role| palette.color(role);
            theme.background = c("canvas");
            theme.foreground = c("text");
            theme.muted = c("muted");
            theme.muted_foreground = c("mutedForeground");
            theme.accent = c("accentSurface");
            theme.accent_foreground = c("accentSurfaceForeground");
            theme.border = c("border");
            theme.input = c("input");
            theme.caret = c("focus");
            theme.ring = c("focus");
            theme.selection = c("accentSurface");
            theme.link = c("accent");
            theme.link_hover = c("messageActionHover");
            theme.link_active = c("accent");
            theme.primary = c("accent");
            theme.primary_foreground = c("accentForeground");
            theme.primary_hover = c("messageActionHover");
            theme.primary_active = c("messageActionHover");
            theme.secondary = c("secondary");
            theme.secondary_foreground = c("secondaryForeground");
            theme.secondary_hover = c("accentSurface");
            theme.secondary_active = c("accentSurface");
            theme.danger = c("error");
            theme.danger_hover = c("errorForeground");
            theme.danger_active = c("errorForeground");
            theme.danger_foreground = c("accentForeground");
            theme.warning = c("warning");
            theme.warning_hover = c("warningSurface");
            theme.warning_active = c("warningSurface");
            theme.warning_foreground = c("warningForeground");
            theme.info = c("update");
            theme.info_hover = c("updateSurface");
            theme.info_active = c("updateSurface");
            theme.info_foreground = c("updateForeground");
            theme.popover = c("surfaceOverlay");
            theme.popover_foreground = c("text");
            theme.button = c("surfaceRaised");
            theme.button_hover = c("accentSurface");
            theme.button_active = c("accentSurface");
            theme.button_foreground = c("text");
            theme.button_primary = theme.primary;
            theme.button_primary_hover = theme.primary_hover;
            theme.button_primary_active = theme.primary_active;
            theme.button_primary_foreground = theme.primary_foreground;
            theme.button_secondary = theme.secondary;
            theme.button_secondary_hover = theme.secondary_hover;
            theme.button_secondary_active = theme.secondary_active;
            theme.button_secondary_foreground = theme.secondary_foreground;
            theme.button_danger = theme.danger;
            theme.button_danger_hover = theme.danger_hover;
            theme.button_danger_active = theme.danger_active;
            theme.button_danger_foreground = theme.danger_foreground;
            theme.button_warning = theme.warning;
            theme.button_warning_hover = theme.warning_hover;
            theme.button_warning_active = theme.warning_active;
            theme.button_warning_foreground = theme.warning_foreground;
            theme.button_info = theme.info;
            theme.button_info_hover = theme.info_hover;
            theme.button_info_active = theme.info_active;
            theme.button_info_foreground = theme.info_foreground;
            theme.sidebar = c("sidebar");
            theme.sidebar_foreground = c("sidebarForeground");
            theme.sidebar_border = c("sidebarBorder");
            theme.sidebar_accent = c("sidebarRowHover");
            theme.sidebar_accent_foreground = c("sidebarMutedForeground");
            theme.sidebar_primary = c("sidebarRowSelected");
            theme.sidebar_primary_foreground = c("sidebarForeground");
            theme.title_bar = c("toolbar");
            theme.title_bar_border = c("toolbarBorder");
            theme.status_bar = c("chrome");
            theme.status_bar_border = c("border");
            theme.scrollbar_thumb = c("terminalScrollbar");
            theme.scrollbar_thumb_hover = c("terminalScrollbarHover");
            theme.colors.list = c("surface");
            theme.list_even = c("surfaceRaised");
            theme.list_head = c("surfaceRaised");
            theme.list_hover = c("accentSurface");
            theme.list_active = c("accentSurface");
            theme.list_active_border = c("focus");
            theme.list_highlight_foreground = c("searchMatchForeground");
            theme.switch = c("input");
            theme.switch_thumb = c("messageActionForeground");
            theme.skeleton = c("muted");
        });
        cx.set_global(palette);
    }

    pub(crate) fn current(cx: &App) -> Option<&Self> {
        cx.try_global()
    }

    pub(crate) fn color(&self, role: &str) -> Hsla {
        self.colors[role]
    }
}

pub(crate) fn color(cx: &App, role: &str, fallback: Hsla) -> Hsla {
    Palette::current(cx).map_or(fallback, |palette| palette.color(role))
}
