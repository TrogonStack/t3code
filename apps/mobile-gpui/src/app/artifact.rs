use gpui::{Bounds, IntoElement, Pixels, Styled, Window, canvas, px};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

fn sandbox(html: &str) -> String {
    // The parent owns the policy. The untrusted document cannot close the
    // iframe, inherit the host origin, open popups or navigate the parent.
    let escaped = html
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; frame-src about:; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; connect-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'"><style>body{{margin:0}}iframe{{border:0;width:100%;height:100%;position:fixed}}</style><iframe sandbox="allow-scripts" referrerpolicy="no-referrer" srcdoc="{escaped}"></iframe>"#
    )
}

#[derive(Clone)]
pub(super) struct Inline(Rc<Document>);

struct Document {
    id: u64,
    title: String,
    source: String,
}

impl Inline {
    pub(super) fn new(html: String, title: String) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(Rc::new(Document {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            title,
            source: sandbox(&html),
        }))
    }

    pub(super) fn open(&self, window: &Window) -> bool {
        #[cfg(target_os = "ios")]
        return present(window, &self.0.title, &self.0.source, true, None);
        #[cfg(not(target_os = "ios"))]
        {
            let _ = (window, &self.0.title, &self.0.source);
            false
        }
    }

    /// UIKit draws the page above everything GPUI paints, so `clear` is the part of the feed that
    /// no header, composer or sheet covers.
    pub(super) fn element(
        &self,
        height: f32,
        clear: Rc<Cell<Bounds<Pixels>>>,
    ) -> impl IntoElement + use<> {
        let doc = self.0.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mask = window.content_mask().bounds.intersect(&clear.get());
                let Some(rects) = geometry(bounds, mask) else {
                    return;
                };
                #[cfg(all(target_os = "ios", not(test)))]
                if let Some(host) = super::glass::native::host(window) {
                    unsafe extern "C" {
                        fn t3_inline_artifact(
                            host: *mut std::ffi::c_void,
                            id: u64,
                            rects: *const f32,
                            body: *const u8,
                            len: usize,
                        );
                    }
                    // UIKit copies the source only when a view enters the viewport.
                    unsafe {
                        t3_inline_artifact(
                            host,
                            doc.id,
                            rects.as_ptr(),
                            doc.source.as_ptr(),
                            doc.source.len(),
                        )
                    }
                }
                #[cfg(any(not(target_os = "ios"), test))]
                let _ = (rects, doc.id);
            },
        )
        .w_full()
        .flex_none()
        .h(px(height))
    }
}

pub(super) fn geometry(bounds: Bounds<Pixels>, mask: Bounds<Pixels>) -> Option<[f32; 8]> {
    let visible = bounds.intersect(&mask);
    (visible.size.width > px(0.) && visible.size.height > px(0.)).then(|| {
        [
            bounds.left(),
            bounds.top(),
            bounds.size.width,
            bounds.size.height,
            visible.left(),
            visible.top(),
            visible.size.width,
            visible.size.height,
        ]
        .map(f32::from)
    })
}

pub(super) fn end_frame() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |_, _, _window, _| {
            #[cfg(all(target_os = "ios", not(test)))]
            if let Some(host) = super::glass::native::host(_window) {
                unsafe extern "C" {
                    fn t3_inline_artifact_end(host: *mut std::ffi::c_void);
                    fn t3_file_views_end(host: *mut std::ffi::c_void);
                    fn t3_mcp_apps_end();
                }
                unsafe {
                    t3_inline_artifact_end(host);
                    t3_file_views_end(host);
                    t3_mcp_apps_end();
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

pub(super) fn select_text(window: &Window, text: &str) -> bool {
    #[cfg(target_os = "ios")]
    return present(window, "", text, false, None);
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (window, text);
        false
    }
}

type Selected = async_channel::Sender<std::ops::Range<usize>>;

/// Shows the text with an action for the selected part of it, whose UTF-16 range it sends.
pub(super) fn select_quote(
    window: &Window,
    text: &str,
    label: &str,
) -> async_channel::Receiver<std::ops::Range<usize>> {
    let (tx, rx) = async_channel::bounded(1);
    #[cfg(target_os = "ios")]
    present(window, "", text, false, Some((label, tx)));
    #[cfg(not(target_os = "ios"))]
    let _: (_, _, _, Selected) = (window, text, label, tx);
    rx
}

#[cfg(target_os = "ios")]
fn present(
    window: &Window,
    title: &str,
    body: &str,
    web: bool,
    quote: Option<(&str, Selected)>,
) -> bool {
    use std::ffi::{CString, c_char, c_void};
    type Quoted = extern "C" fn(*mut c_void, usize, usize);
    unsafe extern "C" {
        fn t3_artifact(
            host: *mut c_void,
            title: *const u8,
            title_len: usize,
            body: *const u8,
            len: usize,
            web: bool,
            quote_label: *const c_char,
            quote_context: *mut c_void,
            quoted: Quoted,
        ) -> bool;
    }
    extern "C" fn quoted(context: *mut c_void, start: usize, length: usize) {
        let selected = unsafe { Box::from_raw(context.cast::<Selected>()) };
        if length > 0 {
            let _ = selected.try_send(start..start.saturating_add(length));
        }
    }
    let Some(host) = super::glass::native::host(window) else {
        return false;
    };
    let quote = quote.and_then(|(label, tx)| Some((CString::new(label).ok()?, tx)));
    let (label, context) = quote.map_or((None, std::ptr::null_mut()), |(label, tx)| {
        (Some(label), Box::into_raw(Box::new(tx)).cast::<c_void>())
    });
    let shown = unsafe {
        t3_artifact(
            host,
            title.as_ptr(),
            title.len(),
            body.as_ptr(),
            body.len(),
            web,
            label
                .as_ref()
                .map_or(std::ptr::null(), |label| label.as_ptr()),
            context,
            quoted,
        )
    };
    if !shown && !context.is_null() {
        quoted(context, 0, 0);
    }
    shown
}

#[cfg(test)]
#[test]
fn artifact_cannot_escape_the_opaque_frame() {
    let html = sandbox(r#""></iframe><script>test()</script>&quot;"#);
    assert_eq!(html.matches("</iframe>").count(), 1);
    assert!(!html.contains("<script>"));
    assert!(html.contains("sandbox=\"allow-scripts\""));
    assert!(html.contains("connect-src 'none'"));
    assert!(html.contains("&amp;quot;"));
}

#[cfg(test)]
#[test]
fn scrolling_clips_the_webview_without_resizing_its_document() {
    use gpui::{point, size};
    let card = Bounds::new(point(px(10.), px(-50.)), size(px(340.), px(300.)));
    let mask = Bounds::new(point(px(0.), px(80.)), size(px(360.), px(140.)));
    assert_eq!(
        geometry(card, mask),
        Some([10., -50., 340., 300., 10., 80., 340., 140.])
    );
    let below = Bounds::new(point(px(10.), px(220.)), card.size);
    assert_eq!(geometry(below, mask), None);
}
