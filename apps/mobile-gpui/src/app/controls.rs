use super::*;
use crate::icons::Chevron;
use gpui::{Div, Stateful};

pub(super) const ICON_MUTED: u32 = 0x818181;

pub(super) fn header_button(
    id: &'static str,
    icon: impl IntoElement,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label.into())
        .size(px(44.))
        .flex_none()
        .rounded_full()
        .bg(rgb(0x262628))
        .flex()
        .items_center()
        .justify_center()
        .child(icon)
}

impl App {
    pub(super) fn back_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let appearance = &self.settings.prefs.appearance;
        let p = appearance.palette();
        let (surface, edge) = if appearance.is_light() {
            (0xffffff, rgb(p.line))
        } else {
            (0x292929, gpui::rgba(0xffffff29))
        };
        header_button(id, Chevron::Back.render(p.label()), self.local(label))
            .bg(rgb(surface))
            .border_1()
            .border_color(edge)
            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
    }

    pub(super) fn glass_back_button(
        &self,
        id: &'static str,
        label: &'static str,
        glass: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let button = self.back_button(id, label, cx);
        if !glass {
            // What the system's glass looks like once a sheet dims it.
            return button.when(p.light, |d| d.bg(rgb(0xefefef)));
        }
        button
            .bg(gpui::transparent_black())
            .border_0()
            .relative()
            .child(
                glass::Layer::Back {
                    light: p.light,
                    tint: p.label(),
                }
                .element(),
            )
    }
}

pub(super) fn row_button(id: impl Into<String>, title: SharedString) -> Stateful<Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Button)
        .aria_label(title)
        .min_h(px(49.))
        .flex_none()
        .flex()
        .items_center()
        .px(px(14.))
        .py(px(10.5))
        .gap(px(10.5))
}

pub(super) fn disclosure_row(
    id: impl Into<String>,
    title: impl Into<SharedString>,
    leading: Option<Div>,
    detail: Option<Div>,
    tint: u32,
) -> Stateful<Div> {
    let title = title.into();
    row_button(id, title.clone())
        .children(leading)
        .child(div().flex_1().min_w_0().child(title))
        .when_some(detail, |d, value| {
            d.child(value.max_w(gpui::relative(0.4)).text_right().truncate())
        })
        .child(Chevron::Disclosure.render(tint))
}

pub(super) fn expandable_row(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    contents: Div,
    value: Div,
    expanded: bool,
) -> Stateful<Div> {
    row_button(id, label.into())
        .py(px(14.))
        .aria_expanded(expanded)
        .child(contents.flex_1().min_w_0())
        .child(value.flex_none())
        .child(Chevron::Expand { expanded }.render(ICON_MUTED))
}

pub(super) fn switch_track(on: bool, accent: u32) -> Div {
    #[cfg(all(target_os = "ios", not(test)))]
    if let Some(native) = switch_image(on, accent) {
        return div()
            .w(px(native.width))
            .h(px(native.height))
            .flex_none()
            .child(gpui::img(native.image).size_full());
    }
    div()
        .w(px(59.))
        .h(px(28.))
        .flex_none()
        .p(px(2.))
        .rounded_full()
        .bg(rgb(if on { accent } else { 0x424248 }))
        .flex()
        .when(on, |d| d.justify_end())
        .child(div().w(px(35.)).h_full().bg(rgb(0xffffff)).rounded_full())
}

#[cfg(all(target_os = "ios", not(test)))]
#[derive(Clone)]
struct SwitchImage {
    image: std::sync::Arc<gpui::Image>,
    width: f32,
    height: f32,
}

#[cfg(all(target_os = "ios", not(test)))]
fn switch_image(on: bool, accent: u32) -> Option<SwitchImage> {
    use std::{cell::RefCell, collections::HashMap, ffi::c_void};

    unsafe extern "C" {
        fn t3_switch_image(
            on: bool,
            accent: u32,
            context: *mut c_void,
            receive: unsafe extern "C" fn(*mut c_void, *const u8, usize, f32, f32),
        );
    }
    unsafe extern "C" fn receive(
        context: *mut c_void,
        bytes: *const u8,
        len: usize,
        width: f32,
        height: f32,
    ) {
        // The offscreen UISwitch and its borrowed PNG only live for this synchronous call.
        let result = unsafe { &mut *context.cast::<Option<SwitchImage>>() };
        let png = unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec();
        *result = Some(SwitchImage {
            image: gpui::Image::from_bytes(gpui::ImageFormat::Png, png).into(),
            width,
            height,
        });
    }
    thread_local! {
        static CACHE: RefCell<HashMap<(bool, u32), Option<SwitchImage>>> = RefCell::default();
    }
    CACHE.with_borrow_mut(|cache| {
        cache
            .entry((on, accent))
            .or_insert_with(|| {
                let mut result: Option<SwitchImage> = None;
                unsafe {
                    t3_switch_image(on, accent, std::ptr::from_mut(&mut result).cast(), receive);
                }
                result
            })
            .clone()
    })
}
