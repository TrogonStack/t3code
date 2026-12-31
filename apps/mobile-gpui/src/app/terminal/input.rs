//! The hidden native field that types into a terminal.
use async_channel::Receiver;
use gpui::Window;

#[cfg_attr(any(not(target_os = "ios"), test), allow(dead_code))]
pub(super) enum Event {
    Typed(String),
    Pasted(String),
    Focus(bool),
}

#[cfg_attr(any(not(target_os = "ios"), test), allow(dead_code))]
pub(super) struct Menu<'a> {
    pub at: gpui::Point<gpui::Pixels>,
    pub text: Option<&'a str>,
    pub family: &'a str,
    pub size: f32,
    pub light: bool,
    /// The menu action, then the title, copy button and accessible name of the text page.
    pub labels: [String; 4],
}

#[cfg(all(target_os = "ios", not(test)))]
mod native {
    use super::*;
    use async_channel::Sender;
    use std::ffi::{CString, c_char, c_int, c_void};

    type Handler = extern "C" fn(*mut c_void, c_int, *const c_char, usize);

    unsafe extern "C" {
        fn t3_terminal_input_open(
            host: *mut c_void,
            context: *mut c_void,
            event: Handler,
            release: extern "C" fn(*mut c_void),
        );
        fn t3_terminal_input_close(host: *mut c_void);
        fn t3_terminal_input_writable(host: *mut c_void, writable: bool);
        fn t3_terminal_input_reset(host: *mut c_void);
        fn t3_terminal_input_focus(host: *mut c_void, focused: bool);
        fn t3_terminal_input_menu(
            host: *mut c_void,
            x: f32,
            y: f32,
            text: *const c_char,
            family: *const c_char,
            size: f32,
            light: bool,
            labels: *const *const c_char,
        );
    }

    extern "C" fn receive(context: *mut c_void, kind: c_int, text: *const c_char, len: usize) {
        // UIKit owns the sender until `release`, and calls both on the main thread.
        let tx = unsafe { &*context.cast::<Sender<Event>>() };
        let text = || {
            if text.is_null() {
                return String::new();
            }
            let bytes = unsafe { std::slice::from_raw_parts(text.cast::<u8>(), len) };
            String::from_utf8_lossy(bytes).into_owned()
        };
        let _ = tx.try_send(match kind {
            0 => Event::Typed(text()),
            1 => Event::Pasted(text()),
            2 => Event::Focus(true),
            _ => Event::Focus(false),
        });
    }

    extern "C" fn release(context: *mut c_void) {
        drop(unsafe { Box::from_raw(context.cast::<Sender<Event>>()) });
    }

    /// Lives as long as the terminal page. The window it types in outlives every page.
    pub(in crate::app::terminal) struct Field(*mut c_void);

    impl Field {
        pub fn open(window: &Window) -> Option<(Self, Receiver<Event>)> {
            let host = crate::app::glass::native::host(window)?;
            let (tx, rx) = async_channel::unbounded();
            let context = Box::into_raw(Box::new(tx)).cast();
            unsafe { t3_terminal_input_open(host, context, receive, release) };
            Some((Self(host), rx))
        }

        pub fn writable(&self, writable: bool) {
            unsafe { t3_terminal_input_writable(self.0, writable) }
        }

        pub fn reset(&self) {
            unsafe { t3_terminal_input_reset(self.0) }
        }

        pub fn focus(&self, focused: bool) {
            unsafe { t3_terminal_input_focus(self.0, focused) }
        }

        pub fn menu(&self, menu: Menu) {
            let text = |text: &str| CString::new(text.replace('\0', "")).unwrap_or_default();
            let shown = menu.text.map(text);
            let family = text(menu.family);
            let labels = menu.labels.map(|label| text(&label));
            let labels = labels.each_ref().map(|label| label.as_ptr());
            unsafe {
                t3_terminal_input_menu(
                    self.0,
                    menu.at.x.into(),
                    menu.at.y.into(),
                    shown
                        .as_ref()
                        .map_or(std::ptr::null(), |text| text.as_ptr()),
                    family.as_ptr(),
                    menu.size,
                    menu.light,
                    labels.as_ptr(),
                );
            }
        }
    }

    impl Drop for Field {
        fn drop(&mut self) {
            unsafe { t3_terminal_input_close(self.0) }
        }
    }
}

#[cfg(any(not(target_os = "ios"), test))]
mod native {
    use super::*;

    pub(in crate::app::terminal) struct Field;

    impl Field {
        pub fn open(_: &Window) -> Option<(Self, Receiver<Event>)> {
            None
        }
        pub fn writable(&self, _: bool) {}
        pub fn reset(&self) {}
        pub fn focus(&self, _: bool) {}
        pub fn menu(&self, menu: Menu) {
            let Menu {
                at: _,
                text: _,
                family: _,
                size: _,
                light: _,
                labels: _,
            } = menu;
        }
    }
}

pub(super) use native::Field;
