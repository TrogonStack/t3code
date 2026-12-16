use super::components::slider;
use super::devices_panel::widgets::field;
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::tokens::Tokens;
use super::*;
use crate::localization::settings_text as tr;
use crate::providers::normalize_accent;
use gpui::{Anchor, Entity, Subscription};
use gpui_component::input::{InputEvent, InputState};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

pub(super) fn hsv_to_hex(hsv: Hsv) -> String {
    let h = (hsv.h.rem_euclid(360.) / 60.).floor();
    let f = hsv.h.rem_euclid(360.) / 60. - h;
    let s = hsv.s.clamp(0., 1.);
    let v = hsv.v.clamp(0., 1.);
    let p = v * (1. - s);
    let q = v * (1. - f * s);
    let t = v * (1. - (1. - f) * s);
    let (r, g, b) = match h as i32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    format!(
        "#{:02x}{:02x}{:02x}",
        (r * 255.).round() as u8,
        (g * 255.).round() as u8,
        (b * 255.).round() as u8
    )
}

pub(super) fn hex_to_hsv(hex: &str) -> Hsv {
    let Some(color) = normalize_accent(hex) else {
        return Hsv {
            h: 217.,
            s: 0.83,
            v: 0.86,
        };
    };
    let r = ((color >> 16) & 0xff) as f32 / 255.;
    let g = ((color >> 8) & 0xff) as f32 / 255.;
    let b = (color & 0xff) as f32 / 255.;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let h = if delta == 0. {
        0.
    } else if max == r {
        60. * (((g - b) / delta).rem_euclid(6.))
    } else if max == g {
        60. * ((b - r) / delta + 2.)
    } else {
        60. * ((r - g) / delta + 4.)
    };
    Hsv {
        h,
        s: if max == 0. { 0. } else { delta / max },
        v: max,
    }
}

type Commit = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// The accent swatch and its popover, shared by the Add provider wizard and the instance editor.
pub(super) struct AccentPicker {
    id: &'static str,
    value: String,
    disabled: bool,
    hsv: Hsv,
    open: bool,
    hex: Entity<InputState>,
    commit: Commit,
    _subscription: Subscription,
}

impl AccentPicker {
    pub(super) fn new(
        id: &'static str,
        _display_name: String,
        commit: Commit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hex = cx.new(|cx| InputState::new(window, cx).placeholder("#2563eb"));
        let subscription = cx.subscribe_in(
            &hex,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    this.commit_hex(window, cx);
                }
                _ => {}
            },
        );
        Self {
            id,
            value: String::new(),
            disabled: false,
            hsv: hex_to_hsv(""),
            open: false,
            hex,
            commit,
            _subscription: subscription,
        }
    }

    pub(super) fn set_value(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let normalized = normalize_accent(value)
            .map(|color| format!("#{color:06x}"))
            .unwrap_or_default();
        if self.value == normalized {
            return;
        }
        self.value = normalized.clone();
        self.hsv = hex_to_hsv(&normalized);
        self.hex.update(cx, |input, cx| {
            input.set_value(normalized, window, cx);
        });
    }

    pub(super) fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled != disabled {
            self.disabled = disabled;
            cx.notify();
        }
    }

    pub(super) fn commit_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.hex.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            self.commit_value(String::new(), window, cx);
            return;
        }
        match normalize_accent(&typed) {
            Some(color) => self.commit_value(format!("#{color:06x}"), window, cx),
            None => {
                let current = self.value.clone();
                self.hex.update(cx, |input, cx| {
                    input.set_value(current, window, cx);
                });
            }
        }
    }

    fn commit_hsv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let color = hsv_to_hex(self.hsv);
        self.commit_value(color, window, cx);
    }

    fn commit_value(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.value = value.clone();
        if !value.is_empty() {
            self.hsv = hex_to_hsv(&value);
        }
        self.hex.update(cx, |input, cx| {
            input.set_value(value.clone(), window, cx);
        });
        (self.commit)(value, window, cx);
        cx.notify();
    }

    fn hsv_slider(
        &self,
        id: &'static str,
        label: &'static str,
        value: u32,
        max: u32,
        entity: &Entity<Self>,
        update: fn(&mut Hsv, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = entity.clone();
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(label),
            )
            .child(slider(
                id,
                crate::settings_appearance::Slide {
                    min: 0,
                    max,
                    step: 1,
                    default: value,
                },
                value,
                Rc::new(move |value, window, cx| {
                    entity.update(cx, |this, cx| {
                        update(&mut this.hsv, value as f32);
                        this.commit_hsv(window, cx);
                    });
                }),
                window,
                cx,
            ))
            .into_any_element()
    }

    fn popover_content(
        &self,
        entity: Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let hue = self.hsv.h.round().clamp(0., 360.) as u32;
        let saturation = (self.hsv.s * 100.).round() as u32;
        let value = (self.hsv.v * 100.).round() as u32;
        let hex_id = format!("{}-hex", self.id);
        v_flex()
            .w(px(256.))
            .gap_3()
            .p_3()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(28.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme.border)
                            .bg(rgb(normalize_accent(&self.value).unwrap_or(0x2563eb))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .debug_selector(move || hex_id.clone())
                            .child(field(&self.hex, false, window, cx)),
                    ),
            )
            .child(self.hsv_slider(
                "provider-accent-hue",
                "Hue",
                hue,
                360,
                &entity,
                |hsv, value| hsv.h = value,
                window,
                cx,
            ))
            .child(self.hsv_slider(
                "provider-accent-saturation",
                "Saturation",
                saturation,
                100,
                &entity,
                |hsv, value| hsv.s = value / 100.,
                window,
                cx,
            ))
            .child(self.hsv_slider(
                "provider-accent-value",
                "Brightness",
                value,
                100,
                &entity,
                |hsv, value| hsv.v = value / 100.,
                window,
                cx,
            ))
            .child(
                button(
                    SharedString::from(format!("{}-clear", self.id)),
                    Variant::GhostMuted,
                    !self.value.is_empty(),
                    cx,
                )
                .child(tr("Clear color"))
                .on_click({
                    let entity = entity.clone();
                    move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.open = false;
                            this.commit_value(String::new(), window, cx);
                        });
                    }
                }),
            )
            .into_any_element()
    }
}

impl Render for AccentPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Tokens::of(cx);
        let entity = cx.entity();
        let trigger = h_flex()
            .w(px(28.))
            .h(px(28.))
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.input)
            .bg(theme.background)
            .when(self.disabled, |trigger| trigger.opacity(0.64))
            .child(if let Some(color) = normalize_accent(&self.value) {
                div()
                    .size(px(18.))
                    .rounded(px(4.))
                    .bg(rgb(color))
                    .into_any_element()
            } else {
                Icon::new(Icons::Plus)
                    .size(px(14.))
                    .text_color(theme.muted_foreground)
                    .into_any_element()
            });
        let popover = Popover::new(SharedString::from(format!("{}-popover", self.id)))
            .anchor(Anchor::TopLeft)
            .offset(px(4.))
            .open(self.open)
            .p_0()
            .appearance(false)
            .on_open_change({
                let entity = entity.clone();
                move |open, _, cx| {
                    entity.update(cx, |this, cx| {
                        if !this.disabled {
                            this.open = *open;
                            cx.notify();
                        }
                    });
                }
            })
            .trigger(PopTrigger::new(trigger))
            .content(move |_, window, cx| {
                let content = entity.update(cx, |this, cx| {
                    this.popover_content(entity.clone(), window, cx)
                });
                popup_shell(cx).child(content)
            });
        div()
            .debug_selector({
                let id = self.id;
                move || id.to_owned()
            })
            .child(popover)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips_rgb_hex() {
        for hex in ["#000000", "#ffffff", "#2563eb", "#facc15", "#1d4ed8"] {
            let hsv = hex_to_hsv(hex);
            assert_eq!(hsv_to_hex(hsv), hex);
        }
    }

    #[test]
    fn invalid_hex_uses_the_fallback_color() {
        assert_eq!(hsv_to_hex(hex_to_hsv("not-a-color")), "#256bdb");
    }
}
