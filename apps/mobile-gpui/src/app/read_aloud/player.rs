#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(any(not(target_os = "ios"), test), allow(dead_code))]
pub(super) enum Sound {
    Still,
    Plays,
    Failed,
    Over,
    Waits,
}

/// Speech that is silent until it is told to play and ends when it is dropped.
pub(super) struct Player {
    #[cfg(all(target_os = "ios", not(test)))]
    native: std::ptr::NonNull<std::ffi::c_void>,
    #[cfg(not(all(target_os = "ios", not(test))))]
    pub fake: std::cell::Cell<(Sound, f64)>,
    file: Option<String>,
}

impl Drop for Player {
    fn drop(&mut self) {
        #[cfg(all(target_os = "ios", not(test)))]
        unsafe {
            native::t3_voice_close(self.native.as_ptr())
        }
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(all(target_os = "ios", not(test)))]
mod native {
    use std::ffi::{c_char, c_void};
    unsafe extern "C" {
        pub fn t3_voice_open(
            source: *const u8,
            length: usize,
            artist: *const u8,
            artist_length: usize,
            rate: f32,
            background: bool,
        ) -> *mut c_void;
        pub fn t3_voice_say(
            words: *const u8,
            length: usize,
            name: *const u8,
            name_length: usize,
            rate: f32,
            background: bool,
        ) -> *mut c_void;
        pub fn t3_voice_play(voice: *mut c_void, play: bool);
        pub fn t3_voice_state(voice: *mut c_void, at: *mut f64) -> i32;
        pub fn t3_voice_seek(voice: *mut c_void, seconds: f64);
        pub fn t3_voice_rate(voice: *mut c_void, rate: f32);
        pub fn t3_voice_close(voice: *mut c_void);
        pub fn t3_voice_each(
            context: *mut c_void,
            found: extern "C" fn(*mut c_void, *const c_char, *const c_char),
        );
    }
}

#[cfg(all(target_os = "ios", not(test)))]
impl Player {
    /// Plays the sound at an address, or in a `file` that is deleted with the player.
    pub fn open(
        source: &str,
        file: bool,
        artist: &str,
        rate: f32,
        background: bool,
    ) -> Option<Self> {
        let native = unsafe {
            native::t3_voice_open(
                source.as_ptr(),
                source.len(),
                artist.as_ptr(),
                artist.len(),
                rate,
                background,
            )
        };
        Some(Self {
            native: std::ptr::NonNull::new(native)?,
            file: file.then(|| source.to_owned()),
        })
    }

    pub fn say(words: &str, voice: &str, rate: f32, background: bool) -> Option<Self> {
        let native = unsafe {
            native::t3_voice_say(
                words.as_ptr(),
                words.len(),
                voice.as_ptr(),
                voice.len(),
                rate,
                background,
            )
        };
        Some(Self {
            native: std::ptr::NonNull::new(native)?,
            file: None,
        })
    }

    pub fn play(&self, play: bool) {
        unsafe { native::t3_voice_play(self.native.as_ptr(), play) }
    }

    /// What it does, and the seconds of a sound or the UTF-16 offset of a system voice.
    pub fn state(&self) -> (Sound, f64) {
        let mut at = 0.;
        let sound = match unsafe { native::t3_voice_state(self.native.as_ptr(), &mut at) } {
            1 => Sound::Plays,
            2 => Sound::Failed,
            3 => Sound::Over,
            4 => Sound::Waits,
            _ => Sound::Still,
        };
        (sound, at)
    }

    pub fn seek(&self, seconds: f64) {
        unsafe { native::t3_voice_seek(self.native.as_ptr(), seconds) }
    }

    pub fn rate(&self, rate: f32) {
        unsafe { native::t3_voice_rate(self.native.as_ptr(), rate) }
    }
}

#[cfg(not(all(target_os = "ios", not(test))))]
impl Player {
    pub fn open(source: &str, file: bool, _: &str, _: f32, _: bool) -> Option<Self> {
        Some(Self {
            fake: (Sound::Still, 0.).into(),
            file: file.then(|| source.to_owned()),
        })
    }

    pub fn say(_: &str, _: &str, _: f32, _: bool) -> Option<Self> {
        Some(Self {
            fake: (Sound::Still, 0.).into(),
            file: None,
        })
    }

    pub fn play(&self, play: bool) {
        let sound = if play { Sound::Plays } else { Sound::Still };
        self.fake.set((sound, self.fake.get().1));
    }

    pub fn state(&self) -> (Sound, f64) {
        self.fake.get()
    }

    pub fn seek(&self, seconds: f64) {
        self.fake.set((self.fake.get().0, seconds));
    }

    pub fn rate(&self, _: f32) {}
}

/// The voices of the phone, as identifiers and names that end in their language.
#[cfg(all(target_os = "ios", not(test)))]
pub(in crate::app) fn voices() -> Vec<(String, String)> {
    use std::ffi::{CStr, c_char, c_void};
    extern "C" fn found(context: *mut c_void, id: *const c_char, name: *const c_char) {
        let voices = unsafe { &mut *context.cast::<Vec<(String, String)>>() };
        let text = |text| {
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        };
        voices.push((text(id), text(name)));
    }
    let mut voices = Vec::<(String, String)>::new();
    unsafe { native::t3_voice_each((&raw mut voices).cast(), found) }
    voices
}

#[cfg(not(all(target_os = "ios", not(test))))]
pub(in crate::app) fn voices() -> Vec<(String, String)> {
    vec![
        ("samantha".into(), "Samantha (en-US)".into()),
        ("anna".into(), "Anna (de-DE)".into()),
    ]
}
