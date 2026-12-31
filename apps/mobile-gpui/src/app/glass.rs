//! UIKit composites above the Metal drawable. The system tab bar owns its own hit
//! targets. Mirrored glass surfaces leave input to the matching GPUI controls.
use gpui::{App, Bounds, IntoElement, Pixels, Styled, Window, canvas};

#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub(super) enum Layer {
    Begin,
    NativeTabs {
        visible: u32,
        selected: i32,
        accent: u32,
        light: bool,
        compose: String,
    },
    Dock {
        light: bool,
    },
    Tab {
        index: i32,
        tint: u32,
        weight: f32,
        selected: bool,
    },
    Compose {
        light: bool,
        tint: u32,
    },
    ScrollEnd {
        light: bool,
        tint: u32,
    },
    Back {
        light: bool,
        tint: u32,
    },
    Actions {
        light: bool,
    },
    ActionIcon {
        index: i32,
        tint: u32,
    },
    Keyboard {
        light: bool,
        tint: u32,
    },
    Menu {
        light: bool,
    },
    Heading(String),
    Viewport,
    Row {
        index: usize,
        label: String,
        selected: bool,
    },
    Indicator,
    End,
}

impl Layer {
    pub(super) fn element(self) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                self.paint(bounds, window, cx);
            },
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn paint(self, _bounds: Bounds<Pixels>, _window: &Window, _cx: &App) {
        #[cfg(all(target_os = "ios", not(test)))]
        native::paint(self, _bounds, _window);
        #[cfg(test)]
        if let Some(trace) = _cx.try_global::<Trace>() {
            let mut entries = trace.0.borrow_mut();
            if matches!(self, Self::Begin) {
                entries.clear();
            }
            entries.push((self, _bounds));
        }
    }
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct Trace(pub std::cell::RefCell<Vec<(Layer, Bounds<Pixels>)>>);
#[cfg(test)]
impl gpui::Global for Trace {}

#[cfg(test)]
pub(super) struct NativeTabs;
#[cfg(test)]
impl gpui::Global for NativeTabs {}

pub(super) fn native_tabs(_window: &Window, _cx: &App) -> bool {
    #[cfg(all(target_os = "ios", not(test)))]
    {
        native::host(_window).is_some() && unsafe { native::t3_tab_bar_supported() }
    }
    #[cfg(test)]
    {
        _cx.try_global::<NativeTabs>().is_some()
    }
    #[cfg(all(not(target_os = "ios"), not(test)))]
    {
        false
    }
}

pub(super) fn available(_window: &Window, _cx: &App) -> bool {
    #[cfg(all(target_os = "ios", not(test)))]
    {
        native::available(_window)
    }
    #[cfg(test)]
    {
        _cx.try_global::<Trace>().is_some()
    }
    #[cfg(all(not(target_os = "ios"), not(test)))]
    {
        false
    }
}

#[cfg(all(target_os = "ios", not(test)))]
pub(super) mod native {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::{CString, c_char, c_void};

    unsafe extern "C" {
        pub(super) fn t3_tab_bar_supported() -> bool;
        fn t3_tab_bar(
            host: *mut c_void,
            bottom: f32,
            visible: u32,
            selected: i32,
            accent: u32,
            light: bool,
            compose_label: *const c_char,
        );
        fn t3_tab_bar_hide(host: *mut c_void);
        fn UIAccessibilityIsReduceTransparencyEnabled() -> bool;
        fn t3_glass_begin(host: *mut c_void);
        fn t3_glass_end(host: *mut c_void);
        fn t3_glass_surface(
            host: *mut c_void,
            slot: i32,
            x: f32,
            y: f32,
            w: f32,
            h: f32,
            light: bool,
        );
        fn t3_glass_icon(
            host: *mut c_void,
            icon: i32,
            tint: u32,
            x: f32,
            y: f32,
            w: f32,
            h: f32,
            weight: f32,
            selected: bool,
        );
        fn t3_glass_label(
            host: *mut c_void,
            index: i32,
            x: f32,
            y: f32,
            w: f32,
            h: f32,
            text: *const c_char,
            selected: bool,
        );
    }

    pub(in crate::app) fn host(window: &Window) -> Option<*mut c_void> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::UiKit(handle) => Some(handle.ui_view.as_ptr()),
            _ => None,
        }
    }

    pub(super) fn available(window: &Window) -> bool {
        host(window).is_some() && !unsafe { UIAccessibilityIsReduceTransparencyEnabled() }
    }

    pub(in crate::app) fn hide_tabs(window: &Window) {
        if let Some(view) = host(window) {
            unsafe { t3_tab_bar_hide(view) }
        }
    }

    pub(super) fn paint(layer: Layer, bounds: Bounds<Pixels>, window: &Window) {
        let Some(host) = host(window) else { return };
        let [x, y, w, h] = [
            bounds.left(),
            bounds.top(),
            bounds.size.width,
            bounds.size.height,
        ]
        .map(f32::from);
        // GPUI paints on the main thread. UIKit borrows this window's live UIView
        // and copies label text synchronously, before the CString is dropped.
        let label = |index, text: String, selected| {
            let text = CString::new(text).unwrap_or_default();
            unsafe { t3_glass_label(host, index, x, y, w, h, text.as_ptr(), selected) }
        };
        unsafe {
            match layer {
                Layer::Begin => t3_glass_begin(host),
                Layer::NativeTabs {
                    visible,
                    selected,
                    accent,
                    light,
                    compose,
                } => {
                    let label = CString::new(compose).unwrap_or_default();
                    t3_tab_bar(
                        host,
                        bounds.bottom().into(),
                        visible,
                        selected,
                        accent,
                        light,
                        label.as_ptr(),
                    );
                }
                Layer::Dock { light } => t3_glass_surface(host, 0, x, y, w, h, light),
                Layer::Tab {
                    index,
                    tint,
                    weight,
                    selected,
                } => t3_glass_icon(host, index, tint, x, y, w, h, weight, selected),
                Layer::Compose { light, tint } => {
                    t3_glass_surface(host, 1, x, y, w, h, light);
                    t3_glass_icon(host, 4, tint, x, y, w, h, 0., false);
                }
                Layer::ScrollEnd { light, tint } => {
                    t3_glass_surface(host, 4, x, y, w, h, light);
                    t3_glass_icon(host, 6, tint, x, y, w, h, 0., false);
                }
                Layer::Back { light, tint } => {
                    t3_glass_surface(host, 3, x, y, w, h, light);
                    t3_glass_icon(host, 5, tint, x, y, w, h, 0., false);
                }
                Layer::Actions { light } => t3_glass_surface(host, 5, x, y, w, h, light),
                Layer::ActionIcon { index, tint } => {
                    t3_glass_icon(host, 7 + index, tint, x, y, w, h, 0., false);
                }
                Layer::Keyboard { light, tint } => {
                    t3_glass_surface(host, 6, x, y, w, h, light);
                    t3_glass_icon(host, 14, tint, x, y, w, h, 0., false);
                }
                Layer::Menu { light } => t3_glass_surface(host, 2, x, y, w, h, light),
                Layer::Heading(text) => label(-1, text, false),
                Layer::Indicator => t3_glass_label(host, -2, x, y, w, h, std::ptr::null(), false),
                Layer::Viewport => t3_glass_label(host, -3, x, y, w, h, std::ptr::null(), false),
                Layer::Row {
                    index,
                    label: text,
                    selected,
                } => label(index as i32, text, selected),
                Layer::End => t3_glass_end(host),
            }
        }
    }
}
