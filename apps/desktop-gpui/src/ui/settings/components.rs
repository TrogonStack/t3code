//! Reusable pieces of the Settings route: `settingsLayout.tsx`, `SettingsGroup.tsx`, and the
//! `Switch`, `Select` and `Button` primitives they hold.

use super::tokens::Tokens;
use super::*;
use crate::settings_appearance::{Slide, slide_value};
use gpui::{
    Bounds, BoxShadow, ClickEvent, DragMoveEvent, ElementId, FocusHandle, KeyDownEvent,
    MouseButton, Pixels, canvas, point, relative,
};
use std::cell::Cell;
use std::rc::Rc;

pub(super) type Toggle = Rc<dyn Fn(&mut Window, &mut App)>;
pub(super) type KeyHandler = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App)>;
pub(super) type PickHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub(super) type HoverHandler = Rc<dyn Fn(usize, &mut App)>;

/// A tab stop kept across frames, keyed by the control's id.
pub(super) fn tab_stop(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle().tab_stop(true))
        .read(cx)
        .clone()
}

pub(super) fn focus_visible(handle: &FocusHandle, window: &Window) -> bool {
    handle.is_focused(window) && window.last_input_was_keyboard()
}

/// `focus-visible:ring-2 ring-inset ring-ring ring-offset-1 ring-offset-background`
/// (switch.tsx, button.tsx): a 2px ring inside the control, over a 1px line in the background.
pub(super) fn focus_ring(radius: f32, cx: &App) -> gpui::Div {
    let theme = Tokens::of(cx);
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .border_1()
        .border_color(theme.background)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px((radius - 1.).max(0.)))
                .border_2()
                .border_color(theme.ring),
        )
}

/// `SettingsSection` (settingsLayout.tsx): `space-y-2.5`, the title row `min-h-7 px-4`, the title
/// `text-base font-semibold`.
pub(super) fn section(title: impl IntoElement, group: impl IntoElement) -> gpui::Div {
    section_with_action(title, None, group)
}

/// `SettingsSection` with a `headerAction` at the right end of the title row.
pub(super) fn section_with_action(
    title: impl IntoElement,
    action: Option<AnyElement>,
    group: impl IntoElement,
) -> gpui::Div {
    v_flex()
        .gap(px(10.))
        .child(
            h_flex()
                .min_h(px(28.))
                .items_start()
                .justify_between()
                .gap_4()
                .px_4()
                .child(
                    h_flex()
                        .min_h(px(28.))
                        .items_center()
                        .gap_2()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    h_flex()
                        .min_h(px(28.))
                        .min_w(px(28.))
                        .items_center()
                        .justify_end()
                        .children(action),
                ),
        )
        .child(group)
}

/// `SettingsGroup` (SettingsGroup.tsx): `rounded-xl border border-border/60 bg-card/40 shadow-xs/5`
/// with `border-border/50` between rows.
pub(super) fn group(rows: Vec<AnyElement>, cx: &App) -> gpui::Div {
    divided(card(cx), rows, cx)
}

/// A text row inside a `SettingsGroup`: `<p className="px-4 py-2.5 text-xs text-muted-foreground">`
/// for an intro note (`small`), or `py-2 text-sm` for an empty state.
pub(super) fn note_row(text: impl IntoElement, small: bool, cx: &App) -> gpui::Div {
    let row = div()
        .px_4()
        .text_color(Tokens::of(cx).muted_foreground)
        .child(text);
    if small {
        row.py(px(10.)).text_xs().line_height(px(16.))
    } else {
        row.py(px(8.)).text_sm().line_height(px(20.))
    }
}

/// A `SettingsGroup` inside `[data-provider-detail]` (index.css): no border, fill or shadow, the
/// row dividers stay.
pub(super) fn flat_group(rows: Vec<AnyElement>, cx: &App) -> gpui::Div {
    divided(
        v_flex()
            .relative()
            .rounded(px(12.))
            .border_1()
            .border_color(gpui::transparent_black()),
        rows,
        cx,
    )
}

/// The frame of a `SettingsGroup` without its rows.
pub(super) fn card(cx: &App) -> gpui::Div {
    let theme = Tokens::of(cx);
    v_flex()
        .relative()
        .rounded(px(12.))
        .border_1()
        .border_color(theme.border.opacity(0.6))
        .bg(theme.card.opacity(0.4))
        .shadow(vec![BoxShadow {
            color: gpui::black().opacity(0.05),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }])
}

fn divided(mut card: gpui::Div, rows: Vec<AnyElement>, cx: &App) -> gpui::Div {
    let divider = Tokens::of(cx).border.opacity(0.5);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(div().h(px(1.)).w_full().bg(divider));
        }
        card = card.child(row);
    }
    card
}

/// `SettingsRow` (settingsLayout.tsx): `px-4 py-3`, the columns `minmax(0,1fr) minmax(10rem,auto)`
/// with `gap-8` from a 32rem container, stacked with `gap-3` below it.
pub(super) fn row(
    title: impl IntoElement,
    description: impl IntoElement,
    reset: Option<AnyElement>,
    control: AnyElement,
    wide: bool,
    cx: &App,
) -> gpui::Div {
    row_with(title, description, reset, control, None, None, wide, cx)
}

/// A `SettingsRow` with `children`: `pt-3 pb-1` and the content under the row's columns.
pub(super) fn row_with_preview(
    title: impl IntoElement,
    description: impl IntoElement,
    reset: Option<AnyElement>,
    control: AnyElement,
    preview: AnyElement,
    wide: bool,
    cx: &App,
) -> gpui::Div {
    row_with(
        title,
        description,
        reset,
        control,
        Some(preview),
        None,
        wide,
        cx,
    )
}

/// A `SettingsRow` with `status`: `pt-0.5 text-xs text-muted-foreground` under the description.
pub(super) fn row_with_status(
    title: impl IntoElement,
    description: impl IntoElement,
    status: Option<SharedString>,
    control: AnyElement,
    wide: bool,
    cx: &App,
) -> gpui::Div {
    row_with(title, description, None, control, None, status, wide, cx)
}

/// A `SettingsRow` with both `status` and `children`, as the sandbox reservation rows use.
pub(super) fn row_with_status_preview(
    title: impl IntoElement,
    description: impl IntoElement,
    status: Option<SharedString>,
    control: AnyElement,
    preview: AnyElement,
    wide: bool,
    cx: &App,
) -> gpui::Div {
    row_with(
        title,
        description,
        None,
        control,
        Some(preview),
        status,
        wide,
        cx,
    )
}

/// A `SettingsRow` with both `status` and `resetAction` (the Continue threads row).
pub(super) fn row_with_status_reset(
    title: impl IntoElement,
    description: impl IntoElement,
    status: Option<SharedString>,
    reset: Option<AnyElement>,
    control: AnyElement,
    wide: bool,
    cx: &App,
) -> gpui::Div {
    row_with(title, description, reset, control, None, status, wide, cx)
}

#[allow(clippy::too_many_arguments)]
fn row_with(
    title: impl IntoElement,
    description: impl IntoElement,
    reset: Option<AnyElement>,
    control: AnyElement,
    preview: Option<AnyElement>,
    status: Option<SharedString>,
    wide: bool,
    cx: &App,
) -> gpui::Div {
    let theme = Tokens::of(cx);
    let heading = h_flex()
        .min_h(px(20.))
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(title),
        )
        .child(div().size(px(20.)).flex_shrink_0().children(reset));
    let text = v_flex().min_w_0().flex_1().gap_1().child(heading).child(
        div()
            .max_w(px(672.))
            .text_xs()
            .line_height(px(18.))
            .text_color(theme.muted_foreground)
            .child(description),
    );
    let text = text.children(status.map(|status| {
        div()
            .pt(px(2.))
            .text_xs()
            .line_height(px(18.))
            .text_color(theme.muted_foreground)
            .child(status)
    }));
    let control = h_flex()
        .min_w_0()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .justify_end()
        .child(control);
    let inner = if wide {
        h_flex()
            .items_center()
            .gap(px(32.))
            .child(text)
            .child(div().min_w(px(160.)).child(control))
    } else {
        v_flex().gap_3().child(text).child(control)
    };
    let framed = div().px_4();
    let framed = if preview.is_some() {
        framed.pt_3().pb_1()
    } else {
        framed.py_3()
    };
    framed.child(inner).children(preview)
}

/// Hover state of a `TooltipPopup side="top"`, shared by the control that opens it.
#[derive(Default)]
struct TipState {
    shown: bool,
    epoch: u64,
}

/// Base UI's default `Tooltip.Root` open delay.
const TIP_DELAY: std::time::Duration = std::time::Duration::from_millis(600);

/// `TooltipPopup` (tooltip.tsx:120-157): above the trigger, `sideOffset` 4, centered, a
/// `rounded-md border bg-popover shadow-md/5 text-xs` box with `px-2 py-1` and `leading-snug`.
fn tip_popup(text: String, cx: &App) -> gpui::Div {
    let theme = Tokens::of(cx);
    div()
        .absolute()
        .bottom_full()
        .mb(px(4.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px_2()
                .py_1()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_xs()
                .line_height(px(15.))
                .text_color(theme.foreground)
                .shadow(vec![BoxShadow {
                    color: gpui::black().opacity(0.05),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(6.),
                    spread_radius: px(-1.),
                    inset: false,
                }])
                .child(text),
        )
}

/// `PolicyTooltip` (settingsLayout.tsx): a `size-5` ghost info button whose `max-w-80` tooltip
/// opens above it after 200ms of hover or on keyboard focus.
pub(super) fn info_tip(
    id: &'static str,
    text: &'static str,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = ElementId::from(id);
    let handle = tab_stop(&key, window, cx);
    let visible = focus_visible(&handle, window);
    let tip = window.use_keyed_state(ElementId::from((key.clone(), "tip")), cx, |_, _| {
        TipState::default()
    });
    let shown = tip.read(cx).shown || visible;
    let theme = Tokens::of(cx);
    let (muted, hover, foreground) = (theme.muted_foreground, theme.accent, theme.foreground);
    let ring = focus_ring(4., cx);
    let popup = shown.then(|| {
        gpui::deferred(
            div()
                .absolute()
                .bottom_full()
                .mb(px(4.))
                .left(px(-150.))
                .w(px(320.))
                .px_2()
                .py_1()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_xs()
                .line_height(px(15.))
                .text_color(theme.foreground)
                .shadow(vec![BoxShadow {
                    color: gpui::black().opacity(0.05),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(6.),
                    spread_radius: px(-1.),
                    inset: false,
                }])
                .child(text),
        )
    });
    let hovered_tip = tip.clone();
    div()
        .id(key)
        .debug_selector(|| id.to_owned())
        .track_focus(&handle)
        .relative()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .text_color(muted)
        .hover(move |style| style.bg(hover).text_color(foreground))
        .on_hover(move |entered, window, cx| {
            let epoch = hovered_tip.update(cx, |state, _| {
                state.epoch += 1;
                state.shown = false;
                state.epoch
            });
            window.refresh();
            if !*entered {
                return;
            }
            let tip = hovered_tip.clone();
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(200))
                        .await;
                    cx.update(|window, cx| {
                        tip.update(cx, |state, _| state.shown = state.epoch == epoch);
                        window.refresh();
                    })
                    .ok();
                })
                .detach();
        })
        .child(Icon::new(Icons::Info).size(px(14.)))
        .children(popup)
        .when(visible, |button| button.child(ring))
        .into_any_element()
}

/// `SettingResetButton` (settingsLayout.tsx:548-580): `Button size="icon-micro" variant="ghost-muted"`
/// (`size-5 rounded-sm`, muted, `bg-accent` and foreground on hover) holding a `size-3` Undo2,
/// with a "Reset to default" tooltip above it that opens after 600ms of hover or on keyboard focus.
pub(super) fn reset_button(
    id: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    reset_button_labeled(id, "Reset to default", on_click, window, cx)
}

/// `reset_button` with the tooltip of a `SettingResetButton` that has a `label` or a custom one.
pub(super) fn reset_button_labeled(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = ElementId::from(id);
    let handle = tab_stop(&key, window, cx);
    let visible = focus_visible(&handle, window);
    let tip = window.use_keyed_state(ElementId::from((key.clone(), "tip")), cx, |_, _| {
        TipState::default()
    });
    let shown = tip.read(cx).shown || visible;
    let theme = Tokens::of(cx);
    let (muted, hover, foreground) = (theme.muted_foreground, theme.accent, theme.foreground);
    let ring = focus_ring(4., cx);
    let label = crate::localization::settings_text(label);
    let popup = shown.then(|| gpui::deferred(tip_popup(label, cx)));
    let (hovered_tip, clicked_tip) = (tip.clone(), tip.clone());
    div()
        .id(key)
        .debug_selector(|| id.to_owned())
        .track_focus(&handle)
        .relative()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .text_color(muted)
        .cursor_pointer()
        .hover(move |style| style.bg(hover).text_color(foreground))
        .on_hover(move |entered, window, cx| {
            let epoch = hovered_tip.update(cx, |state, _| {
                state.epoch += 1;
                state.shown = false;
                state.epoch
            });
            window.refresh();
            if !*entered {
                return;
            }
            let tip = hovered_tip.clone();
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor().timer(TIP_DELAY).await;
                    cx.update(|window, cx| {
                        tip.update(cx, |state, _| state.shown = state.epoch == epoch);
                        window.refresh();
                    })
                    .ok();
                })
                .detach();
        })
        .on_click(move |event, window, cx| {
            clicked_tip.update(cx, |state, _| {
                state.epoch += 1;
                state.shown = false;
            });
            on_click(event, window, cx);
        })
        .child(Icon::new(Icons::Undo2).size(px(12.)))
        .children(popup)
        .when(visible, |button| button.child(ring))
        .into_any_element()
}

/// `Switch` (switch.tsx) at the desktop size: a 30x18 track with 2px padding and a 14px thumb
/// that travels 12px. Space and Enter toggle it.
pub(super) fn switch(
    id: impl Into<ElementId>,
    checked: bool,
    on_toggle: Toggle,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    scoped_switch(id, Some(checked), on_toggle, window, cx)
}

/// A scoped switch centers its thumb when the selected machines disagree.
pub(super) fn scoped_switch(
    id: impl Into<ElementId>,
    state: Option<bool>,
    on_toggle: Toggle,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = id.into();
    let handle = tab_stop(&key, window, cx);
    switch_state_with_focus(key, state, on_toggle, handle, window, cx)
}

/// `switch` with a caller-owned focus handle, so a row can observe the switch leaving focus.
pub(super) fn switch_with_focus(
    key: ElementId,
    checked: bool,
    on_toggle: Toggle,
    handle: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    switch_state_with_focus(key, Some(checked), on_toggle, handle, window, cx)
}

fn switch_state_with_focus(
    key: ElementId,
    state: Option<bool>,
    on_toggle: Toggle,
    handle: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let checked = state == Some(true);
    let offset = match state {
        Some(true) => 12.,
        Some(false) => 0.,
        None => 6.,
    };
    let visible = focus_visible(&handle, window);
    let theme = Tokens::of(cx);
    let track = if checked { theme.primary } else { theme.input };
    let thumb = if checked || !theme.dark {
        theme.background
    } else {
        theme.muted_foreground
    };
    let ring = focus_ring(9., cx);
    let click = on_toggle.clone();
    div()
        .id(key)
        .track_focus(&handle)
        .relative()
        .w(px(30.))
        .h(px(18.))
        .flex_shrink_0()
        .rounded_full()
        .p(px(2.))
        .bg(track)
        .cursor_pointer()
        .on_click(move |_, window, cx| click(window, cx))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                cx.stop_propagation();
                on_toggle(window, cx);
            }
        })
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .bg(thumb)
                .ml(px(offset))
                .when(state.is_none(), |thumb| thumb.opacity(0.7))
                .shadow(vec![BoxShadow {
                    color: gpui::black().opacity(0.05),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                    inset: false,
                }]),
        )
        .when(visible, |track| track.child(ring))
        .into_any_element()
}

/// The `size="sm"` select trigger (select.tsx): `min-h-7 rounded-lg border`, `text-sm`, a
/// 14px chevron at 70% opacity.
#[derive(IntoElement)]
pub(super) struct SelectTrigger {
    id: ElementId,
    label: SharedString,
    width: f32,
    handle: FocusHandle,
    open: bool,
    on_key: KeyHandler,
    leading: Option<AnyElement>,
    content: Option<AnyElement>,
    auto_width: bool,
    debug_id: Option<&'static str>,
}

impl SelectTrigger {
    /// Replaces the label with an element, as `SelectValue` renders a function child.
    pub(super) fn content(mut self, content: AnyElement) -> Self {
        self.content = Some(content);
        self
    }

    /// `w-auto`: the trigger is as wide as its label instead of `width`.
    pub(super) fn auto_width(mut self) -> Self {
        self.auto_width = true;
        self
    }

    pub(super) fn debug_id(mut self, id: &'static str) -> Self {
        self.debug_id = Some(id);
        self
    }

    /// Content before the label, as the diff colors select puts its two dots.
    pub(super) fn leading(mut self, leading: AnyElement) -> Self {
        self.leading = Some(leading);
        self
    }

    pub(super) fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        width: f32,
        handle: FocusHandle,
        on_key: KeyHandler,
    ) -> Self {
        let id = id.into();
        Self {
            id,
            label: label.into(),
            width,
            handle,
            open: false,
            on_key,
            leading: None,
            content: None,
            auto_width: false,
            debug_id: None,
        }
    }
}

impl Selectable for SelectTrigger {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for SelectTrigger {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Tokens::of(cx);
        // `dark:bg-input/32`; light is `bg-background`.
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        let on_key = self.on_key;
        let debug_id = self.debug_id;
        // `focus-visible:border-ring focus-visible:ring-[3px] ring-ring/24 ring-inset`, and
        // `shadow-none` while focused or pressed.
        let focus_visible = !self.open && focus_visible(&self.handle, window);
        let shadow = if focus_visible {
            vec![BoxShadow {
                color: theme.ring.opacity(0.24),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: true,
            }]
        } else if self.open {
            Vec::new()
        } else {
            vec![BoxShadow {
                color: gpui::black().opacity(0.05),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            }]
        };
        let trigger = h_flex()
            .id(self.id)
            .track_focus(&self.handle)
            .when(!self.auto_width, |trigger| trigger.w(px(self.width)))
            .max_w_full()
            .min_h(px(28.))
            .items_center()
            .gap(px(6.))
            .px(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(if focus_visible {
                theme.ring
            } else {
                theme.input
            })
            .bg(background)
            .text_sm()
            .text_color(theme.foreground)
            .cursor_pointer()
            .shadow(shadow)
            .on_key_down(move |event, window, cx| on_key(event, window, cx))
            .children(self.leading)
            .child(
                div()
                    .min_w_0()
                    .when(!self.auto_width, |label| label.flex_1())
                    .truncate()
                    .child(
                        self.content
                            .unwrap_or_else(|| self.label.into_any_element()),
                    ),
            )
            .child(
                div()
                    .mr(px(-4.))
                    .flex_shrink_0()
                    .opacity(0.7)
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(Icons::ChevronDown).size(px(14.))),
            );
        match debug_id {
            Some(id) => trigger.debug_selector(|| id.to_owned()),
            None => trigger,
        }
    }
}

/// The select popup (select.tsx:94-118, 144-167): `dropdown-glass` (index.css:454-465) on a
/// `rounded-lg` shell with `p-1`, items `min-h-7 rounded-sm px-2 py-1 text-sm`, the chosen item at
/// `foreground/[0.08]` and the highlighted one on `accent`. Painted opaque, as the web does where
/// backdrop blur is unsupported.
pub(super) struct Menu {
    pub id: &'static str,
    pub labels: Vec<SharedString>,
    pub icons: Vec<Option<Icons>>,
    pub headings: Vec<(usize, SharedString)>,
    /// A muted second line under an item's label.
    pub descriptions: Vec<Option<SharedString>>,
    pub selected: usize,
    pub highlighted: usize,
    pub width: f32,
    pub on_pick: PickHandler,
    pub on_hover: HoverHandler,
}

pub(super) fn select_menu(menu: &Menu, cx: &App) -> gpui::Div {
    menu_items(menu, false, None, &[], cx)
}

pub(super) fn select_menu_with_disabled(
    menu: &Menu,
    disabled: Option<usize>,
    cx: &App,
) -> gpui::Div {
    menu_items(menu, false, disabled, &[], cx)
}

/// `select_menu` with more than one row disabled, as a managed runtime-mode ceiling needs.
pub(super) fn select_menu_with_disabled_rows(
    menu: &Menu,
    disabled: &[bool],
    cx: &App,
) -> gpui::Div {
    menu_items(menu, false, None, disabled, cx)
}

/// `select_menu` with a trailing check on the chosen item (the send shortcut items,
/// SettingsPanels.tsx Chat tab).
pub(super) fn select_menu_checked(menu: &Menu, cx: &App) -> gpui::Div {
    menu_items(menu, true, None, &[], cx)
}

/// The shell shared by the select popup and the Thread details menu: `rounded-lg border p-1`
/// on `popover`, with the deep, tight popup shadow.
pub(super) fn popup_shell(width: f32, cx: &App) -> gpui::Div {
    let theme = Tokens::of(cx);
    let shadow = if theme.dark {
        (18., 44., 0.8)
    } else {
        (16., 40., 0.55)
    };
    v_flex()
        .min_w(px(width))
        .p_1()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.foreground.opacity(0.1))
        .bg(theme.popover)
        .shadow(vec![BoxShadow {
            color: gpui::black().opacity(shadow.2),
            offset: point(px(0.), px(shadow.0)),
            blur_radius: px(shadow.1),
            spread_radius: px(-18.),
            inset: false,
        }])
}

fn menu_items(
    menu: &Menu,
    check: bool,
    disabled_at: Option<usize>,
    disabled_rows: &[bool],
    cx: &App,
) -> gpui::Div {
    let Menu {
        id,
        labels,
        icons,
        headings,
        descriptions,
        selected,
        highlighted,
        width,
        on_pick,
        on_hover,
    } = menu;
    let (selected, highlighted, id) = (*selected, *highlighted, *id);
    let theme = Tokens::of(cx);
    let (accent, accent_foreground, chosen) = (
        theme.accent,
        theme.accent_foreground,
        theme.foreground.opacity(0.08),
    );
    let muted = theme.muted_foreground;
    let mut items: Vec<AnyElement> = Vec::new();
    for (index, label) in labels.iter().enumerate() {
        if let Some((_, heading)) = headings.iter().find(|(at, _)| *at == index) {
            items.push(
                div()
                    .px_2()
                    .py(px(6.))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .child(heading.clone())
                    .into_any_element(),
            );
        }
        let pick = on_pick.clone();
        let hover = on_hover.clone();
        let described = descriptions.get(index).cloned().flatten();
        let row_disabled = disabled_at == Some(index) || disabled_rows.get(index) == Some(&true);
        let content = match (icons.get(index).cloned().flatten(), described) {
            (icon, Some(description)) => v_flex()
                .gap(px(2.))
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .when_some(icon, |row, icon| {
                            row.child(Icon::new(icon).size(px(14.)).text_color(muted))
                        })
                        .child(div().font_weight(FontWeight::MEDIUM).child(label.clone())),
                )
                .child(
                    div()
                        .text_xs()
                        .line_height(px(16.))
                        .text_color(muted)
                        .child(description),
                )
                .into_any_element(),
            (Some(icon), None) => h_flex()
                .items_center()
                .gap_2()
                .child(Icon::new(icon).size(px(16.)))
                .child(label.clone())
                .into_any_element(),
            // A tab splits a label from the muted detail at the item's end (the viewport presets).
            (None, None) => match label.split_once('\t') {
                Some((name, detail)) => h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(name.to_owned())
                    .child(div().text_xs().text_color(muted).child(detail.to_owned()))
                    .into_any_element(),
                None => label.clone().into_any_element(),
            },
        };
        items.push(
            div()
                .id((id, index))
                .debug_selector(|| format!("{id}-{index}"))
                .min_h(px(28.))
                .flex()
                .items_center()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .text_sm()
                .when(index == selected, |item| item.bg(chosen))
                .when(index == highlighted && !row_disabled, |item| {
                    item.bg(accent).text_color(accent_foreground)
                })
                .when(row_disabled, |item| item.opacity(0.5))
                .when(!row_disabled, |item| {
                    item.cursor_pointer()
                        .on_hover(move |entered, _, cx| {
                            if *entered {
                                hover(index, cx);
                            }
                        })
                        .on_click(move |_, window, cx| pick(index, window, cx))
                })
                .when(check, |item| item.justify_between().gap_4())
                .child(content)
                .when(check && index == selected, |item| {
                    item.child(Icon::new(IconName::Check).size(px(16.)))
                })
                .into_any_element(),
        );
    }
    popup_shell(*width, cx).children(items)
}

/// `Button variant="ghost"` (button.tsx:59-60): `rounded-[--control-radius]` (8px), a transparent
/// border, `text-foreground`, `bg-accent` on hover, and the icon in `--contrast-muted-foreground`.
pub(super) fn ghost_button(id: &'static str, enabled: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let theme = Tokens::of(cx);
    let accent = theme.accent;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_color(theme.foreground)
        .when(enabled, |button| {
            button.cursor_pointer().hover(move |style| style.bg(accent))
        })
        .when(!enabled, |button| button.opacity(0.64))
}

/// `AppRouteModalClose`: `Button size="icon-sm" variant="ghost"` with a 14px X (`sm:size-7`).
pub(super) fn close_button(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    let muted = Tokens::of(cx).muted_foreground;
    ghost_button(id, true, cx)
        .size(px(28.))
        .flex_shrink_0()
        .tooltip(tooltip(tr("Close (Esc)")))
        .child(
            div()
                .text_color(muted)
                .child(Icon::new(IconName::Close).size(px(14.))),
        )
}

/// `AdvancedSettings` (AdvancedSettings.tsx:11-42): a `min-h-10 px-4` trigger with a 14px chevron
/// that turns 90 degrees when open, then the rows under a `border-border/50` rule and dividers.
pub(super) fn disclosure(
    id: &'static str,
    open: bool,
    on_toggle: Toggle,
    rows: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = ElementId::from(id);
    let handle = tab_stop(&key, window, cx);
    let visible = focus_visible(&handle, window);
    let theme = Tokens::of(cx);
    let (muted, foreground, ring) = (theme.muted_foreground, theme.foreground, theme.ring);
    let divider = theme.border.opacity(0.5);
    let click = on_toggle.clone();
    let chevron = Icon::new(IconName::ChevronRight).size(px(14.));
    let chevron = if open {
        chevron.rotate(gpui::radians(std::f32::consts::FRAC_PI_2))
    } else {
        chevron
    };
    let trigger = h_flex()
        .id(key)
        .debug_selector(|| id.to_owned())
        .track_focus(&handle)
        .relative()
        .min_h(px(40.))
        .w_full()
        .items_center()
        .gap(px(6.))
        .px_4()
        .when(!open, |trigger| trigger.rounded_b(px(12.)))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .cursor_pointer()
        .hover(move |style| style.text_color(foreground))
        .on_click(move |_, window, cx| click(window, cx))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                cx.stop_propagation();
                on_toggle(window, cx);
            }
        })
        .child(div().flex_shrink_0().child(chevron))
        .child(localized_advanced_label())
        .when(visible, |trigger| {
            trigger.child(
                div()
                    .absolute()
                    .inset_0()
                    .when(!open, |ring_box| ring_box.rounded_b(px(12.)))
                    .border_2()
                    .border_color(ring),
            )
        });
    let mut panel = v_flex().border_t_1().border_color(divider);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            panel = panel.child(div().h(px(1.)).w_full().bg(divider));
        }
        panel = panel.child(row);
    }
    v_flex()
        .child(trigger)
        .when(open, |disclosure| disclosure.child(panel))
        .into_any_element()
}

fn localized_advanced_label() -> gpui::Div {
    let label = crate::localization::key_or_text("caba0d2991f8a230", "Advanced");
    let selector = format!("settings-advanced-label-{label}");
    div().debug_selector(move || selector.clone()).child(label)
}

/// `Button variant="outline" size="xs"` at the desktop size: `h-6 gap-1 px-[7px] text-xs`, the
/// icon 14px in `--contrast-muted-foreground`. The caller adds the icon and label as children.
pub(super) fn outline_button(
    id: impl Into<gpui::ElementId>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = Tokens::of(cx);
    let (background, hover) = if theme.dark {
        (theme.input.opacity(0.32), theme.input.opacity(0.64))
    } else {
        (theme.popover, theme.accent.opacity(0.5))
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .h(px(24.))
        .px(px(7.))
        .flex_shrink_0()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.input)
        .bg(background)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.foreground)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
}

/// `Button variant="default"` (button.tsx): `bg-primary text-primary-foreground border-primary`,
/// `h-8 px-[11px] text-sm`, 90% on hover. `compact` is the `xs` size, `h-6 px-[7px] text-xs`.
pub(super) fn primary_button(
    id: impl Into<gpui::ElementId>,
    enabled: bool,
    compact: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = Tokens::of(cx);
    let primary = theme.primary;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .h(px(if compact { 24. } else { 32. }))
        .px(px(if compact { 7. } else { 11. }))
        .flex_shrink_0()
        .rounded(px(8.))
        .border_1()
        .border_color(primary)
        .bg(primary)
        .when(compact, |button| button.text_xs())
        .when(!compact, |button| button.text_sm())
        .font_weight(FontWeight::MEDIUM)
        .text_color(gpui::white())
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(primary.opacity(0.9)))
        })
        .when(!enabled, |button| button.opacity(0.64))
}

/// `Button variant="secondary" size="xs"`: `bg-secondary text-secondary-foreground` with a
/// transparent border.
pub(super) fn secondary_button(
    id: impl Into<gpui::ElementId>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = Tokens::of(cx);
    let (background, hover, text) = if theme.dark {
        (
            gpui::white().opacity(0.03),
            gpui::white().opacity(0.06),
            gpui::rgb(0xf5f5f5),
        )
    } else {
        (
            gpui::rgb(0xfafafa).into(),
            gpui::rgb(0xf4f4f5).into(),
            gpui::rgb(0x27272a),
        )
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .h(px(24.))
        .px(px(7.))
        .flex_shrink_0()
        .rounded(px(8.))
        .border_1()
        .border_color(gpui::transparent_black())
        .bg(background)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
}

/// `Kbd` (kbd.tsx): `h-5 min-w-5 rounded px-1 text-xs font-medium` on `foreground/[0.07]`.
pub(super) fn kbd(label: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let theme = Tokens::of(cx);
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(20.))
        .min_w(px(20.))
        .px_1()
        .rounded(px(4.))
        .bg(theme.foreground.opacity(0.07))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .child(label.into())
}

pub(super) type Change = Rc<dyn Fn(u32, &mut Window, &mut App)>;

/// The drag payload of a slider; the id keeps one slider's drag from moving another.
#[derive(Clone)]
struct SliderDrag(ElementId);

impl Render for SliderDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

/// Thumb diameter; the thumb centre travels the track minus this.
const THUMB: f32 = 16.;

/// The value under window x for a slider laid out in `bounds`, with the thumb centre running from
/// 8px in to 8px short of the far edge (index.css:963-1077).
fn slider_value_at(range: Slide, bounds: Bounds<Pixels>, x: Pixels) -> u32 {
    let travel = (f32::from(bounds.size.width) - THUMB).max(1.);
    let ratio = (f32::from(x - bounds.origin.x) - THUMB / 2.) / travel;
    slide_value(range, ratio)
}

/// The `Slider` styling of index.css:963-1077: a 24px row holding a 6px track (`muted-foreground`
/// at 22% under a `primary` fill to the thumb centre, with a 1px border), and a 16px thumb with a
/// 2px `primary` ring on `background`. Click or drag to set, arrow keys step, Home and End jump.
pub(super) fn slider(
    id: &'static str,
    range: Slide,
    value: u32,
    on_change: Change,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = ElementId::from(id);
    let handle = tab_stop(&key, window, cx);
    let visible = focus_visible(&handle, window);
    let measured = window
        .use_keyed_state(ElementId::from((key.clone(), "bounds")), cx, |_, _| {
            Rc::new(Cell::new(Bounds::<Pixels>::default()))
        })
        .read(cx)
        .clone();
    let theme = Tokens::of(cx);
    let ratio = value.saturating_sub(range.min) as f32 / (range.max - range.min) as f32;
    let ratio = ratio.clamp(0., 1.);
    let thumb_shadow = if visible {
        vec![
            BoxShadow {
                color: theme.background,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: true,
            },
            BoxShadow {
                color: theme.ring,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: true,
            },
        ]
    } else {
        vec![BoxShadow {
            color: theme.foreground.opacity(0.12),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }]
    };
    let track = div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(9.))
        .h(px(6.))
        .rounded_full()
        .overflow_hidden()
        .bg(theme.muted_foreground.opacity(0.22))
        .child(
            h_flex()
                .size_full()
                .child(div().w(px(THUMB / 2.)).h_full().bg(theme.primary))
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .child(div().w(relative(ratio)).h_full().bg(theme.primary)),
                ),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .border_1()
                .border_color(theme.border.opacity(0.55)),
        );
    let thumb = div()
        .absolute()
        .top(px(4.))
        .bottom(px(4.))
        .left(px(THUMB / 2.))
        .right(px(THUMB / 2.))
        .child(
            div()
                .absolute()
                .left(relative(ratio))
                .ml(px(-THUMB / 2.))
                .size(px(THUMB))
                .rounded_full()
                .border_2()
                .border_color(theme.primary)
                .bg(theme.background)
                .shadow(thumb_shadow),
        );
    let (down_cell, down_change) = (measured.clone(), on_change.clone());
    let (drag_id, drag_change) = (key.clone(), on_change.clone());
    let key_change = on_change;
    let focus = handle.clone();
    div()
        .id(key.clone())
        .track_focus(&handle)
        .relative()
        .w_full()
        .h(px(24.))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            window.focus(&focus, cx);
            let value = slider_value_at(range, down_cell.get(), event.position.x);
            down_change(value, window, cx);
        })
        .on_drag(SliderDrag(key), |drag, _, _, cx| {
            cx.stop_propagation();
            cx.new(|_| drag.clone())
        })
        .on_drag_move(move |event: &DragMoveEvent<SliderDrag>, window, cx| {
            if event.drag(cx).0 != drag_id {
                return;
            }
            let value = slider_value_at(range, event.bounds, event.event.position.x);
            drag_change(value, window, cx);
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let step = range.step;
            let next = match event.keystroke.key.as_str() {
                "left" | "down" => value.saturating_sub(step).max(range.min),
                "right" | "up" => (value + step).min(range.max),
                "home" => range.min,
                "end" => range.max,
                _ => return,
            };
            cx.stop_propagation();
            key_change(next, window, cx);
        })
        .child(
            canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .child(track)
        .child(thumb)
        .into_any_element()
}
