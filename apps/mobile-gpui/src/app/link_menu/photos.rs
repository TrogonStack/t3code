use super::*;
use async_channel::Receiver;

/// Copies a file to the photo library. The answer is None once it is there, else why it is not.
#[cfg(all(target_os = "ios", not(test)))]
pub fn save(file: &Picked, kind: Kind) -> Receiver<Option<String>> {
    use std::{
        ffi::{CStr, CString, c_char, c_void},
        os::unix::ffi::OsStrExt,
    };
    unsafe extern "C" {
        fn t3_save_to_photos(
            path: *const c_char,
            name: *const c_char,
            video: bool,
            context: *mut c_void,
            finish: extern "C" fn(*mut c_void, *const c_char),
        );
    }
    extern "C" fn finish(context: *mut c_void, failure: *const c_char) {
        // Photos answers exactly once and gives the sender back with it.
        let reply =
            unsafe { Box::from_raw(context.cast::<async_channel::Sender<Option<String>>>()) };
        let failure = (!failure.is_null()).then(|| {
            let text = unsafe { CStr::from_ptr(failure) };
            text.to_string_lossy().into_owned()
        });
        let _ = reply.try_send(failure);
    }
    let (reply, answer) = async_channel::bounded(1);
    if let (Ok(path), Ok(name)) = (
        CString::new(file.path.as_os_str().as_bytes()),
        CString::new(file.name.as_str()),
    ) {
        unsafe {
            t3_save_to_photos(
                path.as_ptr(),
                name.as_ptr(),
                kind == Kind::Video,
                Box::into_raw(Box::new(reply)).cast(),
                finish,
            );
        }
    }
    answer
}

#[cfg(not(all(target_os = "ios", not(test))))]
pub fn save(_: &Picked, _: Kind) -> Receiver<Option<String>> {
    async_channel::bounded(1).1
}
