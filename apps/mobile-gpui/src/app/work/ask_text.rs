use super::*;
use async_channel::Receiver;

/// Asks for a line of text with a title, a message and the words to cancel and accept. The channel closes when the user cancels.
#[cfg(all(target_os = "ios", not(test)))]
pub fn ask_text(window: &Window, labels: [&str; 4], initial: &str) -> Receiver<String> {
    use std::ffi::{CStr, CString, c_char, c_void};
    unsafe extern "C" {
        fn t3_ask_text(
            host: *mut c_void,
            title: *const c_char,
            message: *const c_char,
            initial: *const c_char,
            cancel: *const c_char,
            accept: *const c_char,
            context: *mut c_void,
            finish: extern "C" fn(*mut c_void, *const c_char),
        );
    }
    extern "C" fn finish(context: *mut c_void, text: *const c_char) {
        // The alert takes ownership and completes exactly once.
        let reply = unsafe { Box::from_raw(context.cast::<async_channel::Sender<String>>()) };
        if !text.is_null() {
            let text = unsafe { CStr::from_ptr(text) };
            let _ = reply.try_send(text.to_string_lossy().into_owned());
        }
    }
    let (reply, answer) = async_channel::bounded(1);
    let [title, message, cancel, accept] = labels;
    let words = [title, message, initial, cancel, accept];
    if let Some(host) = glass::native::host(window)
        && let [Ok(title), Ok(message), Ok(initial), Ok(cancel), Ok(accept)] =
            words.map(CString::new)
    {
        unsafe {
            t3_ask_text(
                host,
                title.as_ptr(),
                message.as_ptr(),
                initial.as_ptr(),
                cancel.as_ptr(),
                accept.as_ptr(),
                Box::into_raw(Box::new(reply)).cast(),
                finish,
            );
        }
    }
    answer
}

#[cfg(not(all(target_os = "ios", not(test))))]
pub fn ask_text(_: &Window, _: [&str; 4], _: &str) -> Receiver<String> {
    async_channel::bounded(1).1
}
