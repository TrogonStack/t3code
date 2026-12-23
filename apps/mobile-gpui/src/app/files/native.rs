//! UIKit views for what GPUI cannot draw, placed in the page and drawn above it.
use super::super::draft::syntax;
use super::super::*;
use gpui::canvas;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

/// More highlights than this make one block of text slow to lay out.
const MARKS: usize = 2_000;

/// A whole file as one block of text, so a selection can cross any lines.
pub(super) struct Text {
    contents: Arc<str>,
    columns: usize,
    spans: Vec<(u32, u32, usize)>,
}

#[repr(C)]
#[cfg_attr(any(not(target_os = "ios"), test), allow(dead_code))]
struct Style {
    size: f32,
    row: f32,
    columns: f32,
    bottom: f32,
    color: u32,
    wrap: bool,
}

impl Text {
    pub(super) fn new(path: &str, contents: Arc<str>) -> Self {
        let contents = if contents.contains('\r') {
            contents.replace("\r\n", "\n").replace('\r', "\n").into()
        } else {
            contents
        };
        let mut spans = vec![];
        if contents.len() <= MARKS * 32 {
            let (mut at, mut utf16) = (0, 0);
            for (range, token) in syntax::tokens(path, &contents) {
                let mut upto = |end: usize| {
                    let units: usize = contents[at..end].chars().map(char::len_utf16).sum();
                    at = end;
                    utf16 += units as u32;
                    utf16
                };
                let start = upto(range.start);
                spans.push((start, upto(range.end) - start, token));
            }
            if spans.len() > MARKS {
                spans.clear();
            }
        }
        let columns = contents.split('\n').map(super::source::columns).max();
        Self {
            columns: columns.unwrap_or(0),
            contents,
            spans,
        }
    }

    pub(super) fn element(
        self: &Rc<Self>,
        look: &appearance::Preferences,
        bottom: f32,
    ) -> impl IntoElement + use<> {
        let text = self.clone();
        let p = look.palette();
        let size = look.code_size();
        let style = Style {
            size,
            row: super::source::row(size),
            columns: text.columns as f32,
            bottom,
            color: p.code_text,
            wrap: look.wrap_code(),
        };
        let (family, light) = (look.mono(), p.light);
        let mut key = DefaultHasher::new();
        (
            Rc::as_ptr(&text) as usize,
            style.size.to_bits(),
            style.color,
            style.wrap,
            family,
        )
            .hash(&mut key);
        let id = key.finish();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mask = window.content_mask().bounds;
                let Some(rects) = artifact::geometry(bounds, mask) else {
                    return;
                };
                let marks: Vec<[u32; 4]> = text
                    .spans
                    .iter()
                    .filter_map(|&(start, len, token)| {
                        let (color, flags) = syntax::paint(token, light)?;
                        Some([start, len, color, u32::from(flags)])
                    })
                    .collect();
                #[cfg(all(target_os = "ios", not(test)))]
                if let Some(host) = glass::native::host(window)
                    && let Ok(family) = std::ffi::CString::new(family)
                {
                    unsafe extern "C" {
                        fn t3_file_text(
                            host: *mut std::ffi::c_void,
                            id: u64,
                            rects: *const f32,
                            family: *const std::ffi::c_char,
                            style: *const Style,
                            bytes: *const u8,
                            len: usize,
                            marks: *const u32,
                            count: usize,
                        );
                    }
                    // The text is copied only when the view is made.
                    unsafe {
                        t3_file_text(
                            host,
                            id,
                            rects.as_ptr(),
                            family.as_ptr(),
                            &style,
                            text.contents.as_ptr(),
                            text.contents.len(),
                            marks.as_ptr().cast(),
                            marks.len(),
                        )
                    }
                }
                #[cfg(any(not(target_os = "ios"), test))]
                let _ = (rects, id, &style, family, marks, &text.contents);
            },
        )
        .size_full()
    }
}
