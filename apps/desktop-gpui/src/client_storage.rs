//! Desktop client storage and the local environment switch.
//!
//! The web's `ClientStorageSetting` and `LocalEnvironmentSetting` read these through the desktop
//! bridge. GPUI owns the same two preferences: a memory-only mode keeps secrets in this process
//! only, and the local environment preference decides whether this app starts its bundled
//! server. Both take effect on the next launch, so changing one relaunches the app.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StorageMode {
    #[default]
    Persistent,
    Memory,
}

impl StorageMode {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Persistent => "persistent",
            Self::Memory => "memory",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "persistent" => Some(Self::Persistent),
            "memory" => Some(Self::Memory),
            _ => None,
        }
    }

    pub fn memory_only(self) -> bool {
        self == Self::Memory
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageSettings {
    pub mode: StorageMode,
    /// An administrator locked the mode through the environment.
    pub managed: bool,
}

fn storage_path_in(home: &Path) -> PathBuf {
    home.join("client-storage.json")
}

fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, contents)?;
    std::fs::rename(temp, path)
}

fn settings_path_in(home: &Path) -> PathBuf {
    home.join("client-settings.json")
}

fn home() -> Option<PathBuf> {
    let home = std::env::var(crate::config::ENV_HOME).ok()?;
    (!home.trim().is_empty()).then(|| PathBuf::from(home))
}

pub fn storage_path() -> Option<PathBuf> {
    Some(storage_path_in(&home()?))
}

/// `T3CODE_DESKTOP_CLIENT_STORAGE` and the older `T3CODE_PRIVATE_CLIENT` lock the mode.
fn managed_mode() -> Option<StorageMode> {
    if std::env::var("T3CODE_PRIVATE_CLIENT").is_ok_and(|value| value.eq_ignore_ascii_case("true"))
    {
        return Some(StorageMode::Memory);
    }
    std::env::var("T3CODE_DESKTOP_CLIENT_STORAGE")
        .ok()
        .and_then(|value| StorageMode::from_wire(value.trim()))
}

/// `readPreference`: a missing file is persistent, while an unreadable one keeps secrets out of
/// the persistent store rather than silently writing there.
pub fn read_storage_mode_from(path: &Path) -> StorageMode {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return StorageMode::Persistent;
        }
        Err(_) => return StorageMode::Memory,
    };
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| value.get("mode")?.as_str().and_then(StorageMode::from_wire))
        .unwrap_or(StorageMode::Memory)
}

pub fn write_storage_mode_to(path: &Path, mode: StorageMode) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| {
            "Could not change client storage. Your current mode remains active.".to_owned()
        })?;
    }
    let text = json!({ "mode": mode.wire() }).to_string();
    write_atomic(path, &text).map_err(|_| {
        "Could not change client storage. Your current mode remains active.".to_owned()
    })?;
    Ok(())
}

pub fn storage_settings() -> StorageSettings {
    // A confirmed change applies at restart, so in-flight requests keep using this launch's store.
    static ACTIVE: OnceLock<StorageSettings> = OnceLock::new();
    *ACTIVE.get_or_init(|| match home() {
        Some(home) => storage_settings_in(&home),
        None => resolve_storage_settings(None),
    })
}

pub fn storage_settings_in(home: &Path) -> StorageSettings {
    resolve_storage_settings(Some(home))
}

fn resolve_storage_settings(home: Option<&Path>) -> StorageSettings {
    let managed = managed_mode();
    StorageSettings {
        mode: managed.unwrap_or_else(|| {
            home.map(|home| read_storage_mode_from(&storage_path_in(home)))
                .unwrap_or_default()
        }),
        managed: managed.is_some(),
    }
}

pub fn memory_only() -> bool {
    storage_settings().mode.memory_only()
}

/// `LocalEnvironmentSetting`: the preference lives beside the other client settings.
pub fn read_local_environment_from(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            let object = value.as_object()?;
            let settings = object
                .get("settings")
                .and_then(Value::as_object)
                .unwrap_or(object);
            settings.get("localEnvironmentEnabled")?.as_bool()
        })
        .unwrap_or(true)
}

pub fn write_local_environment_to(path: &Path, enabled: bool) -> Result<(), String> {
    let mut document = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let target = match document.get_mut("settings") {
        Some(Value::Object(settings)) => settings,
        _ => document.as_object_mut().expect("object"),
    };
    target.insert("localEnvironmentEnabled".to_owned(), json!(enabled));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "Couldn't change this setting.".to_owned())?;
    }
    write_atomic(path, &document.to_string())
        .map_err(|_| "Couldn't change this setting.".to_owned())?;
    Ok(())
}

/// Memory-only mode has no local server, exactly as the web's setting is disabled there.
pub fn local_environment_enabled() -> bool {
    !memory_only()
        && home()
            .map(|home| read_local_environment_from(&settings_path_in(&home)))
            .unwrap_or(true)
}

pub fn local_environment_enabled_in(home: &Path) -> bool {
    if storage_settings_in(home).mode.memory_only() {
        return false;
    }
    read_local_environment_from(&settings_path_in(home))
}

pub fn set_local_environment_enabled(enabled: bool) -> Result<(), String> {
    if memory_only() {
        return Err(
            "Memory-only client storage uses remote environments. Change client storage to enable a local server."
                .to_owned(),
        );
    }
    let path = home()
        .map(|home| settings_path_in(&home))
        .ok_or_else(|| "Couldn't change this setting.".to_owned())?;
    write_local_environment_to(&path, enabled)
}

pub fn set_storage_mode(mode: StorageMode) -> Result<(), String> {
    if storage_settings().managed {
        return Err("Client storage is managed by this app's configuration.".to_owned());
    }
    let path = storage_path().ok_or_else(|| {
        "Could not change client storage. Your current mode remains active.".to_owned()
    })?;
    write_storage_mode_to(&path, mode)
}

type RestartHook = Box<dyn Fn() + Send + Sync + 'static>;

fn restart_hook() -> &'static Mutex<Option<RestartHook>> {
    static HOOK: OnceLock<Mutex<Option<RestartHook>>> = OnceLock::new();
    HOOK.get_or_init(Mutex::default)
}

fn relaunch_requested() -> &'static AtomicBool {
    static REQUESTED: AtomicBool = AtomicBool::new(false);
    &REQUESTED
}

/// Asks the app to relaunch as it quits, after its supervised server has stopped.
pub fn request_relaunch() {
    relaunch_requested().store(true, Ordering::SeqCst);
}

pub fn take_relaunch_request() -> bool {
    relaunch_requested().swap(false, Ordering::SeqCst)
}

#[cfg(test)]
pub fn set_restart_hook_for_test(hook: Option<RestartHook>) {
    if let Ok(mut slot) = restart_hook().lock() {
        *slot = hook;
    }
}

/// Starts a fresh copy of this app. The caller quits after this returns.
pub fn relaunch() -> Result<(), String> {
    let executable = std::env::current_exe()
        .map_err(|_| "Could not restart T3 Code. Your current mode remains active.".to_owned())?;
    std::process::Command::new(executable)
        .args(std::env::args().skip(1))
        .spawn()
        .map_err(|_| "Could not restart T3 Code. Your current mode remains active.".to_owned())?;
    Ok(())
}

/// Returns true when a test hook consumed the restart; the caller then stays up.
pub fn restart_for_test() -> bool {
    restart_hook()
        .lock()
        .ok()
        .and_then(|hook| hook.as_ref().map(|hook| hook()))
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "t3-gpui-client-storage-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn a_missing_or_invalid_storage_preference_follows_the_web_rule() {
        let dir = temp_dir("storage-read");
        let path = storage_path_in(&dir);
        assert_eq!(read_storage_mode_from(&path), StorageMode::Persistent);
        std::fs::write(&path, "not json").expect("write");
        assert_eq!(read_storage_mode_from(&path), StorageMode::Memory);
        std::fs::write(&path, r#"{"mode":"memory"}"#).expect("write");
        assert_eq!(read_storage_mode_from(&path), StorageMode::Memory);
        std::fs::write(&path, r#"{"mode":"persistent"}"#).expect("write");
        assert_eq!(read_storage_mode_from(&path), StorageMode::Persistent);
        assert_eq!(read_storage_mode_from(&dir), StorageMode::Memory);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn storage_and_local_environment_writes_keep_the_other_keys() {
        let dir = temp_dir("storage-write");
        let settings = settings_path_in(&dir);
        std::fs::write(&settings, r#"{"settings":{"language":"en"}}"#).expect("seed");
        write_local_environment_to(&settings, false).expect("write local");
        assert!(!read_local_environment_from(&settings));
        let document: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).expect("read")).expect("json");
        assert_eq!(document["settings"]["language"], "en");
        assert_eq!(document["settings"]["localEnvironmentEnabled"], false);

        let storage = storage_path_in(&dir);
        write_storage_mode_to(&storage, StorageMode::Memory).expect("write storage");
        assert_eq!(read_storage_mode_from(&storage), StorageMode::Memory);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_local_environment_defaults_on_and_memory_mode_turns_it_off() {
        let dir = temp_dir("local-default");
        assert!(read_local_environment_from(&settings_path_in(&dir)));
        assert!(StorageMode::Memory.memory_only());
        assert!(!StorageMode::Persistent.memory_only());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
