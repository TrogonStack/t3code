//! The macOS 26 `t3-apple-speech` helper (`native/apple-speech`). Audio stays on this Mac; the
//! helper prints one JSON value and never receives credentials.

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The helper in a bundle, an explicit test/dev override, or the repo's built helper.
pub fn helper_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("T3CODE_GPUI_APPLE_SPEECH_HELPER") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if !cfg!(target_os = "macos") {
        return None;
    }
    if let Ok(executable) = std::env::current_exe() {
        let bundled = executable
            .parent()?
            .parent()?
            .join("Resources/apple-speech/t3-apple-speech");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let built = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../native/apple-speech/build")
        .join(arch)
        .join("t3-apple-speech");
    built.is_file().then_some(built)
}

fn output(helper: &Path, args: &[&str]) -> Result<String, String> {
    let child = Command::new(helper)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "Apple Speech is not available on this Mac.".to_owned())?;
    let output = child
        .wait_with_output()
        .map_err(|_| "Apple Speech could not transcribe.".to_owned())?;
    if !output.status.success() {
        return Err(match output.status.code() {
            Some(2) => "Apple Speech does not support this language.".to_owned(),
            Some(3) => "Apple Speech is not available on this Mac.".to_owned(),
            _ => "Apple Speech could not transcribe.".to_owned(),
        });
    }
    let value: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| "Apple Speech could not transcribe.".to_owned())?;
    value
        .get("value")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Apple Speech could not transcribe.".to_owned())
}

pub fn available(helper: &Path) -> Result<Vec<String>, String> {
    Ok(output(helper, &["available"])?
        .split(',')
        .filter(|locale| !locale.is_empty())
        .map(str::to_owned)
        .collect())
}

fn primary(tag: &str) -> String {
    tag.to_ascii_lowercase()
        .replace('_', "-")
        .split('-')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// `resolveAppleSpeechLocale`: the requested language, else the first system-preferred supported
/// locale, else the helper's first locale.
pub fn resolve_locale(helper: &Path, requested: &str, preferred: &[String]) -> String {
    let locales = available(helper).unwrap_or_default();
    if requested != "auto" {
        return requested.to_owned();
    }
    for candidate in preferred.iter().map(|tag| primary(tag)) {
        if let Some(found) = locales.iter().find(|locale| primary(locale) == candidate) {
            return found.clone();
        }
    }
    locales
        .first()
        .cloned()
        .unwrap_or_else(|| "en-US".to_owned())
}

pub fn prepare(helper: &Path, locale: &str) -> Result<String, String> {
    output(helper, &["prepare", locale])
}

fn wav(pcm: &[f32]) -> Vec<u8> {
    let samples = pcm.len();
    let mut bytes = Vec::with_capacity(44 + samples * 2);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + samples as u32 * 2).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&16_000u32.to_le_bytes());
    bytes.extend_from_slice(&32_000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(samples as u32 * 2).to_le_bytes());
    for sample in pcm {
        let clamped = if sample.is_finite() {
            sample.clamp(-1., 1.)
        } else {
            0.
        };
        bytes.extend_from_slice(&((clamped * 32767.).round() as i16).to_le_bytes());
    }
    bytes
}

/// Resolves and prepares the locale, writes a temporary WAV, and returns the helper's transcript.
pub fn transcribe(
    helper: &Path,
    locale: &str,
    preferred: &[String],
    pcm: &[f32],
) -> Result<String, String> {
    if pcm.is_empty() {
        return Err("No audio was recorded. Try again.".to_owned());
    }
    let locale = resolve_locale(helper, locale, preferred);
    let locale = prepare(helper, &locale)?;
    let file = std::env::temp_dir().join(format!(
        "t3-gpui-apple-speech-{}.wav",
        crate::settings_voice::uuid()
    ));
    let mut handle = std::fs::File::create(&file)
        .map_err(|_| "Apple Speech could not transcribe.".to_owned())?;
    handle
        .write_all(&wav(pcm))
        .map_err(|_| "Apple Speech could not transcribe.".to_owned())?;
    drop(handle);
    let result = output(
        helper,
        &["transcribe", &locale, file.to_string_lossy().as_ref()],
    );
    let _ = std::fs::remove_file(file);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_is_16khz_mono_pcm() {
        let bytes = wav(&[0., 1., -1.]);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(
            u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            16_000
        );
        assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 1);
        assert_eq!(i16::from_le_bytes(bytes[44..46].try_into().unwrap()), 0);
        assert_eq!(i16::from_le_bytes(bytes[46..48].try_into().unwrap()), 32767);
        assert_eq!(
            i16::from_le_bytes(bytes[48..50].try_into().unwrap()),
            -32767
        );
    }

    #[test]
    fn primary_language_matches_bcp47() {
        assert_eq!(primary("fr-CA"), "fr");
        assert_eq!(primary("EN_us"), "en");
    }

    #[cfg(unix)]
    #[test]
    fn a_fixture_helper_answers_available_prepare_and_transcribe() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "t3-gpui-apple-speech-test-{}",
            crate::settings_voice::uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let helper = dir.join("t3-apple-speech");
        std::fs::write(
            &helper,
            r#"#!/bin/sh
case "$1" in
  available) printf '%s' '{"value":"en-US,fr-FR"}' ;;
  prepare) printf '%s' '{"value":"fr-FR"}' ;;
  transcribe) printf '%s' '{"value":"bonjour"}' ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(available(&helper).unwrap(), vec!["en-US", "fr-FR"]);
        let text = transcribe(&helper, "auto", &["fr-CA".to_owned()], &[0.1, -0.1]).unwrap();
        assert_eq!(text, "bonjour");
        let _ = std::fs::remove_dir_all(dir);
    }
}
