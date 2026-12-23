//! The web view of an app, and what it reports back.
use super::*;
use gpui::{Bounds, Pixels, Styled, canvas};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char};
use std::sync::atomic::{AtomicU64, Ordering};

pub(in crate::app) enum Event {
    Said(String),
    Loaded,
    /// The system ended the process of the page.
    Gone,
    Failed,
}

thread_local! {
    static OPEN: RefCell<HashMap<u64, async_channel::Sender<Event>>> = RefCell::default();
}

/// One page, which ends when it is dropped.
pub(super) struct View {
    pub id: u64,
    page: Option<Rc<Page>>,
    #[cfg(test)]
    pub told: RefCell<Vec<Value>>,
    _events: Task<()>,
}

struct Page {
    source: String,
    label: std::ffi::CString,
}

impl View {
    pub fn new(cx: &Context<App>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (sender, events) = async_channel::unbounded();
        OPEN.with_borrow_mut(|open| open.insert(id, sender));
        let _events = cx.spawn(async move |app, cx| {
            while let Ok(event) = events.recv().await {
                let heard = app.update(cx, |app, cx| app.app_event(id, event, cx));
                if heard.is_err() {
                    break;
                }
            }
        });
        Self {
            id,
            page: None,
            #[cfg(test)]
            told: RefCell::default(),
            _events,
        }
    }

    pub fn set_page(&mut self, source: String, label: String) {
        let label = std::ffi::CString::new(label).unwrap_or_default();
        self.page = Some(Rc::new(Page { source, label }));
    }

    pub fn tell(&self, message: &Value) {
        #[cfg(all(target_os = "ios", not(test)))]
        {
            unsafe extern "C" {
                fn t3_mcp_app_tell(id: u64, message: *const u8, len: usize);
            }
            let message = message.to_string();
            unsafe { t3_mcp_app_tell(self.id, message.as_ptr(), message.len()) }
        }
        #[cfg(test)]
        self.told.borrow_mut().push(message.clone());
        #[cfg(not(any(target_os = "ios", test)))]
        let _ = message;
    }

    pub fn close(&mut self) {
        self.page = None;
        OPEN.with_borrow_mut(|open| open.remove(&self.id));
        #[cfg(all(target_os = "ios", not(test)))]
        {
            unsafe extern "C" {
                fn t3_mcp_app_close(id: u64);
            }
            unsafe { t3_mcp_app_close(self.id) }
        }
    }

    /// UIKit draws the page above everything GPUI paints, so in the feed `clear` is the part that
    /// nothing covers.
    pub fn element(&self, clear: Option<Rc<Cell<Bounds<Pixels>>>>) -> impl IntoElement + use<> {
        let (id, page) = (self.id, self.page.clone());
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mut mask = window.content_mask().bounds;
                if let Some(clear) = clear {
                    mask = mask.intersect(&clear.get());
                }
                let place = artifact::geometry(bounds, mask);
                let (Some(rects), Some(page)) = (place, page) else {
                    return;
                };
                #[cfg(all(target_os = "ios", not(test)))]
                if let Some(host) = glass::native::host(window) {
                    unsafe extern "C" {
                        fn t3_mcp_app(
                            host: *mut std::ffi::c_void,
                            id: u64,
                            rects: *const f32,
                            page: *const u8,
                            len: usize,
                            label: *const c_char,
                        );
                    }
                    let (source, label) = (&page.source, &page.label);
                    unsafe {
                        t3_mcp_app(
                            host,
                            id,
                            rects.as_ptr(),
                            source.as_ptr(),
                            source.len(),
                            label.as_ptr(),
                        )
                    }
                }
                #[cfg(any(not(target_os = "ios"), test))]
                let _ = (rects, id, &page.source, &page.label);
            },
        )
        .size_full()
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg_attr(any(not(target_os = "ios"), test), allow(dead_code))]
#[unsafe(no_mangle)]
unsafe extern "C" fn t3_mcp_app_event(id: u64, kind: i32, text: *const c_char) {
    let Some(sender) = OPEN.with_borrow(|open| open.get(&id).cloned()) else {
        return;
    };
    let _ = sender.try_send(match kind {
        0 => {
            let text = unsafe { CStr::from_ptr(text) };
            Event::Said(text.to_string_lossy().into_owned())
        }
        1 => Event::Loaded,
        2 => Event::Gone,
        _ => Event::Failed,
    });
}
