//! The web notification sounds, played as files so sound-only mode never needs notification
//! permission. Playback happens on a short-lived thread.

use crate::thread_notifications::ThreadNotificationKind;
use std::io;

#[cfg(target_os = "macos")]
const COMPLETION_MP3: &[u8] = include_bytes!("../../web/src/assets/notification-completion.mp3");
#[cfg(target_os = "macos")]
const INPUT_MP3: &[u8] = include_bytes!("../../web/src/assets/notification-input.mp3");

#[cfg(target_os = "linux")]
const COMPLETION_MP3: &[u8] = include_bytes!("../../web/src/assets/notification-completion.mp3");
#[cfg(target_os = "linux")]
const INPUT_MP3: &[u8] = include_bytes!("../../web/src/assets/notification-input.mp3");

pub fn play(kind: ThreadNotificationKind) -> io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        std::thread::Builder::new().spawn(move || {
            if let Err(error) = play_file(kind) {
                eprintln!("[notifications] could not play sound: {error}");
            }
        })?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = kind;
        Err(io::Error::other(
            "Notification sounds are not available on this platform.",
        ))
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn play_file(kind: ThreadNotificationKind) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let bytes = match kind {
        ThreadNotificationKind::Completion => COMPLETION_MP3,
        ThreadNotificationKind::Input => INPUT_MP3,
    };
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
    let path =
        std::env::temp_dir().join(format!("t3-thread-notification-{}.mp3", hex::encode(nonce)));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    let result = file.write_all(bytes).and_then(|()| {
        drop(file);
        play_path(&path)
    });
    let removed = std::fs::remove_file(&path);
    result.and(removed)
}

#[cfg(target_os = "macos")]
fn play_path(path: &std::path::Path) -> io::Result<()> {
    let status = std::process::Command::new("/usr/bin/afplay")
        .arg(path)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("afplay exited with {status}")))
    }
}

#[cfg(target_os = "linux")]
fn play_path(path: &std::path::Path) -> io::Result<()> {
    let played = std::process::Command::new("paplay")
        .arg(path)
        .status()
        .ok()
        .filter(|status| status.success())
        .or_else(|| {
            std::process::Command::new("ffplay")
                .args(["-nodisp", "-autoexit"])
                .arg(path)
                .status()
                .ok()
                .filter(|status| status.success())
        });
    if played.is_some() {
        Ok(())
    } else {
        Err(io::Error::other(
            "neither paplay nor ffplay could play the notification sound",
        ))
    }
}
