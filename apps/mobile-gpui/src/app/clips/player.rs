use super::Held;
use crate::app::artifact::geometry;
use gpui::{Bounds, IntoElement, Pixels, Styled, canvas};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Progress {
    pub plays: bool,
    pub failed: bool,
    pub position: f64,
    pub length: f64,
}

/// A sound or a video that starts to play as soon as it is made and stops when it is dropped.
#[derive(Clone)]
pub(super) struct Player(Rc<Handle>);

#[cfg(all(target_os = "ios", not(test)))]
struct Handle {
    native: std::ptr::NonNull<std::ffi::c_void>,
    _file: Held,
}

#[cfg(all(target_os = "ios", not(test)))]
mod native {
    use std::ffi::c_void;
    unsafe extern "C" {
        pub fn t3_clip_open(
            source: *const u8,
            length: usize,
            extension: *const u8,
            extension_length: usize,
        ) -> *mut c_void;
        pub fn t3_clip_play(clip: *mut c_void, play: bool);
        pub fn t3_clip_state(clip: *mut c_void, times: *mut f64) -> i32;
        pub fn t3_clip_show(clip: *mut c_void, host: *mut c_void, rects: *const f32, radius: f32);
        pub fn t3_clip_end_frame(clip: *mut c_void);
        pub fn t3_clip_close(clip: *mut c_void);
    }
}

#[cfg(all(target_os = "ios", not(test)))]
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { native::t3_clip_close(self.native.as_ptr()) }
    }
}

#[cfg(all(target_os = "ios", not(test)))]
impl Player {
    pub fn open(file: Held, extension: &str) -> Option<Self> {
        let source = file.source()?;
        let native = unsafe {
            native::t3_clip_open(
                source.as_ptr(),
                source.len(),
                extension.as_ptr(),
                extension.len(),
            )
        };
        let native = std::ptr::NonNull::new(native)?;
        Some(Self(Rc::new(Handle {
            native,
            _file: file,
        })))
    }

    pub fn progress(&self) -> Progress {
        let mut times = [0.; 2];
        let state = unsafe { native::t3_clip_state(self.0.native.as_ptr(), times.as_mut_ptr()) };
        Progress {
            plays: state == 1,
            failed: state == 2,
            position: times[0],
            length: times[1],
        }
    }

    pub fn play(&self, play: bool) {
        unsafe { native::t3_clip_play(self.0.native.as_ptr(), play) }
    }

    fn show(&self, window: &gpui::Window, rects: [f32; 8], radius: f32) {
        if let Some(host) = crate::app::glass::native::host(window) {
            unsafe {
                native::t3_clip_show(self.0.native.as_ptr(), host, rects.as_ptr(), radius);
            }
        }
    }

    fn end(&self) {
        unsafe { native::t3_clip_end_frame(self.0.native.as_ptr()) }
    }
}

#[cfg(not(all(target_os = "ios", not(test))))]
struct Handle {
    plays: Cell<bool>,
    _file: Held,
}

#[cfg(not(all(target_os = "ios", not(test))))]
impl Player {
    pub fn open(file: Held, _: &str) -> Option<Self> {
        file.source()?;
        Some(Self(Rc::new(Handle {
            plays: Cell::new(true),
            _file: file,
        })))
    }

    pub fn progress(&self) -> Progress {
        Progress {
            plays: self.0.plays.get(),
            failed: false,
            position: 21.,
            length: 67.,
        }
    }

    pub fn play(&self, play: bool) {
        self.0.plays.set(play);
    }

    fn show(&self, _: &gpui::Window, _: [f32; 8], _: f32) {}

    fn end(&self) {}
}

impl Player {
    /// UIKit draws the video above everything GPUI paints, so `clear` is the part of the feed
    /// that no header, composer or sheet covers.
    pub fn element(
        &self,
        radius: f32,
        clear: Rc<Cell<Bounds<Pixels>>>,
    ) -> impl IntoElement + use<> {
        let player = self.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mask = window.content_mask().bounds.intersect(&clear.get());
                if let Some(rects) = geometry(bounds, mask) {
                    player.show(window, rects, radius);
                }
            },
        )
        .size_full()
    }

    pub fn end_frame(&self) -> impl IntoElement + use<> {
        let player = self.clone();
        canvas(|_, _, _| (), move |_, _, _, _| player.end())
            .absolute()
            .inset_0()
    }
}
