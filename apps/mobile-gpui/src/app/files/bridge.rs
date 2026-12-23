//! The web view and players of `file_media.m`, and what they report back.
use super::super::*;
use gpui::{RenderImage, canvas};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) enum Event {
    /// How far a page has loaded, or the place in a sound and its length.
    Progress(f64, f64),
    Loaded(f64),
    Failed(String),
    Status(u16),
    Linked(bool),
    Playing(bool),
    Shown(Option<Picture>),
    Saved(Result<(), String>),
}

thread_local! {
    static OPEN: RefCell<HashMap<u64, async_channel::Sender<Event>>> = RefCell::default();
    static UNUSED: RefCell<Vec<Arc<RenderImage>>> = RefCell::default();
}

/// Names one native view or job and passes its events on until it is dropped.
pub(super) struct Listener {
    pub(super) id: u64,
    _events: gpui::Task<()>,
}

impl Listener {
    pub(super) fn new(cx: &Context<App>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (sender, events) = async_channel::unbounded();
        OPEN.with_borrow_mut(|open| open.insert(id, sender));
        let _events = cx.spawn(async move |app, cx| {
            while let Ok(event) = events.recv().await {
                if app
                    .update(cx, |app, cx| app.file_event(id, event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self { id, _events }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        OPEN.with_borrow_mut(|open| open.remove(&self.id));
    }
}

#[cfg_attr(any(not(target_os = "ios"), test), allow(dead_code))]
#[unsafe(no_mangle)]
unsafe extern "C" fn t3_file_event(
    id: u64,
    kind: i32,
    value: f64,
    other: f64,
    text: *const c_char,
) {
    let Some(sender) = OPEN.with_borrow(|open| open.get(&id).cloned()) else {
        return;
    };
    let text = || {
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    };
    let event = match kind {
        0 => Event::Progress(value, other),
        1 => Event::Loaded(value),
        2 => Event::Failed(text()),
        3 => Event::Status(value as u16),
        4 => Event::Linked(value > 0.),
        5 => Event::Playing(true),
        6 => Event::Playing(false),
        7 => Event::Saved(if value > 0. { Ok(()) } else { Err(text()) }),
        _ => return,
    };
    let _ = sender.try_send(event);
}

/// A decoded picture. Its copy on the graphics card is freed in the frame after it is dropped.
pub(super) struct Picture(pub(super) Arc<RenderImage>);

impl Picture {
    /// Its width for every unit of height.
    pub(super) fn ratio(&self) -> f32 {
        let size = self.0.size(0);
        size.width.0.max(1) as f32 / size.height.0.max(1) as f32
    }

    pub(super) fn element(&self) -> gpui::Img {
        gpui::img(self.0.clone()).object_fit(gpui::ObjectFit::Contain)
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        UNUSED.with_borrow_mut(|unused| unused.push(self.0.clone()));
    }
}

pub(in crate::app) fn free_pictures(window: &mut Window, cx: &mut gpui::App) {
    for image in UNUSED.take() {
        cx.drop_image(image, Some(window));
    }
}

#[derive(Clone, Copy)]
pub(super) enum View {
    Page,
    Video,
}

#[cfg(all(target_os = "ios", not(test)))]
unsafe extern "C" {
    fn t3_file_page(
        host: *mut std::ffi::c_void,
        id: u64,
        rects: *const f32,
        address: *const c_char,
    );
    fn t3_file_video(
        host: *mut std::ffi::c_void,
        id: u64,
        rects: *const f32,
        address: *const c_char,
    );
    fn t3_file_page_back(id: u64);
    fn t3_file_audio_open(id: u64, address: *const c_char);
    fn t3_file_audio_play(id: u64, play: bool);
    fn t3_file_audio_seek(id: u64, seconds: f64);
    fn t3_file_audio_close(id: u64);
    fn t3_file_save(id: u64, source: *const c_char, name: *const c_char, video: bool);
    fn t3_file_poster(
        address: *const c_char,
        longest: f32,
        context: *mut std::ffi::c_void,
        send: extern "C" fn(*mut std::ffi::c_void, *const u8, usize),
    );
}

/// Fills its place with the native view, which starts to load when it is first painted.
pub(super) fn place(view: View, id: u64, address: &Rc<CString>) -> gpui::Canvas<()> {
    let address = address.clone();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mask = window.content_mask().bounds;
            let Some(rects) = artifact::geometry(bounds, mask) else {
                return;
            };
            #[cfg(all(target_os = "ios", not(test)))]
            if let Some(host) = glass::native::host(window) {
                let show = match view {
                    View::Page => t3_file_page,
                    View::Video => t3_file_video,
                };
                unsafe { show(host, id, rects.as_ptr(), address.as_ptr()) }
            }
            #[cfg(any(not(target_os = "ios"), test))]
            let _ = (rects, view, id, &address);
        },
    )
}

pub(super) fn page_back(id: u64) {
    #[cfg(all(target_os = "ios", not(test)))]
    unsafe {
        t3_file_page_back(id)
    };
    #[cfg(any(not(target_os = "ios"), test))]
    let _ = id;
}

/// A sound that plays without a view of its own, until it is dropped.
pub(super) struct Sound(pub(super) Listener);

impl Sound {
    pub(super) fn open(address: &CStr, cx: &Context<App>) -> Self {
        let sound = Self(Listener::new(cx));
        #[cfg(all(target_os = "ios", not(test)))]
        unsafe {
            t3_file_audio_open(sound.0.id, address.as_ptr())
        };
        #[cfg(any(not(target_os = "ios"), test))]
        let _ = address;
        sound
    }

    pub(super) fn play(&self, play: bool) {
        #[cfg(all(target_os = "ios", not(test)))]
        unsafe {
            t3_file_audio_play(self.0.id, play)
        };
        #[cfg(any(not(target_os = "ios"), test))]
        let _ = play;
    }

    pub(super) fn seek(&self, seconds: f64) {
        #[cfg(all(target_os = "ios", not(test)))]
        unsafe {
            t3_file_audio_seek(self.0.id, seconds)
        };
        #[cfg(any(not(target_os = "ios"), test))]
        let _ = seconds;
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        #[cfg(all(target_os = "ios", not(test)))]
        unsafe {
            t3_file_audio_close(self.0.id)
        };
    }
}

/// Copies a picture or video to the photo library. The answer comes as `Event::Saved`.
pub(super) fn save(id: u64, file: &crate::net::uploads::Picked, video: bool) {
    #[cfg(all(target_os = "ios", not(test)))]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = CString::new(file.path.as_os_str().as_bytes());
        if let (Ok(path), Ok(name)) = (path, CString::new(file.name.as_str())) {
            return unsafe { t3_file_save(id, path.as_ptr(), name.as_ptr(), video) };
        }
    }
    #[cfg(any(not(target_os = "ios"), test))]
    let _ = (&file.path, video);
    if let Some(sender) = OPEN.with_borrow(|open| open.get(&id).cloned()) {
        let _ = sender.try_send(Event::Saved(Err(String::new())));
    }
}

/// The first picture of a video, at most `longest` pixels wide or high.
#[cfg(all(target_os = "ios", not(test)))]
pub(super) async fn poster(address: Rc<CString>, longest: f32) -> Option<gpui::Image> {
    extern "C" fn send(context: *mut std::ffi::c_void, bytes: *const u8, len: usize) {
        let sender = unsafe { Box::from_raw(context.cast::<async_channel::Sender<Vec<u8>>>()) };
        if !bytes.is_null() && len > 0 {
            let _ = sender.try_send(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec());
        }
    }
    let (sender, image) = async_channel::bounded::<Vec<u8>>(1);
    unsafe {
        t3_file_poster(
            address.as_ptr(),
            longest,
            Box::into_raw(Box::new(sender)).cast(),
            send,
        )
    }
    let bytes = image.recv().await.ok()?;
    Some(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes))
}

#[cfg(any(not(target_os = "ios"), test))]
pub(super) async fn poster(_: Rc<CString>, _: f32) -> Option<gpui::Image> {
    None
}
