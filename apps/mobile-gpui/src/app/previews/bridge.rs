//! The native pages of `src/previews`, and what they report back.
use super::super::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicU64, Ordering};

/// The name under which the app itself, rather than a page, reports.
pub(super) const APP: u64 = 0;

thread_local! {
    static OPEN: RefCell<HashMap<u64, async_channel::Sender<Value>>> = RefCell::default();
}

#[cfg_attr(any(not(target_os = "ios"), test), allow(dead_code))]
#[unsafe(no_mangle)]
unsafe extern "C" fn t3_preview_event(id: u64, event: *const c_char) {
    let Some(sender) = OPEN.with_borrow(|open| open.get(&id).cloned()) else {
        return;
    };
    let text = unsafe { CStr::from_ptr(event) };
    if let Ok(event) = serde_json::from_slice(text.to_bytes()) {
        let _ = sender.try_send(event);
    }
}

#[cfg(all(target_os = "ios", not(test)))]
unsafe extern "C" {
    fn t3_preview_send(host: *mut c_void, id: u64, command: *const c_char);
    fn t3_preview_place(host: *mut c_void, id: u64, rects: *const f32);
    fn t3_preview_font(at: i32, bytes: *const u8, length: usize);
}

fn deliver(host: *mut c_void, id: u64, command: &Value) {
    let Ok(command) = CString::new(command.to_string()) else {
        return;
    };
    #[cfg(all(target_os = "ios", not(test)))]
    unsafe {
        t3_preview_send(host, id, command.as_ptr())
    };
    #[cfg(any(not(target_os = "ios"), test))]
    let _ = (host, id, command);
}

/// Fills its place with the page, for as long as frames paint it there.
pub(super) fn place(id: u64) -> gpui::Canvas<()> {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mask = window.content_mask().bounds;
            let Some(rects) = artifact::geometry(bounds, mask) else {
                return;
            };
            #[cfg(all(target_os = "ios", not(test)))]
            if let Some(host) = glass::native::host(window) {
                unsafe { t3_preview_place(host, id, rects.as_ptr()) }
            }
            #[cfg(any(not(target_os = "ios"), test))]
            let _ = (rects, id);
        },
    )
}

pub(super) fn send(id: u64, command: &Value) {
    deliver(std::ptr::null_mut(), id, command);
}

/// One native page. Dropping it closes what it shows and ends its stream.
pub(super) struct Page {
    pub(super) id: u64,
    _events: gpui::Task<()>,
}

impl Page {
    pub(super) fn new(cx: &Context<App>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(APP + 1);
        Self::named(NEXT.fetch_add(1, Ordering::Relaxed), cx)
    }

    /// Hears when the app leaves the screen and when it comes back.
    pub(super) fn app(cx: &Context<App>) -> Self {
        let page = Self::named(APP, cx);
        send(APP, &json!({"type":"watch"}));
        page
    }

    fn named(id: u64, cx: &Context<App>) -> Self {
        let (sender, events) = async_channel::unbounded();
        OPEN.with_borrow_mut(|open| open.insert(id, sender));
        let _events = cx.spawn(async move |app, cx| {
            while let Ok(event) = events.recv().await {
                if app
                    .update(cx, |app, cx| app.preview_event(id, &event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self { id, _events }
    }

    /// Puts the page over the whole app.
    pub(super) fn open(&self, window: &Window) {
        #[cfg(all(target_os = "ios", not(test)))]
        {
            for (at, font) in appearance::DM_SANS.iter().enumerate() {
                unsafe { t3_preview_font(at as i32, font.as_ptr(), font.len()) };
            }
            if let Some(host) = glass::native::host(window) {
                deliver(host, self.id, &json!({"type":"open"}));
            }
        }
        #[cfg(any(not(target_os = "ios"), test))]
        let _ = window;
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        OPEN.with_borrow_mut(|open| open.remove(&self.id));
        send(self.id, &json!({"type":"close"}));
    }
}
