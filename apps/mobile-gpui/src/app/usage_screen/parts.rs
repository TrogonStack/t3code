use super::super::appearance::Palette;
use crate::usage_data::{Provider, Tint};
use gpui::{Div, SharedString, div, prelude::*, px, rgb};

pub(in crate::app) fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

pub(in crate::app) fn row() -> Div {
    div().flex().items_center().min_w_0()
}

// GPUI rounds half a pixel down and UIKit adds a pixel under each text, so on a 3x
// screen the original's 10.5 pt gap and text heights need these to stay in step.
pub(in crate::app) const GAP: f32 = 32. / 3.;
pub(super) const UNDER_TEXT: f32 = 1. / 3.;

pub(in crate::app) fn text(value: impl Into<SharedString>, size: f32, line: f32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(line))
        .pb(px(UNDER_TEXT))
        .child(value.into())
}

pub(in crate::app) fn small(value: impl Into<SharedString>, color: u32) -> Div {
    text(value, 14., 19.).text_color(rgb(color))
}

pub(in crate::app) fn caption(value: impl Into<SharedString>, color: u32) -> Div {
    text(value, 13., 17.).text_color(rgb(color))
}

pub(in crate::app) fn card(p: &Palette) -> Div {
    column()
        .flex_none()
        .w_full()
        .rounded(px(24.))
        .bg(rgb(p.panel))
        .text_color(rgb(p.text))
}

pub(in crate::app) fn section(
    p: &Palette,
    id: &'static str,
    title: String,
    content: impl IntoElement,
) -> Div {
    column()
        .debug_selector(move || id.into())
        .gap(px(7.))
        .child(small(title, p.muted).px(px(7.)).font_weight(crate::MEDIUM))
        .child(content)
}

pub(in crate::app) fn centered(value: impl Into<SharedString>, p: &Palette) -> Div {
    text(value, 16., 23.)
        .w_full()
        .text_center()
        .text_color(rgb(p.muted))
}

/// Mobile names both Grok drivers itself, so they differ from the shared labels.
pub(in crate::app) fn provider_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Cursor => "Grok Build",
        Provider::Grok => "Grok Build (legacy ACP)",
        other => other.label(),
    }
}

pub(in crate::app) fn provider_color(provider: Provider, p: &Palette) -> u32 {
    match (provider.tint(), p.light) {
        (Tint::Fixed(value), _) => value,
        (Tint::Contrast, false) => 0xe6e6e6,
        (Tint::Contrast, true) => 0x3c3c43,
        (Tint::ContrastSoft, false) => 0xa1a1aa,
        (Tint::ContrastSoft, true) => 0x52525b,
    }
}
