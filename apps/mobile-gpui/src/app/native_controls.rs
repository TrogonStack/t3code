//! UIKit callbacks may arrive during layout. Queue them for the owning GPUI window
//! instead of re-entering the app while it paints.
use super::*;
use glass::native::host;
use gpui::{Div, canvas};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
};
use thread_filters::Filter;

type Host = *mut c_void;

unsafe extern "C" {
    fn t3_filter_button(
        host: Host,
        slot: i32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        light: bool,
        accent: u32,
        selected: bool,
        label: *const c_char,
        heading: *const c_char,
    );
    fn t3_usage_filter_button(
        host: Host,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        filtered: bool,
        light: bool,
        heading: *const c_char,
    );
    fn t3_usage_header(
        host: Host,
        w: f32,
        h: f32,
        top: f32,
        light: bool,
        covered: bool,
        title: *const c_char,
    );
    fn t3_usage_header_hide(host: Host);
    fn t3_thread_header(
        host: Host,
        w: f32,
        h: f32,
        top: f32,
        light: bool,
        covered: bool,
        ink: u32,
        tint: u32,
        trailing: f32,
        title: *const c_char,
        subtitle: *const c_char,
    );
    fn t3_thread_header_hide(host: Host);
    fn t3_present_menu(
        host: Host,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        light: bool,
        json: *const c_char,
    ) -> bool;
    fn t3_filter_hide(host: Host, slot: i32, preserve: bool);
    fn t3_complete_options(completion: *mut c_void, json: *const c_char);
    fn t3_search_supported() -> bool;
    fn t3_search_header(
        host: Host,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        light: bool,
        placeholder: *const c_char,
        title: *const c_char,
        initial_query: *const c_char,
    );
    fn t3_search_wordmark(host: Host, pixels: *const u8, width: i32, height: i32);
    fn t3_search_hide(host: Host, preserve: bool);
    fn t3_search_set(host: Host, query: *const c_char);
}

// UIKit transfers one retained deferred-menu completion. Even a discarded request
// must complete on the main thread so the system can release its presentation.
struct Options {
    completion: *mut c_void,
    rows: Option<CString>,
}

impl Drop for Options {
    fn drop(&mut self) {
        let json = self.rows.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
        unsafe { t3_complete_options(self.completion, json) };
    }
}

const USAGE_SLOT: i32 = 2;
const POPUP_SLOT: i32 = 3;

enum Menu {
    Thread(Filter),
    Usage,
    Popup,
}

enum Event {
    Tab(i32),
    Request(Menu, Options),
    Choose(Menu, String),
    Search(String),
    Submit,
    Cancel,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<Host, Sender<Event>>> = RefCell::default();
}

fn dispatch(view: Host, event: Event) {
    if let Some(sender) = WINDOWS.with_borrow(|windows| windows.get(&view).cloned()) {
        let _ = sender.try_send(event);
    }
}

fn menu(slot: i32) -> Option<Menu> {
    match slot {
        0 => Some(Menu::Thread(Filter::Environment)),
        1 => Some(Menu::Thread(Filter::Project)),
        USAGE_SLOT => Some(Menu::Usage),
        POPUP_SLOT => Some(Menu::Popup),
        _ => None,
    }
}

#[unsafe(no_mangle)]
extern "C" fn t3_tab_pressed(view: Host, tag: i32) {
    dispatch(view, Event::Tab(tag));
}

#[unsafe(no_mangle)]
extern "C" fn t3_request_options(view: Host, slot: i32, completion: *mut c_void) {
    let options = Options {
        completion,
        rows: None,
    };
    if let Some(menu) = menu(slot) {
        dispatch(view, Event::Request(menu, options));
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn t3_choose_option(view: Host, slot: i32, id: *const c_char) {
    if let Some(menu) = menu(slot) {
        let id = unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned();
        dispatch(view, Event::Choose(menu, id));
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn t3_search_changed(view: Host, query: *const c_char) {
    let event = if query.is_null() {
        Event::Cancel
    } else {
        Event::Search(
            unsafe { CStr::from_ptr(query) }
                .to_string_lossy()
                .into_owned(),
        )
    };
    dispatch(view, event);
}

#[unsafe(no_mangle)]
extern "C" fn t3_search_submitted(view: Host) {
    dispatch(view, Event::Submit);
}

pub(super) fn register(window: &Window, cx: &mut Context<App>) {
    let Some(view) = host(window) else { return };
    if supports_search()
        && let Ok(image) = cx
            .svg_renderer()
            .render_single_frame(thread_header::WORDMARK, 0.5)
        && let Some(bytes) = image.as_bytes(0)
    {
        let size = image.size(0);
        unsafe { t3_search_wordmark(view, bytes.as_ptr(), size.width.0, size.height.0) }
    }
    let (tx, rx) = async_channel::unbounded();
    WINDOWS.with_borrow_mut(|windows| windows.insert(view, tx));
    cx.on_release(move |_, _| {
        WINDOWS.with_borrow_mut(|windows| windows.remove(&view));
    })
    .detach();
    cx.spawn_in(window, async move |this, cx| {
        while let Ok(event) = rx.recv().await {
            if this
                .update_in(cx, |app, window, cx| match event {
                    Event::Tab(tag) => app.tab_pressed(tag, window, cx),
                    Event::Request(Menu::Usage, mut options) => {
                        if app.shows_native_usage_filter() {
                            options.rows = CString::new(app.native_usage_options()).ok();
                        }
                    }
                    Event::Choose(Menu::Usage, id) => {
                        if app.shows_native_usage_filter() {
                            app.choose_usage_option(&id, cx);
                        }
                    }
                    Event::Request(Menu::Popup, _) => {}
                    Event::Choose(Menu::Popup, id) => app.choose_popup(&id, window, cx),
                    _ if !app.shows_native_thread_controls() => {}
                    Event::Request(Menu::Thread(filter), mut options) => {
                        options.rows = CString::new(app.native_options(filter)).ok();
                    }
                    Event::Choose(Menu::Thread(filter), id) => app.choose_option(filter, &id, cx),
                    Event::Search(text) => app.native_search_changed(&text, window, cx),
                    Event::Submit => app.remember_query(cx),
                    Event::Cancel if app.search.is_some() => app.cancel_search(window, cx),
                    Event::Cancel => {}
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

pub(super) fn hide(window: &Window, preserve: bool) {
    if let Some(view) = host(window) {
        unsafe {
            t3_filter_hide(view, 0, preserve);
            t3_filter_hide(view, 1, preserve);
            t3_search_hide(view, preserve);
        }
    }
}

pub(super) fn hide_usage(window: &Window) {
    if let Some(view) = host(window) {
        unsafe { t3_filter_hide(view, USAGE_SLOT, false) }
    }
}

pub(super) fn hide_usage_header(window: &Window) {
    if let Some(view) = host(window) {
        unsafe { t3_usage_header_hide(view) }
    }
}

pub(super) fn hide_thread_header(window: &Window) {
    if let Some(view) = host(window) {
        unsafe { t3_thread_header_hide(view) }
    }
}

pub(super) struct ThreadHeader {
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) ink: u32,
    pub(super) tint: u32,
    pub(super) top: gpui::Pixels,
    pub(super) trailing: f32,
    pub(super) light: bool,
    pub(super) covered: bool,
}

impl ThreadHeader {
    pub(super) fn element(self) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let Some(view) = host(window) else { return };
                let title = CString::new(self.title).unwrap_or_default();
                let subtitle = CString::new(self.subtitle).unwrap_or_default();
                unsafe {
                    t3_thread_header(
                        view,
                        bounds.size.width.into(),
                        bounds.size.height.into(),
                        self.top.into(),
                        self.light,
                        self.covered,
                        self.ink,
                        self.tint,
                        self.trailing,
                        title.as_ptr(),
                        subtitle.as_ptr(),
                    );
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

/// Opens the system menu from a button GPUI drew. The choice comes back through `Menu::Popup`.
pub(super) fn present_menu(
    window: &Window,
    from: gpui::Bounds<gpui::Pixels>,
    light: bool,
    menu: String,
) -> bool {
    let (Some(view), Ok(menu)) = (host(window), CString::new(menu)) else {
        return false;
    };
    unsafe {
        t3_present_menu(
            view,
            from.origin.x.into(),
            from.origin.y.into(),
            from.size.width.into(),
            from.size.height.into(),
            light,
            menu.as_ptr(),
        )
    }
}

/// UIKit floats above the page, so the blur that content scrolls under is native,
/// and with it the title that sits on the blur.
pub(super) fn usage_header(
    title: String,
    top: gpui::Pixels,
    light: bool,
    covered: bool,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let Some(view) = host(window) else { return };
            let title = CString::new(title).unwrap_or_default();
            unsafe {
                t3_usage_header(
                    view,
                    bounds.size.width.into(),
                    bounds.size.height.into(),
                    top.into(),
                    light,
                    covered,
                    title.as_ptr(),
                );
            }
        },
    )
    .absolute()
    .size_full()
}

pub(super) fn usage_filter_button(
    heading: String,
    filtered: bool,
    light: bool,
) -> gpui::Stateful<Div> {
    div().id("usage-server").size(px(44.)).flex_none().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let Some(view) = host(window) else { return };
                let heading = CString::new(heading).unwrap_or_default();
                unsafe {
                    t3_usage_filter_button(
                        view,
                        bounds.origin.x.into(),
                        bounds.origin.y.into(),
                        bounds.size.width.into(),
                        bounds.size.height.into(),
                        filtered,
                        light,
                        heading.as_ptr(),
                    );
                }
            },
        )
        .size_full(),
    )
}

pub(super) fn supports_search() -> bool {
    unsafe { t3_search_supported() }
}

pub(super) fn cancel_search(window: &Window) {
    if let Some(view) = host(window) {
        unsafe { t3_search_set(view, std::ptr::null()) }
    }
}

pub(super) fn set_query(window: &Window, text: &str) {
    if let Some(view) = host(window) {
        let query = CString::new(text).unwrap_or_default();
        unsafe { t3_search_set(view, query.as_ptr()) }
    }
}

pub(super) fn header(
    light: bool,
    placeholder: String,
    title: String,
    query: Option<String>,
) -> Div {
    div().flex_none().h(px(44.)).mb(px(6.)).child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let Some(view) = host(window) else { return };
                let placeholder = CString::new(placeholder).unwrap_or_default();
                let title = CString::new(title).unwrap_or_default();
                let query = query.map(|text| CString::new(text).unwrap_or_default());
                unsafe {
                    t3_search_header(
                        view,
                        bounds.origin.x.into(),
                        bounds.origin.y.into(),
                        bounds.size.width.into(),
                        bounds.size.height.into(),
                        light,
                        placeholder.as_ptr(),
                        title.as_ptr(),
                        query.as_ref().map_or(std::ptr::null(), |q| q.as_ptr()),
                    );
                }
            },
        )
        .size_full(),
    )
}

pub(super) fn filter_button(
    id: &'static str,
    filter: Filter,
    label: String,
    heading: String,
    selected: bool,
    light: bool,
    accent: u32,
) -> gpui::Stateful<Div> {
    let slot = match filter {
        Filter::Environment => 0,
        Filter::Project => 1,
    };
    // Keep the row's flex sizing and reset button in GPUI. UIKit owns the entire
    // 44-point hit target, including the space above and below the glass.
    div()
        .id(id)
        .flex()
        .min_w_0()
        .h(px(44.))
        .relative()
        .child(
            div()
                .min_w_0()
                .max_w(px(180.))
                .truncate()
                .text_size(px(14.))
                .font_weight(crate::MEDIUM)
                .opacity(0.)
                .child(label.clone()),
        )
        .child(div().flex_none().w(px(41.)))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let Some(view) = host(window) else { return };
                    let label = CString::new(label).unwrap_or_default();
                    let heading = CString::new(heading).unwrap_or_default();
                    unsafe {
                        t3_filter_button(
                            view,
                            slot,
                            bounds.origin.x.into(),
                            bounds.origin.y.into(),
                            bounds.size.width.into(),
                            bounds.size.height.into(),
                            light,
                            accent,
                            selected,
                            label.as_ptr(),
                            heading.as_ptr(),
                        );
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
}
