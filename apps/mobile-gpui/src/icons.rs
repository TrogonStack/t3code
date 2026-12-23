use gpui::{Div, Image, ImageFormat, Svg, div, img, prelude::*, px, svg};
use std::sync::{Arc, LazyLock};

macro_rules! glyph {
    ($name:literal) => {
        include_bytes!(concat!("../resources/icons/", $name, ".svg"))
    };
}

#[derive(Clone, Copy)]
pub enum Icon {
    Account,
    Monitor,
    Bell,
    Brush,
    Rows,
    Keyboard,
    Mic,
    Clock,
    Globe,
    Bolt,
    Search,
    Close,
    Compose,
    Plus,
    Eye,
    Hidden,
    Qr,
    Threads,
    ThreadsFilled,
    Projects,
    Usage,
    Settings,
    Filter,
    Check,
}

impl Icon {
    pub fn settings(self, _name: &'static str, color: u32) -> Div {
        self.sized_symbol(_name, 22., color)
    }
    pub fn sized_symbol(self, _name: &'static str, size: f32, color: u32) -> Div {
        if let Some(source) = drawn(_name) {
            return symbol(_name, size, false, color, source);
        }
        let slot = div()
            .size(px(if size == 22. { 21. } else { size }))
            .flex_none()
            .flex()
            .items_center()
            .justify_center();
        #[cfg(all(target_os = "ios", not(test)))]
        if let Some(image) = native_symbol(_name, size, false, color) {
            return slot.child(img(image).size(px(size)).flex_none());
        }
        slot.child(
            self.render()
                .size(px(size))
                .flex_none()
                .text_color(gpui::rgb(color)),
        )
    }

    pub fn render(self) -> Svg {
        macro_rules! drawing {
            ($body:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                )
            };
        }
        let source = match self {
            Self::Account => drawing!(
                r#"<circle cx="12" cy="12" r="9.5"/><circle cx="12" cy="9" r="3.5"/><path d="M5 18q7-7 14 0"/>"#
            ),
            Self::Monitor => drawing!(
                r#"<rect x="2" y="4" width="20" height="14" rx="2"/><path d="M8 21h8m-4-3v3"/>"#
            ),
            Self::Bell => drawing!(
                r#"<path d="M4 17h16l-2-4V9a6 6 0 0 0-12 0v4zM10 20q2 3 4 0"/><circle cx="19" cy="4" r="2.4"/>"#
            ),
            Self::Brush => drawing!(r#"<path d="m7 6 6-4 8 8-5 5zm3 5-8 8 3 3 8-8M7 6l9 9"/>"#),
            Self::Rows => drawing!(r#"<path d="M3 5h18M3 10h12M3 15h18M3 20h12"/>"#),
            Self::Keyboard => drawing!(
                r#"<rect x="1" y="5" width="22" height="14" rx="2"/><path d="M5 9h1m3 0h1m3 0h1m3 0h1M5 12h1m3 0h1m3 0h1m3 0h1M8 15h8"/>"#
            ),
            Self::Mic => drawing!(
                r#"<rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 11a7 7 0 1 0 14 0m-7 7v4m-3 0h6"/>"#
            ),
            Self::Clock => drawing!(r#"<circle cx="12" cy="12" r="9.5"/><path d="M12 6v6H7"/>"#),
            Self::Globe => drawing!(
                r#"<circle cx="12" cy="12" r="10"/><ellipse cx="12" cy="12" rx="4.5" ry="10"/><path d="M2 12h20M4 7h16M4 17h16"/>"#
            ),
            Self::Bolt => {
                drawing!(r#"<circle cx="12" cy="12" r="10"/><path d="m14 5-7 8h5l-2 6 7-9h-5z"/>"#)
            }
            Self::Close => drawing!(r#"<path stroke-width="2" d="M4 4l16 16M20 4L4 20"/>"#),
            Self::Compose => drawing!(
                r#"<path d="M12 4H6a3 3 0 0 0-3 3v11a3 3 0 0 0 3 3h11a3 3 0 0 0 3-3v-6M10 14l.8-3L20 1.8l2.2 2.2-9.2 9.2z"/>"#
            ),
            Self::Search => drawing!(r#"<circle cx="10" cy="10" r="7.5"/><path d="m16 16 6 6"/>"#),
            Self::Plus => drawing!(r#"<path d="M4 12h16M12 4v16"/>"#),
            Self::Eye => drawing!(
                r#"<path d="M1 12Q12-2 23 12Q12 26 1 12Z"/><circle cx="12" cy="12" r="3"/>"#
            ),
            Self::Hidden => drawing!(r#"<path d="M1 12Q12-2 23 12Q12 26 1 12ZM3 3l18 18"/>"#),
            Self::Qr => drawing!(
                r#"<path d="M2 9V2h7m6 0h7v7m0 6v7h-7m-6 0H2v-7M6 6h4v4H6zM14 6h4v4h-4zM6 14h4v4H6zm8 0h2v2h2v2h-4z"/>"#
            ),
            Self::Threads => drawing!(
                r#"<path d="M6 3h12a3.5 3.5 0 0 1 3.5 3.5v8A3.5 3.5 0 0 1 18 18h-6l-5 3.5V18H6a3.5 3.5 0 0 1-3.5-3.5v-8A3.5 3.5 0 0 1 6 3Z M7 8.5h10M7 12.5h6"/>"#
            ),
            Self::ThreadsFilled => drawing!(
                r#"<path fill="black" fill-rule="evenodd" stroke="none" d="M6.25 2.75h11.5a4.5 4.5 0 0 1 4.5 4.5v6a4.5 4.5 0 0 1-4.5 4.5h-6.5L7 21.1q-.75.55-.75-.4v-2.95a4.5 4.5 0 0 1-4.5-4.5v-6a4.5 4.5 0 0 1 4.5-4.5Z M7 7.5h10a.85.85 0 0 1 0 1.7H7a.85.85 0 0 1 0-1.7Z M7 11.5h6a.85.85 0 0 1 0 1.7H7a.85.85 0 0 1 0-1.7Z"/>"#
            ),
            Self::Projects => drawing!(
                r#"<circle cx="5" cy="5" r="2.3"/><circle cx="5" cy="19" r="2.3"/><circle cx="19" cy="19" r="2.3"/><path d="M5 7.5v9M19 16.5v-6a5 5 0 0 0-5-5h-3m3.4-3.3L11 5.5l3.4 3.3"/>"#
            ),
            Self::Usage => drawing!(
                r#"<path d="M2 20.5h20"/><path stroke-width="3.7" d="M4.5 16V9m5 7V4m5 12V7m5 9v-5"/>"#
            ),
            Self::Settings => drawing!(
                r#"<circle cx="12" cy="12" r="3.5"/><path d="m10 2-.6 2.4-2 .9L5.3 4 2.9 7.1l1.6 2.1-.5 2.1-2 1.2 1 3.7h2.5l1.4 1.7-.5 2.3 3.6 1.6 1.5-1.9h2l1.6 1.8 3.3-2-.6-2.2 1.3-1.8 2.4-.4.6-3.7-2.2-1.1-.7-2 1.4-2.1L18 3.8 15.8 5l-2-.7L13.5 2Z"/>"#
            ),
            Self::Filter => drawing!(r#"<path d="M2 6.5h20M5 12h14M8.5 17.5h7"/>"#),
            Self::Check => drawing!(r#"<path d="m4 12 5.5 5.5L20 6"/>"#),
        };
        svg()
            .data(source.as_bytes())
            .size(px(22.))
            .text_color(gpui::rgb(0xf8f8fa))
    }
}

#[cfg(all(target_os = "ios", not(test)))]
fn native_symbol(name: &'static str, size: f32, bold: bool, color: u32) -> Option<Arc<Image>> {
    use std::{
        cell::RefCell,
        collections::HashMap,
        ffi::{CString, c_char, c_void},
    };
    unsafe extern "C" {
        fn t3_system_symbol(
            name: *const c_char,
            size: f32,
            semibold: bool,
            color: u32,
            context: *mut c_void,
            receive: unsafe extern "C" fn(*mut c_void, *const u8, usize),
        ) -> bool;
    }
    unsafe extern "C" fn receive(context: *mut c_void, bytes: *const u8, len: usize) {
        // UIKit passes a borrowed PNG to the callback before t3_system_symbol returns.
        let result = unsafe { &mut *context.cast::<Option<Arc<Image>>>() };
        let data = unsafe { std::slice::from_raw_parts(bytes, len) };
        *result = Some(Arc::new(Image::from_bytes(ImageFormat::Png, data.to_vec())));
    }
    type SymbolKey = (&'static str, u32, bool, u32);
    thread_local! {
        static CACHE: RefCell<HashMap<SymbolKey, Option<Arc<Image>>>> = RefCell::default();
    }
    CACHE.with_borrow_mut(|cache| {
        let key = (name, size.to_bits(), bold, color);
        cache
            .entry(key)
            .or_insert_with(|| {
                let mut result: Option<Arc<Image>> = None;
                let name = CString::new(name).ok()?;
                unsafe {
                    t3_system_symbol(
                        name.as_ptr(),
                        size,
                        bold,
                        color,
                        std::ptr::from_mut(&mut result).cast(),
                        receive,
                    );
                }
                result
            })
            .clone()
    })
}

pub const X: &[u8] = glyph!("x");

pub fn symbol(
    _name: &'static str,
    size: f32,
    _semibold: bool,
    color: u32,
    fallback: &'static [u8],
) -> Div {
    let icon = div().size(px(size)).flex_none();
    let own = drawn(_name);
    #[cfg(all(target_os = "ios", not(test)))]
    if own.is_none()
        && let Some(image) = native_symbol(_name, size, _semibold, color)
    {
        return icon.child(img(image).size_full());
    }
    icon.child(
        svg()
            .data(own.unwrap_or(fallback))
            .size_full()
            .text_color(gpui::rgb(color)),
    )
}

// Match the mobile controls by intent. An expanding row turns up, while a
// collapsed thread section points right. Text glyphs also shift with the font.
#[derive(Clone, Copy)]
pub enum Chevron {
    Back,
    Disclosure,
    Connection,
    Expand { expanded: bool },
    Section { expanded: bool },
    Picker,
    PickerDetail,
    Filter,
    Chip,
    ShowMore,
}

impl Chevron {
    pub fn render(self, tint: u32) -> Div {
        enum Direction {
            Up,
            Down,
            Left,
            Right,
        }
        use Direction::*;
        let (direction, size) = match self {
            Self::Back => (Left, 23.),
            Self::Disclosure => (Right, 16.),
            Self::Connection => (Right, 12.),
            Self::Expand { expanded } => (if expanded { Up } else { Down }, 12.),
            Self::Section { expanded } => (if expanded { Down } else { Right }, 12.),
            Self::Picker | Self::ShowMore => (Down, 14.),
            Self::PickerDetail => (Right, 14.),
            Self::Filter => (Down, 11.),
            Self::Chip => (Down, 10.),
        };
        let semibold = matches!(self, Self::Back | Self::Disclosure);
        let subtle = matches!(self, Self::Disclosure | Self::Picker | Self::PickerDetail);
        let (name, fallback): (_, &[u8]) = match direction {
            Up => ("chevron.up", glyph!("chevron-up")),
            Down => ("chevron.down", glyph!("chevron-down")),
            Left => ("chevron.left", glyph!("chevron-left")),
            Right => ("chevron.right", glyph!("chevron-right")),
        };
        symbol(name, size, semibold, tint, fallback).when(subtle, |d| d.opacity(0.42))
    }
}

pub fn composer_action(name: &'static str, size: f32, color: u32) -> Div {
    let fallback: &[u8] = match name {
        "stop.fill" => glyph!("player-stop-filled"),
        "play" | "play.fill" => glyph!("player-play-filled"),
        "checkmark" => glyph!("check"),
        "xmark" => glyph!("x"),
        "list.number" => glyph!("list-numbers"),
        "arrow.turn.left.up" => glyph!("arrow-back-up"),
        _ => glyph!("arrow-up"),
    };
    symbol(name, size, true, color, fallback)
}

/// The symbol of a reference inside the composer's text, for the kinds that have one.
pub fn reference(kind: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match kind {
        "image" => (
            "image",
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>"#,
        ),
        "video" => (
            "video",
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 3v18M3 7.5h4M3 12h18M3 16.5h4M17 3v18M17 7.5h4M17 16.5h4"/></svg>"#,
        ),
        "terminal" => ("terminal", glyph!("terminal2")),
        "thread" => ("thread", glyph!("messages")),
        "environment" => ("environment", glyph!("server")),
        "review-comment" | "citation" => ("comment", glyph!("message")),
        _ => return None,
    })
}

/// The git symbols the mobile app draws itself, because Apple's look nothing like them.
fn drawn(name: &str) -> Option<&'static [u8]> {
    macro_rules! git {
        ($body:literal) => {
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d=""##,
                $body,
                r##""/></svg>"##
            )
            .as_bytes()
        };
    }
    Some(match name {
        "arrow.triangle.branch" => git!(
            "M5 18a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M5 6a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M15 6a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M7 8l0 8M9 18h6a2 2 0 0 0 2 -2v-5M14 14l3 -3l3 3"
        ),
        "arrow.triangle.pull" => git!(
            "M4 18a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M4 6a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M16 18a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M6 8l0 8M11 6h5a2 2 0 0 1 2 2v8M14 9l-3 -3l3 -3"
        ),
        "arrow.triangle.merge" => glyph!("git-merge"),
        "git.pull-request.closed" => {
            include_bytes!("../../mobile-nitro/src/ui/icons/tabler-git-pull-request-closed.svg")
        }
        "git.pull-request.draft" => {
            include_bytes!("../../mobile-nitro/src/ui/icons/tabler-git-pull-request-draft.svg")
        }
        _ => return None,
    })
}

/// The symbols of the feed: work rows, their states and the buttons under a message.
pub fn feed(name: &'static str, size: f32, color: u32) -> Div {
    let fallback: &[u8] = match name {
        "brain" => glyph!("brain"),
        "link" => glyph!("link"),
        "square.3.layers.3d" => glyph!("stack2"),
        "folder.badge.plus" => glyph!("folder-plus"),
        "pin.slash" => glyph!("pinned-off"),
        "square.split.2x1" => glyph!("layout-columns"),
        "clock" => glyph!("clock"),
        "person.fill.xmark" => glyph!("user-x"),
        "person.fill.checkmark" => glyph!("user-check"),
        "person.badge.plus" => glyph!("user-plus"),
        "person.badge.clock" => glyph!("user-question"),
        "terminal" => glyph!("terminal2"),
        "square.and.pencil" => glyph!("edit"),
        "magnifyingglass" => glyph!("search"),
        "globe" | "safari" => glyph!("world"),
        "lock" => glyph!("lock"),
        "bubble.left" => glyph!("message"),
        "chart.bar.xaxis" => glyph!("chart-bar"),
        "bubble.left.and.bubble.right" => glyph!("messages"),
        "calendar.badge.clock" => glyph!("calendar-clock"),
        "eye" => glyph!("eye"),
        "circle" => glyph!("circle"),
        "minus" => glyph!("minus"),
        "chevron.left.forwardslash.chevron.right" => glyph!("code"),
        "hammer" => glyph!("hammer"),
        "bolt" => glyph!("bolt"),
        "xmark" => glyph!("x"),
        "checkmark" => glyph!("check"),
        "exclamationmark.triangle" => glyph!("alert-triangle"),
        "exclamationmark.circle" => glyph!("alert-circle"),
        "stop.fill" => glyph!("player-stop-filled"),
        "desktopcomputer" => glyph!("device-desktop"),
        "iphone" => glyph!("device-mobile"),
        "square.and.arrow.up" => glyph!("share"),
        "arrow.uturn.forward" => glyph!("arrow-forward-up"),
        "arrow.up.arrow.down" => glyph!("arrows-left-right"),
        "arrow.down.right.and.arrow.up.left" => glyph!("arrows-minimize"),
        "chevron.up" => glyph!("chevron-up"),
        "chevron.down" => glyph!("chevron-down"),
        "chevron.right" => glyph!("chevron-right"),
        "chevron.left" => glyph!("chevron-left"),
        "pencil" => glyph!("pencil"),
        "plus" => glyph!("plus"),
        "plus.bubble" => glyph!("message-plus"),
        "arrow.up" => glyph!("arrow-up"),
        "arrow.down" => glyph!("arrow-down"),
        "pause.fill" => glyph!("player-pause"),
        "speaker.wave.2" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 8a5 5 0 0 1 0 8M17.7 5a9 9 0 0 1 0 14M6 15h-2a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1h2l3.5-4.5a.8.8 0 0 1 1.5.5v14a.8.8 0 0 1-1.5.5l-3.5-4.5"/></svg>"#
        }
        "list.number" => glyph!("list-numbers"),
        "trash" => glyph!("trash"),
        "camera" => glyph!("camera"),
        "photo" => glyph!("photo"),
        "folder" => glyph!("folder"),
        "doc" | "doc.text" => glyph!("file-text"),
        "text.bubble" => glyph!("message-dots"),
        "square.grid.2x2" => glyph!("apps"),
        "person.crop.circle" => glyph!("user-circle"),
        "gearshape" => glyph!("settings"),
        "cube" => glyph!("box"),
        "arrow.up.right" => glyph!("arrow-up-right"),
        "xmark.circle.fill" => glyph!("circle-xfilled"),
        "eye.slash" => glyph!("eye-off"),
        "star" => glyph!("star"),
        "star.fill" => glyph!("star-filled"),
        "line.3.horizontal.decrease" => glyph!("filter"),
        "line.3.horizontal.decrease.circle.fill" => glyph!("filter-filled"),
        "xmark.circle" => glyph!("circle-x"),
        "person.2" => glyph!("users"),
        "target" => glyph!("target"),
        "checkmark.circle" | "checkmark.circle.fill" => glyph!("circle-check"),
        "circle.inset.filled" => glyph!("circle-dot-filled"),
        "circle.dashed" => glyph!("circle-dashed"),
        "bolt.fill" => glyph!("bolt"),
        "point.3.connected.trianglepath.dotted" => glyph!("sitemap"),
        "play" => glyph!("player-play"),
        "play.fill" => glyph!("player-play-filled"),
        "doc.on.doc" => glyph!("copy"),
        "ellipsis" => glyph!("dots"),
        "tray.and.arrow.down" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v9M8.5 9.5l3.5 3.5l3.5-3.5M4 14v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4h-4l-1.5 2h-5l-1.5-2z"/></svg>"#
        }
        "tablecells" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 5h14a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-14a1 1 0 0 1-1-1v-12a1 1 0 0 1 1-1zM4 10h16M4 14.5h16M10 10v9"/></svg>"#
        }
        "arrow.up.left.and.arrow.down.right" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 10v-6h6M4 4l6.5 6.5M20 14v6h-6M20 20l-6.5-6.5"/></svg>"#
        }
        "character.cursor.ibeam" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 17l4-10l4 10M4.4 13.5h5.2M15 5c1.5 0 2.5.5 2.5 2v10c0 1.5 1 2 2.5 2M20 5c-1.5 0-2.5.5-2.5 2M15 19c1.5 0 2.5-.5 2.5-2"/></svg>"#
        }
        "arrow.clockwise" => glyph!("refresh"),
        "text.alignleft" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h16M4 10h10M4 14h16M4 18h10"/></svg>"#
        }
        "arrow.down.circle" => glyph!("arrow-down-circle"),
        "arrow.right.circle" => glyph!("arrow-right-circle"),
        "arrow.up.circle" => glyph!("arrow-up-circle"),
        "arrow.up.right.circle" => glyph!("arrow-up-right-circle"),
        "pencil.circle" => glyph!("pencil"),
        "keyboard" => glyph!("keyboard"),
        "keyboard.chevron.compact.down" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3h18a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1h-18a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1zM6 7h.01M10 7h.01M14 7h.01M18 7h.01M8 11h8M9 19l3 2l3-2"/></svg>"#
        }
        "doc.on.clipboard" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 5h-2a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-12a2 2 0 0 0-2-2h-2M11 3h2a2 2 0 0 1 2 2a2 2 0 0 1-2 2h-2a2 2 0 0 1-2-2a2 2 0 0 1 2-2z"/></svg>"#
        }
        "textformat.size" => glyph!("text-increase"),
        "flask" => glyph!("flask"),
        "wrench.and.screwdriver" => glyph!("tool"),
        "checklist" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6l1.5 1.5l2.5-2.5M4 12l1.5 1.5l2.5-2.5M4 18l1.5 1.5l2.5-2.5M12 6h8M12 12h8M12 18h8"/></svg>"#
        }
        "ladybug" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 9v-1a3 3 0 0 1 6 0v1M8 9h8a6 6 0 0 1 1 3v3a5 5 0 0 1-10 0v-3a6 6 0 0 1 1-3M3 13h4M17 13h4M12 20v-6M4 19l3.35-2M20 19l-3.35-2M4 7l3.75 2.4M20 7l-3.75 2.4"/></svg>"#
        }
        "bolt.horizontal.circle" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0M6 13l5-3l2 4l5-3"/></svg>"#
        }
        "line.3.horizontal.decrease.circle" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0M7 9h10M9 12.5h6M11 16h2"/></svg>"#
        }
        "arrow.branch" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M7 21V4M3 8l4-4l4 4M7 15h4a6 6 0 0 0 6-6V6M14 9l3-3l3 3"/></svg>"#
        }
        "point.topleft.down.curvedto.point.bottomright.up" => {
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M16 19a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M8 5h5.5a3.5 3.5 0 0 1 0 7h-3a3.5 3.5 0 0 0 0 7h5.5"/></svg>"#
        }
        "alarm" => glyph!("alarm"),
        "checkmark.shield" => glyph!("shield-check"),
        "arrow.turn.left.up" => glyph!("arrow-back-up"),
        "moon.zzz" => glyph!("moon"),
        "pause" => glyph!("player-pause"),
        "arrow.right" => glyph!("arrow-right"),
        "arrow.left.arrow.right" => glyph!("arrows-left-right"),
        _ => glyph!("tool"),
    };
    symbol(name, size, false, color, fallback)
}

pub fn refresh(size: f32, color: u32) -> Div {
    symbol("arrow.clockwise", size, false, color, glyph!("refresh"))
}

pub fn more(color: u32) -> Div {
    symbol("ellipsis", 18., true, color, glyph!("dots"))
}

pub fn machine(info: Option<&crate::environment_settings::Info>, size: f32, color: u32) -> Div {
    let name = info.map_or("server.rack", |info| info.machine_symbol);
    let fallback: &[u8] = match name {
        "cloud" => glyph!("cloud"),
        "terminal" => glyph!("terminal2"),
        "laptopcomputer" => glyph!("device-laptop"),
        "desktopcomputer" | "macstudio" | "macmini" => glyph!("device-desktop"),
        _ => glyph!("server"),
    };
    symbol(name, size, false, color, fallback)
}

pub fn reorder(up: bool, color: u32) -> Div {
    if up {
        symbol("arrow.up", 16., false, color, glyph!("arrow-up"))
    } else {
        symbol("arrow.down", 16., false, color, glyph!("arrow-down"))
    }
}

pub fn provider(driver: &str, light: bool) -> Div {
    provider_sized(driver, light, 18.)
}

pub fn provider_sized(driver: &str, light: bool, size: f32) -> Div {
    macro_rules! mark {
        ($file:literal, $format:ident) => {{
            static IMAGE: LazyLock<Arc<Image>> = LazyLock::new(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::$format,
                    include_bytes!(concat!(
                        "../../mobile-nitro/src/features/modelPicker/icons/",
                        $file
                    ))
                    .to_vec(),
                ))
            });
            IMAGE.clone()
        }};
    }
    let icon = div().size(px(size)).flex_none();
    let image = match driver {
        "claudeAgent" if light => mark!("claudeAgent-light.svg", Svg),
        "claudeAgent" => mark!("claudeAgent-dark.svg", Svg),
        "acpRegistry" if light => mark!("acpRegistry-light.svg", Svg),
        "acpRegistry" => mark!("acpRegistry-dark.svg", Svg),
        "antigravity" => mark!("antigravity.png", Png),
        "grok" if light => mark!("grok-light.svg", Svg),
        "grok" => mark!("grok-dark.svg", Svg),
        "cursor" if light => mark!("cursor-light.svg", Svg),
        "cursor" => mark!("cursor-dark.svg", Svg),
        "opencode" if light => mark!("opencode-light.svg", Svg),
        "opencode" => mark!("opencode-dark.svg", Svg),
        "openrouter" if light => mark!("openrouter-light.svg", Svg),
        "openrouter" => mark!("openrouter-dark.svg", Svg),
        "kiro" if light => mark!("kiro-light.svg", Svg),
        "kiro" => mark!("kiro-dark.svg", Svg),
        "pi" if light => mark!("pi-light.svg", Svg),
        "pi" => mark!("pi-dark.svg", Svg),
        "muse" if light => mark!("muse-light.svg", Svg),
        "muse" => mark!("muse-dark.svg", Svg),
        "fx" if light => mark!("fx-light.svg", Svg),
        "fx" => mark!("fx-dark.svg", Svg),
        // The original app falls back to OpenAI's mark for a driver it has no logo for.
        _ if light => mark!("codex-light.svg", Svg),
        _ => mark!("codex-dark.svg", Svg),
    };
    icon.child(img(image).size_full())
}

pub fn checkmark(color: u32) -> Div {
    check(18., color)
}

pub fn check(size: f32, color: u32) -> Div {
    symbol("checkmark", size, true, color, glyph!("check"))
}

pub fn stop(size: f32, color: u32) -> Div {
    symbol(
        "stop.fill",
        size,
        false,
        color,
        glyph!("player-stop-filled"),
    )
}

pub fn copy(size: f32, color: u32) -> Div {
    symbol("doc.on.doc", size, false, color, glyph!("copy"))
}

pub fn pencil(size: f32, color: u32) -> Div {
    symbol("pencil", size, false, color, glyph!("pencil"))
}
