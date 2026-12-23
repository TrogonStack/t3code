use crate::settings_snapshot::Sound;
#[cfg(target_os = "macos")]
use std::io::{self, Write};

#[cfg(target_os = "macos")]
const SOFT_POP_MP3: &[u8] = include_bytes!("../../web/src/assets/snap-shot-whoosh.mp3");
#[cfg(target_os = "macos")]
const CAMERA_SHUTTER_MP3: &[u8] = include_bytes!("../../web/src/assets/snap-shot-click.mp3");

#[cfg(target_os = "macos")]
pub fn play(sound: Sound) {
    if let Err(error) = std::thread::Builder::new().spawn(move || {
        if let Err(error) = play_macos(sound) {
            eprintln!("[snapshots] could not preview capture sound: {error}");
        }
    }) {
        eprintln!("[snapshots] could not start capture sound preview: {error}");
    }
}

#[cfg(not(target_os = "macos"))]
pub fn play(_sound: Sound) {}

#[cfg(target_os = "macos")]
fn play_macos(sound: Sound) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;

    let bytes = match sound {
        Sound::SoftPop => SOFT_POP_MP3,
        Sound::CameraShutter => CAMERA_SHUTTER_MP3,
    };
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
    let path = std::env::temp_dir().join(format!("t3-snap-shot-{}.mp3", hex::encode(nonce)));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;

    let prepared = file.write_all(bytes);
    drop(file);
    let played = prepared.and_then(|()| {
        let status = std::process::Command::new("/usr/bin/afplay")
            .arg(&path)
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("afplay exited with {status}")))
        }
    });
    played.and(std::fs::remove_file(path))
}
