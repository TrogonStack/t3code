pub enum Event {
    Recording,
    Finished(Result<String, &'static str>),
}

#[cfg(all(target_os = "ios", not(test)))]
mod native {
    use super::Event;
    use async_channel::{Receiver, Sender};
    use std::ffi::{CStr, c_char, c_int, c_void};

    unsafe extern "C" {
        fn t3_dictation_available() -> bool;
        fn t3_dictation_start(
            context: *mut c_void,
            callback: extern "C" fn(*mut c_void, c_int, *const c_char),
        ) -> *mut c_void;
        fn t3_dictation_finish(session: *mut c_void);
        fn t3_dictation_amplitude(session: *mut c_void) -> f32;
        fn t3_dictation_cancel(session: *mut c_void);
    }

    pub fn available() -> bool {
        unsafe { t3_dictation_available() }
    }

    pub struct Session {
        native: *mut c_void,
        context: *mut Sender<Event>,
    }

    impl Session {
        pub fn start() -> (Self, Receiver<Event>) {
            extern "C" fn callback(ctx: *mut c_void, status: c_int, text: *const c_char) {
                // Native events and Drop run on the GPUI main thread. Copy the borrowed UTF-8
                // string before the Objective-C callback returns.
                let tx = unsafe { &*ctx.cast::<Sender<Event>>() };
                let event = match status {
                    0 => Event::Recording,
                    1 if !text.is_null() => {
                        let text = unsafe { CStr::from_ptr(text) }
                            .to_string_lossy()
                            .into_owned();
                        Event::Finished(Ok(text))
                    }
                    2 => Event::Finished(Err("Allow speech recognition in Settings to dictate.")),
                    3 => Event::Finished(Err("Allow microphone access in Settings to dictate.")),
                    4 => Event::Finished(Err(
                        "On-device dictation is unavailable for this language.",
                    )),
                    5 => Event::Finished(Err("Could not start voice recording.")),
                    6 => Event::Finished(Err("Voice recording was interrupted.")),
                    _ => Event::Finished(Err(
                        "No speech was detected. Speak again and retry dictation.",
                    )),
                };
                let _ = tx.try_send(event);
            }
            let (tx, rx) = async_channel::bounded(2);
            let context = Box::into_raw(Box::new(tx));
            let native = unsafe { t3_dictation_start(context.cast(), callback) };
            (Self { native, context }, rx)
        }

        pub fn finish(&self) {
            unsafe { t3_dictation_finish(self.native) }
        }

        pub fn amplitude(&self) -> f32 {
            unsafe { t3_dictation_amplitude(self.native) }
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // Cancellation detaches the callback synchronously, including pending permissions.
            unsafe {
                t3_dictation_cancel(self.native);
                drop(Box::from_raw(self.context));
            }
        }
    }
}

#[cfg(any(not(target_os = "ios"), test))]
mod native {
    use super::Event;

    pub fn available() -> bool {
        true
    }

    pub struct Session(async_channel::Sender<Event>);

    impl Session {
        pub fn amplitude(&self) -> f32 {
            0.
        }

        pub fn start() -> (Self, async_channel::Receiver<Event>) {
            let (tx, rx) = async_channel::bounded(2);
            let _ = tx.try_send(if cfg!(test) {
                Event::Recording
            } else {
                Event::Finished(Err("Dictation requires an iPhone."))
            });
            (Self(tx), rx)
        }

        pub fn finish(&self) {
            #[cfg(test)]
            let _ = self
                .0
                .try_send(Event::Finished(Ok("review results".to_owned())));
            self.0.close();
        }
    }
}

pub use native::{Session, available};
