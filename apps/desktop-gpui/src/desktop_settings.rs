//! Desktop-owned Sharing & access settings, stored in the T3 home next to the server settings.
//! The Electron shell keeps the same `desktop-settings.json` keys; GPUI reads them when it
//! starts its backend and the Sharing & access rows edit them. The running backend keeps the
//! values it started with until the backend restarts.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const FILE: &str = "desktop-settings.json";
pub const DEFAULT_TAILSCALE_SERVE_PORT: u16 = 443;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerExposureMode {
    #[default]
    LocalOnly,
    NetworkAccessible,
}

impl ServerExposureMode {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::LocalOnly => "local-only",
            Self::NetworkAccessible => "network-accessible",
        }
    }

    pub fn is_network_accessible(self) -> bool {
        self == Self::NetworkAccessible
    }
}

/// The subset of `DesktopSettings` Sharing & access owns. Other desktop settings are preserved
/// when this is written back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSettings {
    #[serde(default)]
    pub server_exposure_mode: ServerExposureMode,
    #[serde(default)]
    pub tailscale_serve_enabled: bool,
    #[serde(default = "default_tailscale_serve_port")]
    pub tailscale_serve_port: u16,
}

fn default_tailscale_serve_port() -> u16 {
    DEFAULT_TAILSCALE_SERVE_PORT
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            server_exposure_mode: ServerExposureMode::LocalOnly,
            tailscale_serve_enabled: false,
            tailscale_serve_port: DEFAULT_TAILSCALE_SERVE_PORT,
        }
    }
}

impl DesktopSettings {
    pub fn bind_host(&self) -> &'static str {
        if self.server_exposure_mode.is_network_accessible() {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        }
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .unwrap_or_default()
    }

    pub fn load_for_home(home: &str) -> Self {
        Self::load_from(&Path::new(home).join(FILE))
    }

    /// Writes these keys into the existing document, keeping every key this module does not own.
    pub fn to_json(&self, existing: Option<&str>) -> String {
        let mut document = existing
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let object = document.as_object_mut().expect("object");
        object.insert(
            "serverExposureMode".to_owned(),
            json!(self.server_exposure_mode.as_wire()),
        );
        object.insert(
            "tailscaleServeEnabled".to_owned(),
            json!(self.tailscale_serve_enabled),
        );
        object.insert(
            "tailscaleServePort".to_owned(),
            json!(self.tailscale_serve_port),
        );
        document.to_string()
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        update_file(path, |existing| Ok(self.to_json(existing)))
    }
}

pub(crate) fn update_file(
    path: &Path,
    update: impl FnOnce(Option<&str>) -> io::Result<String>,
) -> io::Result<()> {
    let resolved = match std::fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(error) if error.kind() == io::ErrorKind::NotFound => path.to_owned(),
        Err(error) => return Err(error),
    };
    let path = resolved.as_path();
    let existing = match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let contents = update(existing.as_deref())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let nonce = getrandom::u64().map_err(io::Error::other)?;
    let temporary = path.with_extension(format!("json.{nonce:016x}.tmp"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let result = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

/// What the running backend was started with, and what the saved settings ask for next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExposureState {
    pub desired: DesktopSettings,
    pub active: DesktopSettings,
    pub updating: bool,
    pub error: Option<String>,
}

impl ExposureState {
    pub fn new(settings: DesktopSettings) -> Self {
        Self {
            desired: settings.clone(),
            active: settings,
            updating: false,
            error: None,
        }
    }

    /// A restart applies the saved settings to the backend.
    pub fn restart_required(&self) -> bool {
        self.desired != self.active
    }

    #[cfg(test)]
    pub fn simulated_restart(&mut self) {
        self.active = self.desired.clone();
        self.updating = false;
        self.error = None;
    }
}

/// `desktopSettingsPath` under a T3 home, when the launcher provided one.
pub fn path_for_home(home: &str) -> PathBuf {
    Path::new(home).join(FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_local_only_and_preserve_unowned_keys() {
        let settings = DesktopSettings::default();
        assert_eq!(settings.bind_host(), "127.0.0.1");
        let json = settings.to_json(Some(r#"{"mainWindowMaximized":true}"#));
        let value: Value = serde_json::from_str(&json).expect("json");
        assert_eq!(value["mainWindowMaximized"], true);
        assert_eq!(value["serverExposureMode"], "local-only");
        assert_eq!(value["tailscaleServeEnabled"], false);
        assert_eq!(value["tailscaleServePort"], 443);
    }

    #[test]
    fn network_mode_binds_all_interfaces_and_restart_tracks_the_active_values() {
        let mut state = ExposureState::new(DesktopSettings::default());
        state.desired.server_exposure_mode = ServerExposureMode::NetworkAccessible;
        state.desired.tailscale_serve_enabled = true;
        state.desired.tailscale_serve_port = 8443;
        assert!(state.restart_required());
        assert_eq!(state.desired.bind_host(), "0.0.0.0");
        state.simulated_restart();
        assert!(!state.restart_required());
        assert_eq!(state.active.tailscale_serve_port, 8443);
    }

    #[test]
    fn reads_the_electron_keys_and_ignores_a_broken_document() {
        let path = std::env::temp_dir().join(format!(
            "t3-desktop-settings-{}-{}.json",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        std::fs::write(
            &path,
            r#"{"serverExposureMode":"network-accessible","tailscaleServeEnabled":true,"tailscaleServePort":8443,"mainWindowMaximized":true}"#,
        )
        .expect("write");
        let settings = DesktopSettings::load_from(&path);
        assert!(settings.server_exposure_mode.is_network_accessible());
        assert!(settings.tailscale_serve_enabled);
        assert_eq!(settings.tailscale_serve_port, 8443);
        DesktopSettings::default().save_to(&path).expect("save");
        let saved: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
        std::fs::remove_file(&path).expect("remove fixture");
        assert_eq!(saved["serverExposureMode"], "local-only");
        assert_eq!(saved["mainWindowMaximized"], true);
        assert_eq!(
            DesktopSettings::load_from(Path::new("/missing/desktop-settings.json")),
            DesktopSettings::default()
        );
    }

    #[test]
    fn writes_are_atomic_and_keep_unowned_keys() {
        let directory =
            std::env::temp_dir().join(format!("t3-desktop-settings-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("directory");
        let path = directory.join("desktop-settings.json");
        std::fs::write(&path, r#"{"mainWindowMaximized":true}"#).expect("seed");
        let mut settings = DesktopSettings::default();
        settings.server_exposure_mode = ServerExposureMode::NetworkAccessible;
        settings.tailscale_serve_enabled = true;
        settings.tailscale_serve_port = 8443;
        settings.save_to(&path).expect("save");
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(value["mainWindowMaximized"], true);
        assert_eq!(value["serverExposureMode"], "network-accessible");
        assert_eq!(value["tailscaleServeEnabled"], true);
        assert_eq!(value["tailscaleServePort"], 8443);
        assert_eq!(
            std::fs::read_dir(&directory)
                .expect("entries")
                .filter_map(Result::ok)
                .count(),
            1,
            "the temporary file must be renamed, not left behind"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
