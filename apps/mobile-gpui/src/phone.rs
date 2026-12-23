#[cfg(all(target_os = "ios", not(test)))]
mod native {
    use std::ffi::{CStr, CString, c_char, c_void};
    unsafe extern "C" {
        fn t3_confirm(
            host: *mut c_void,
            title: *const c_char,
            message: *const c_char,
            cancel: *const c_char,
            accept: *const c_char,
            danger: bool,
            context: *mut c_void,
            finish: extern "C" fn(*mut c_void, bool),
        );
        fn t3_authorize_notifications(
            context: *mut c_void,
            finish: extern "C" fn(*mut c_void, bool),
        );
        fn t3_open_link(
            url: *const c_char,
            context: *mut c_void,
            finish: extern "C" fn(*mut c_void, bool),
        );
        fn t3_share(host: *mut c_void, text: *const c_char);
        fn t3_activity_alert();
        fn t3_selection_tick();
        fn t3_outcome(success: bool);
        fn t3_reduce_motion() -> bool;
        fn t3_twelve_hour() -> bool;
        fn t3_day_pattern(year: bool) -> *const c_char;
        fn t3_language() -> *const c_char;
    }
    pub(crate) fn reduce_motion() -> bool {
        unsafe { t3_reduce_motion() }
    }
    pub fn twelve_hour() -> bool {
        unsafe { t3_twelve_hour() }
    }
    /// The order the phone's region writes a day in, such as `M/d` or `d.M.y`.
    pub fn day_pattern(year: bool) -> &'static str {
        static PATTERNS: [std::sync::OnceLock<String>; 2] =
            [const { std::sync::OnceLock::new() }; 2];
        PATTERNS[usize::from(year)].get_or_init(|| unsafe {
            let ptr = t3_day_pattern(year);
            if ptr.is_null() {
                super::day_pattern_fallback(year).into()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        })
    }
    pub fn language() -> &'static str {
        static LANGUAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        LANGUAGE.get_or_init(|| unsafe {
            let ptr = t3_language();
            if ptr.is_null() {
                "en".into()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        })
    }
    extern "C" fn finish(ctx: *mut c_void, allowed: bool) {
        // Both UIKit bridges take ownership and complete exactly once.
        let tx = unsafe { Box::from_raw(ctx.cast::<async_channel::Sender<bool>>()) };
        let _ = tx.try_send(allowed);
    }
    pub fn confirm(host: *mut c_void, labels: [&str; 4]) -> async_channel::Receiver<bool> {
        alert(host, labels, false)
    }
    /// An empty cancel label leaves one button.
    pub fn alert(
        host: *mut c_void,
        labels: [&str; 4],
        danger: bool,
    ) -> async_channel::Receiver<bool> {
        let (tx, rx) = async_channel::bounded(1);
        if let [Ok(title), Ok(message), Ok(cancel), Ok(accept)] = labels.map(CString::new) {
            unsafe {
                t3_confirm(
                    host,
                    title.as_ptr(),
                    message.as_ptr(),
                    cancel.as_ptr(),
                    accept.as_ptr(),
                    danger,
                    Box::into_raw(Box::new(tx)).cast(),
                    finish,
                );
            }
        }
        rx
    }
    pub fn share(host: *mut c_void, text: &str) {
        if let Ok(text) = CString::new(text.replace('\0', "")) {
            unsafe { t3_share(host, text.as_ptr()) }
        }
    }
    /// Opens a link in the app it belongs to. The answer says whether iOS could.
    pub fn open_link(url: &str) -> async_channel::Receiver<bool> {
        let (tx, rx) = async_channel::bounded(1);
        match CString::new(url) {
            Ok(url) => unsafe {
                t3_open_link(url.as_ptr(), Box::into_raw(Box::new(tx)).cast(), finish);
            },
            Err(_) => {
                let _ = tx.try_send(false);
            }
        }
        rx
    }
    /// Opens this app's page in the Settings app, where its microphone access is.
    pub fn open_settings() -> async_channel::Receiver<bool> {
        open_link("app-settings:")
    }
    pub fn authorize() -> async_channel::Receiver<bool> {
        let (tx, rx) = async_channel::bounded(1);
        unsafe {
            t3_authorize_notifications(Box::into_raw(Box::new(tx)).cast(), finish);
        }
        rx
    }
    pub fn notify() {
        unsafe {
            t3_activity_alert();
        }
    }
    pub fn selection_tick() {
        unsafe { t3_selection_tick() }
    }
    pub fn outcome(success: bool) {
        unsafe { t3_outcome(success) }
    }
}
#[cfg(any(not(target_os = "ios"), test))]
mod native {
    pub(crate) fn reduce_motion() -> bool {
        false
    }
    pub fn twelve_hour() -> bool {
        true
    }
    pub fn day_pattern(year: bool) -> &'static str {
        super::day_pattern_fallback(year)
    }
    pub fn language() -> &'static str {
        "en"
    }
    pub fn open_link(_: &str) -> async_channel::Receiver<bool> {
        async_channel::bounded(1).1
    }
    pub fn open_settings() -> async_channel::Receiver<bool> {
        async_channel::bounded(1).1
    }
    pub fn authorize() -> async_channel::Receiver<bool> {
        async_channel::bounded(1).1
    }
    pub fn notify() {}
    pub fn selection_tick() {}
    pub fn outcome(_: bool) {}
}
pub use native::*;

fn day_pattern_fallback(year: bool) -> &'static str {
    if year { "M/d/y" } else { "M/d" }
}
