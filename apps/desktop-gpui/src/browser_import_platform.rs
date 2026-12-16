//! Host browser discovery for the cookie import boundary.
//!
//! Discovery reads browser metadata only. Cookie values are read by the selected source adapter
//! after the import coordinator has checked policy, destination availability, browser state, and
//! platform permission. Tests use a synthetic home directory and never the user's browsers.

use crate::browser_import::{
    BrowserEngine, CookieBatch, CookieSource, FailureReason, ImportSource, Platform,
    ProfileDiscovery, SourceProfile, UnavailableReason,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
struct Definition {
    id: &'static str,
    name: &'static str,
    engine: BrowserEngine,
    mac_app: &'static str,
    mac_data: &'static [&'static str],
    linux_data: &'static [&'static str],
    process_names: &'static [&'static str],
}

const SOURCES: &[Definition] = &[
    Definition {
        id: "chrome",
        name: "Chrome",
        engine: BrowserEngine::Chromium,
        mac_app: "Google Chrome",
        mac_data: &["Google", "Chrome"],
        linux_data: &["google-chrome"],
        process_names: &["Google Chrome", "chrome"],
    },
    Definition {
        id: "chromium",
        name: "Chromium",
        engine: BrowserEngine::Chromium,
        mac_app: "Chromium",
        mac_data: &["Chromium"],
        linux_data: &["chromium"],
        process_names: &["Chromium", "chromium"],
    },
    Definition {
        id: "edge",
        name: "Microsoft Edge",
        engine: BrowserEngine::Chromium,
        mac_app: "Microsoft Edge",
        mac_data: &["Microsoft Edge"],
        linux_data: &["microsoft-edge"],
        process_names: &["Microsoft Edge", "msedge"],
    },
    Definition {
        id: "brave",
        name: "Brave",
        engine: BrowserEngine::Chromium,
        mac_app: "Brave Browser",
        mac_data: &["BraveSoftware", "Brave-Browser"],
        linux_data: &["BraveSoftware", "Brave-Browser"],
        process_names: &["Brave Browser", "brave"],
    },
    Definition {
        id: "vivaldi",
        name: "Vivaldi",
        engine: BrowserEngine::Chromium,
        mac_app: "Vivaldi",
        mac_data: &["Vivaldi"],
        linux_data: &["vivaldi"],
        process_names: &["Vivaldi", "vivaldi"],
    },
    Definition {
        id: "opera",
        name: "Opera",
        engine: BrowserEngine::Chromium,
        mac_app: "Opera",
        mac_data: &["com.operasoftware.Opera"],
        linux_data: &["opera"],
        process_names: &["Opera", "opera"],
    },
    Definition {
        id: "arc",
        name: "Arc",
        engine: BrowserEngine::Chromium,
        mac_app: "Arc",
        mac_data: &["Arc", "User Data"],
        linux_data: &[],
        process_names: &["Arc"],
    },
    Definition {
        id: "helium",
        name: "Helium",
        engine: BrowserEngine::Chromium,
        mac_app: "Helium",
        mac_data: &["net.imput.helium"],
        linux_data: &["net.imput.helium"],
        process_names: &["Helium", "helium"],
    },
    Definition {
        id: "firefox",
        name: "Firefox",
        engine: BrowserEngine::Firefox,
        mac_app: "Firefox",
        mac_data: &["Firefox"],
        linux_data: &[".mozilla", "firefox"],
        process_names: &["firefox", "Firefox"],
    },
    Definition {
        id: "zen",
        name: "Zen",
        engine: BrowserEngine::Firefox,
        mac_app: "Zen",
        mac_data: &["zen"],
        linux_data: &["zen"],
        process_names: &["Zen", "zen"],
    },
    Definition {
        id: "safari",
        name: "Safari",
        engine: BrowserEngine::Safari,
        mac_app: "Safari",
        mac_data: &[
            "Containers",
            "com.apple.Safari",
            "Data",
            "Library",
            "Cookies",
        ],
        linux_data: &[],
        process_names: &["Safari"],
    },
];

#[derive(Clone, Debug, Default)]
struct ProfileDirectories {
    linux_config: Option<PathBuf>,
    linux_chrome: Option<PathBuf>,
    roaming: Option<PathBuf>,
    local: Option<PathBuf>,
}

impl ProfileDirectories {
    fn system() -> Self {
        let directory = |key: &str| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        Self {
            linux_config: directory("XDG_CONFIG_HOME"),
            linux_chrome: directory("CHROME_CONFIG_HOME"),
            roaming: directory("APPDATA"),
            local: directory("LOCALAPPDATA"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BrowserImportPlatform {
    directories: ProfileDirectories,
    home: PathBuf,
    applications: Vec<PathBuf>,
    platform: Platform,
    process_names_running: fn(&[&str]) -> bool,
}

impl BrowserImportPlatform {
    pub fn system() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let mut applications = vec![PathBuf::from("/Applications")];
        if !home.as_os_str().is_empty() {
            applications.push(home.join("Applications"));
        }
        Self {
            home,
            applications,
            directories: ProfileDirectories::system(),
            platform: Platform::current(),
            process_names_running,
        }
    }

    #[cfg(test)]
    pub fn synthetic(home: PathBuf, applications: Vec<PathBuf>, platform: Platform) -> Self {
        Self {
            home,
            applications,
            platform,
            directories: ProfileDirectories::default(),
            process_names_running: |_| false,
        }
    }

    pub fn discover(&self) -> Vec<ImportSource> {
        SOURCES
            .iter()
            .map(|definition| self.discover_one(definition))
            .collect()
    }

    fn data_root(&self, definition: &Definition) -> Option<PathBuf> {
        if self.platform == Platform::MacOs && definition.engine == BrowserEngine::Safari {
            let mut root = self.home.join("Library");
            for segment in definition.mac_data {
                root.push(segment);
            }
            return Some(root);
        }
        let mut root = match self.platform {
            Platform::MacOs => self.home.join("Library/Application Support"),
            Platform::Linux => self.home.join(".config"),
            Platform::Windows | Platform::Other => return None,
        };
        let segments = match self.platform {
            Platform::MacOs => definition.mac_data,
            Platform::Linux => definition.linux_data,
            Platform::Windows | Platform::Other => &[],
        };
        if segments.is_empty() {
            return None;
        }
        for segment in segments {
            root.push(segment);
        }
        if self.platform == Platform::Linux
            && matches!(definition.id, "chrome" | "chromium" | "brave")
        {
            root = self.home.join(".config");
            for segment in segments {
                root.push(segment);
            }
        }
        Some(root)
    }

    fn app_installed(&self, definition: &Definition) -> bool {
        if self.platform != Platform::MacOs {
            return self.data_root(definition).is_some_and(|root| root.exists());
        }
        let bundle = format!("{}.app", definition.mac_app);
        self.applications
            .iter()
            .any(|directory| directory.join(&bundle).exists())
            || (definition.id == "safari"
                && Path::new("/System/Cryptexes/App/System/Applications/Safari.app").exists())
    }

    fn cookie_database(&self, definition: &Definition, directory: &str) -> Option<PathBuf> {
        let root = self.data_root(definition)?;
        let profile = if Path::new(directory).is_absolute() {
            PathBuf::from(directory)
        } else {
            root.join(directory)
        };
        let candidates: Vec<PathBuf> = match definition.engine {
            BrowserEngine::Chromium => {
                vec![profile.join("Network/Cookies"), profile.join("Cookies")]
            }
            BrowserEngine::Firefox => vec![profile.join("cookies.sqlite")],
            BrowserEngine::Safari => vec![profile.join("Cookies.binarycookies")],
        };
        candidates.into_iter().find(|path| path.is_file())
    }

    fn profiles(&self, definition: &Definition) -> Vec<SourceProfile> {
        let Some(root) = self.data_root(definition) else {
            return Vec::new();
        };
        match definition.engine {
            BrowserEngine::Safari => self.safari_profiles(&root),
            BrowserEngine::Firefox => self.firefox_profiles(&root),
            BrowserEngine::Chromium => self.chromium_profiles(&root),
        }
    }

    fn declared_chromium_profiles(root: &Path) -> io::Result<Vec<SourceProfile>> {
        #[derive(Deserialize)]
        struct LocalState {
            #[serde(default)]
            profile: ProfileMetadata,
        }
        #[derive(Default, Deserialize)]
        struct ProfileMetadata {
            #[serde(default)]
            info_cache: BTreeMap<String, Label>,
        }
        #[derive(Deserialize)]
        struct Label {
            name: Option<String>,
        }
        let file = metadata_file(&root.join("Local State"))?;
        let state: LocalState = serde_json::from_reader(BufReader::new(file))?;
        Ok(state
            .profile
            .info_cache
            .into_iter()
            .filter(|(directory, _)| safe_profile_directory(directory))
            .map(|(directory, label)| SourceProfile {
                directory,
                name: label.name.unwrap_or_default().trim().to_owned(),
                cookie_count: None,
            })
            .collect())
    }

    // Keep metadata locations aligned with desktop's BrowserImport/Sources.ts.
    fn profile_roots(&self, definition: &Definition) -> Vec<PathBuf> {
        let dirs = &self.directories;
        match self.platform {
            Platform::MacOs if self.home.is_absolute() && self.app_installed(definition) => {
                self.data_root(definition).into_iter().collect()
            }
            Platform::Linux if self.home.is_absolute() && !definition.linux_data.is_empty() => {
                let config = dirs
                    .linux_config
                    .clone()
                    .unwrap_or_else(|| self.home.join(".config"));
                let base = match definition.id {
                    "firefox" => self.home.clone(),
                    "chrome" | "chromium" => dirs.linux_chrome.clone().unwrap_or(config),
                    _ => config,
                };
                let mut roots = vec![base.join(definition.linux_data.iter().collect::<PathBuf>())];
                match definition.id {
                    "firefox" => roots.push(self.home.join("snap/firefox/common/.mozilla/firefox")),
                    "zen" => roots.extend([
                        self.home.join(".zen"),
                        self.home.join(".var/app/app.zen_browser.zen/zen"),
                    ]),
                    _ => {}
                }
                roots
            }
            Platform::Windows => match definition.id {
                "firefox" => dirs
                    .roaming
                    .as_ref()
                    .map(|base| base.join("Mozilla/Firefox")),
                "zen" => dirs.roaming.as_ref().map(|base| base.join("zen")),
                "helium" => dirs
                    .local
                    .as_ref()
                    .map(|base| base.join("imput/Helium/User Data")),
                _ => None,
            }
            .into_iter()
            .collect(),
            _ => Vec::new(),
        }
    }

    fn declared_profiles(engine: BrowserEngine, root: &Path) -> io::Result<Vec<SourceProfile>> {
        match engine {
            BrowserEngine::Chromium => Self::declared_chromium_profiles(root),
            BrowserEngine::Firefox => {
                let mut ini = String::new();
                metadata_file(&root.join("profiles.ini"))?.read_to_string(&mut ini)?;
                let ini = ini.trim_start_matches('\u{feff}');
                if !ini.trim().is_empty()
                    && !ini.lines().any(|line| {
                        let line = line.trim();
                        line.starts_with('[') && line.ends_with(']')
                    })
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(parse_firefox_profiles(ini, root))
            }
            BrowserEngine::Safari => Ok(Vec::new()),
        }
    }

    fn chromium_profiles(&self, root: &Path) -> Vec<SourceProfile> {
        let mut declared = Self::declared_chromium_profiles(root).unwrap_or_default();
        for profile in &mut declared {
            if profile.name.is_empty() {
                profile.name.clone_from(&profile.directory);
            }
        }
        if !declared.is_empty() {
            return declared;
        }
        std::fs::read_dir(root)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                (safe_profile_directory(&name) && entry.path().is_dir()).then_some(name)
            })
            .map(|directory| SourceProfile {
                name: directory.clone(),
                directory,
                cookie_count: None,
            })
            .collect()
    }

    fn firefox_profiles(&self, root: &Path) -> Vec<SourceProfile> {
        let ini = std::fs::read_to_string(root.join("profiles.ini")).unwrap_or_default();
        let mut profiles = parse_firefox_profiles(&ini, root);
        for profile in &mut profiles {
            if profile.name.is_empty() {
                profile.name.clone_from(&profile.directory);
            }
        }
        if profiles.is_empty() {
            for base in [root.to_path_buf(), root.join("Profiles")] {
                let Ok(entries) = std::fs::read_dir(&base) else {
                    continue;
                };
                for entry in entries.filter_map(Result::ok) {
                    if !entry.path().is_dir() {
                        continue;
                    }
                    let directory = entry.file_name().to_string_lossy().into_owned();
                    let directory = if base.ends_with("Profiles") {
                        format!("Profiles/{directory}")
                    } else {
                        directory
                    };
                    let profile = if Path::new(&directory).is_absolute() {
                        PathBuf::from(&directory)
                    } else {
                        root.join(&directory)
                    };
                    if profile.join("cookies.sqlite").is_file() {
                        profiles.push(SourceProfile {
                            name: entry.file_name().to_string_lossy().into_owned(),
                            directory,
                            cookie_count: None,
                        });
                    }
                }
            }
        }
        profiles
    }

    fn safari_profiles(&self, cookie_root: &Path) -> Vec<SourceProfile> {
        let mut profiles = vec![SourceProfile {
            directory: cookie_root.to_string_lossy().into_owned(),
            name: "Safari".into(),
            cookie_count: None,
        }];
        let library = cookie_root.parent().unwrap_or(cookie_root);
        let stores = library.join("WebKit/WebsiteDataStore");
        let Ok(entries) = std::fs::read_dir(stores) else {
            return profiles;
        };
        for entry in entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_dir())
        {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !safari_profile_id(&id) {
                continue;
            }
            let directory = entry.path().join("Cookies");
            if directory.join("Cookies.binarycookies").is_file() {
                profiles.push(SourceProfile {
                    directory: directory.to_string_lossy().into_owned(),
                    name: id,
                    cookie_count: None,
                });
            }
        }
        profiles
    }

    fn discover_one(&self, definition: &Definition) -> ImportSource {
        let platform_supported = match self.platform {
            Platform::MacOs => true,
            Platform::Linux => definition.engine != BrowserEngine::Safari,
            Platform::Windows | Platform::Other => false,
        };
        if !platform_supported {
            return ImportSource {
                id: definition.id.into(),
                name: definition.name.into(),
                profiles: Vec::new(),
                unavailable: Some(UnavailableReason::UnsupportedPlatform),
            };
        }
        if !self.app_installed(definition) {
            return ImportSource {
                id: definition.id.into(),
                name: definition.name.into(),
                profiles: Vec::new(),
                unavailable: Some(UnavailableReason::NotInstalled),
            };
        }
        let profiles = self.profiles(definition);
        let installed = profiles.iter().any(|profile| {
            self.cookie_database(definition, &profile.directory)
                .is_some()
        });
        let unavailable = if !installed {
            Some(UnavailableReason::NotInstalled)
        } else if self.is_running(definition) {
            Some(UnavailableReason::BrowserRunning)
        } else if definition.engine == BrowserEngine::Safari
            && self.safari_access_denied(definition)
        {
            Some(UnavailableReason::NeedsFullDiskAccess)
        } else {
            None
        };
        ImportSource {
            id: definition.id.into(),
            name: definition.name.into(),
            profiles,
            unavailable,
        }
    }

    fn is_running(&self, definition: &Definition) -> bool {
        if definition.engine == BrowserEngine::Safari {
            return false;
        }
        if self.platform == Platform::MacOs {
            if let Some(root) = self.data_root(definition)
                && let Ok(target) = std::fs::read_link(root.join("SingletonLock"))
            {
                return singleton_lock_held(&target.to_string_lossy(), &hostname());
            }
        }
        (self.process_names_running)(definition.process_names)
    }

    fn safari_access_denied(&self, definition: &Definition) -> bool {
        let Some(root) = self.data_root(definition) else {
            return false;
        };
        let cookie = root.join("Cookies.binarycookies");
        if !cookie.is_file() {
            return false;
        }
        match std::fs::File::open(cookie) {
            Ok(_) => false,
            Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
        }
    }
}

impl CookieSource for BrowserImportPlatform {
    fn profile_names(&self) -> ProfileDiscovery {
        let mut result = ProfileDiscovery::default();
        for definition in SOURCES
            .iter()
            .filter(|source| source.engine != BrowserEngine::Safari)
        {
            let mut profiles = Vec::new();
            for root in self.profile_roots(definition) {
                match Self::declared_profiles(definition.engine, &root) {
                    Ok(found) => profiles.extend(found),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => result.read_failed = true,
                }
            }
            profiles.retain(|p| {
                !p.name.trim().is_empty()
                    && !p.name.chars().any(char::is_control)
                    && !Path::new(&p.name).is_absolute()
            });
            if profiles.is_empty() {
                continue;
            }
            // The picker only needs a label and a selection index. Keep browser paths out of it.
            for (index, profile) in profiles.iter_mut().enumerate() {
                profile.directory = index.to_string();
            }
            result.sources.push(ImportSource {
                id: definition.id.into(),
                name: definition.name.into(),
                profiles,
                unavailable: None,
            });
        }
        result
    }

    fn discover(&self) -> Vec<ImportSource> {
        BrowserImportPlatform::discover(self)
    }

    fn source(&self, id: &str) -> Option<ImportSource> {
        let definition = SOURCES.iter().find(|definition| definition.id == id)?;
        Some(self.discover_one(definition))
    }

    fn read_cookies(
        &self,
        _source_id: &str,
        _profile_directory: &str,
    ) -> Result<CookieBatch, FailureReason> {
        // No production target is connected to this adapter yet. Keep the boundary explicit
        // rather than reading a user's cookie database for a destination that cannot use it.
        Err(FailureReason::ReadFailed)
    }

    fn full_disk_access_granted(&self) -> bool {
        if self.platform != Platform::MacOs {
            return true;
        }
        let Some(safari) = SOURCES.iter().find(|definition| definition.id == "safari") else {
            return true;
        };
        !self.safari_access_denied(safari)
    }

    fn full_disk_access_settings_url(&self) -> Option<&'static str> {
        (self.platform == Platform::MacOs)
            .then_some("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
    }
}

fn metadata_file(path: &Path) -> io::Result<std::fs::File> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options.open(path)
}

fn safe_profile_directory(directory: &str) -> bool {
    !directory.is_empty()
        && directory != "."
        && directory != ".."
        && !directory.contains(['/', '\\', '\0'])
}

fn safari_profile_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn parse_firefox_profiles(ini: &str, root: &Path) -> Vec<SourceProfile> {
    #[derive(Default)]
    struct Entry {
        name: Option<String>,
        path: Option<String>,
        relative: Option<String>,
        active: bool,
    }
    fn flush(entry: &mut Entry, root: &Path, profiles: &mut Vec<SourceProfile>) {
        if !entry.active {
            return;
        }
        let Some(path) = entry.path.take() else {
            return;
        };
        let relative = entry.relative.as_deref().unwrap_or("1");
        if !matches!(relative, "0" | "1") || path.contains('\0') {
            return;
        }
        let directory = if relative == "1" {
            let candidate = Path::new(&path);
            if candidate.is_absolute() {
                return;
            }
            let resolved = root.join(candidate);
            let Ok(relative_path) = resolved.strip_prefix(root) else {
                return;
            };
            if relative_path
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
            {
                return;
            }
            path
        } else if Path::new(&path).is_absolute() {
            path
        } else {
            return;
        };
        let name = entry
            .name
            .take()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_default();
        profiles.push(SourceProfile {
            directory,
            name,
            cookie_count: None,
        });
    }

    let mut profiles = Vec::new();
    let mut entry = Entry::default();
    for raw in ini.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            flush(&mut entry, root, &mut profiles);
            let tag = line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
                .unwrap_or("");
            entry = Entry {
                active: tag
                    .get(..7)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Profile"))
                    && tag.get(7..).is_some_and(|suffix| {
                        !suffix.is_empty()
                            && suffix.chars().all(|character| character.is_ascii_digit())
                    }),
                ..Entry::default()
            };
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().to_owned();
        match key.trim().to_ascii_lowercase().as_str() {
            "name" => entry.name = Some(value),
            "path" => entry.path = Some(value),
            "isrelative" => entry.relative = Some(value),
            _ => {}
        }
    }
    flush(&mut entry, root, &mut profiles);
    profiles
}

fn hostname() -> String {
    #[cfg(unix)]
    {
        let mut buffer = [0u8; 256];
        // SAFETY: the buffer is writable and its length is passed to gethostname.
        let result = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
        if result == 0 {
            let end = buffer
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(buffer.len());
            return String::from_utf8_lossy(&buffer[..end]).into_owned();
        }
    }
    String::new()
}

fn singleton_lock_held(target: &str, current_host: &str) -> bool {
    let Some((host, pid)) = target.rsplit_once('-') else {
        return true;
    };
    let Ok(pid) = pid.parse::<i32>() else {
        return true;
    };
    if pid <= 0 || host != current_host {
        return true;
    }
    // SAFETY: signal 0 only checks whether the process exists.
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

fn process_names_running(names: &[&str]) -> bool {
    let Ok(output) = std::process::Command::new("ps")
        .args(["-axo", "comm="])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let processes = String::from_utf8_lossy(&output.stdout);
    processes.lines().any(|process| {
        let name = Path::new(process.trim())
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(process.trim());
        names.iter().any(|candidate| name == *candidate)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    #[test]
    fn discovers_only_supported_browsers_with_disposable_profiles() {
        let home = std::env::temp_dir().join(format!(
            "t3-gpui-browser-discovery-{}",
            crate::settings_voice::uuid()
        ));
        let applications = home.join("Applications");
        let chrome = home.join("Library/Application Support/Google/Chrome");
        write(
            &chrome.join("Local State"),
            r#"{"profile":{"info_cache":{"Default":{"name":"Personal"},"Profile 1":{"name":"Work"},"../escape":{"name":"bad"}}}}"#,
        );
        write(&chrome.join("Default/Cookies"), "synthetic");
        write(&chrome.join("Profile 1/Network/Cookies"), "synthetic");
        std::fs::create_dir_all(applications.join("Google Chrome.app")).unwrap();
        let mut platform =
            BrowserImportPlatform::synthetic(home.clone(), vec![applications], Platform::MacOs);
        let names = platform.profile_names().sources;
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].profiles[0].name, "Personal");
        assert_eq!(names[0].profiles[1].name, "Work");
        assert_eq!(names[0].profiles[1].directory, "1");
        let sources: Vec<_> = platform
            .discover()
            .into_iter()
            .filter(ImportSource::importable)
            .collect();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].id, "chrome");
        assert_eq!(
            sources[0]
                .profiles
                .iter()
                .map(|profile| profile.name.as_str())
                .collect::<Vec<_>>(),
            ["Personal", "Work"]
        );
        assert_eq!(sources[0].unavailable, None);
        platform.process_names_running = |_| true;
        assert_eq!(
            platform.source("chrome").unwrap().unavailable,
            Some(UnavailableReason::BrowserRunning)
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn profiles_without_a_cookie_store_do_not_count_as_installed() {
        let home = std::env::temp_dir().join(format!(
            "t3-gpui-browser-empty-{}",
            crate::settings_voice::uuid()
        ));
        std::fs::create_dir_all(home.join("Library/Application Support/Firefox")).unwrap();
        let applications = home.join("Applications");
        std::fs::create_dir_all(applications.join("Firefox.app")).unwrap();
        let platform =
            BrowserImportPlatform::synthetic(home.clone(), vec![applications], Platform::MacOs);
        write(
            &home.join("Library/Application Support/Firefox/profiles.ini"),
            "[Profile0]\nName=Personal\nPath=Profiles/local\n",
        );
        let names = platform.profile_names().sources;
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].profiles[0].name, "Personal");
        assert_eq!(names[0].profiles[0].directory, "0");
        write(
            &home.join(".mozilla/firefox/profiles.ini"),
            "[Profile0]\nName=Local\nPath=Profiles/local\n[Profile1]\nPath=Profiles/unnamed\n",
        );
        let linux = BrowserImportPlatform::synthetic(home.clone(), vec![], Platform::Linux);
        let linux_names = linux.profile_names().sources;
        assert_eq!(linux_names.len(), 1);
        assert_eq!(linux_names[0].profiles.len(), 1);
        assert_eq!(linux_names[0].profiles[0].name, "Local");
        assert!(
            platform
                .discover()
                .into_iter()
                .filter(ImportSource::importable)
                .collect::<Vec<_>>()
                .is_empty()
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn profile_names_use_declared_metadata_and_keep_partial_results() {
        let home = std::env::temp_dir().join(format!(
            "t3-gpui-profile-names-{}",
            crate::settings_voice::uuid()
        ));
        let mut platform = BrowserImportPlatform::synthetic(home.clone(), vec![], Platform::Linux);
        platform.directories = ProfileDirectories {
            linux_config: Some(home.join("xdg")),
            linux_chrome: Some(home.join("chrome-config")),
            roaming: Some(home.join("roaming")),
            local: Some(home.join("local")),
        };
        let missing = platform.profile_names();
        assert!(!missing.read_failed);
        assert!(missing.sources.is_empty());
        let ini = "[Profile0]\nName=日本語\nPath=Profiles/local\n[Profile1]\nPath=private\n";
        let chromium = r#"{"other":42,"profile":{"info_cache":{"Default":{"name":"Travel"},"Profile 1":{},"../escape":{"name":"bad"}}}}"#;
        for path in [
            "snap/firefox/common/.mozilla/firefox",
            ".zen",
            ".var/app/app.zen_browser.zen/zen",
            "roaming/Mozilla/Firefox",
            "roaming/zen",
        ] {
            write(&home.join(path).join("profiles.ini"), ini);
        }
        for path in [
            "xdg/net.imput.helium",
            "chrome-config/google-chrome",
            "local/imput/Helium/User Data",
        ] {
            write(&home.join(path).join("Local State"), chromium);
        }
        write(&home.join("xdg/zen/profiles.ini"), "invalid");
        write(&home.join("xdg/microsoft-edge/Local State"), "{");
        let linux = platform.profile_names();
        assert!(linux.read_failed);
        assert_eq!(
            linux
                .sources
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["chrome", "helium", "firefox", "zen"]
        );
        assert_eq!(linux.sources[3].profiles.len(), 2);
        assert_eq!(linux.sources[3].profiles[1].directory, "1");
        assert_eq!(linux.sources[3].profiles[1].name, "日本語");
        platform.platform = Platform::Windows;
        let windows = platform.profile_names();
        assert!(!windows.read_failed);
        assert_eq!(
            windows
                .sources
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["helium", "firefox", "zen"]
        );
        assert_eq!(windows.sources[0].profiles[0].name, "Travel");
        assert!(
            windows
                .sources
                .iter()
                .all(|s| s.profiles.len() == 1 && s.profiles[0].directory == "0")
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn stale_chromium_lock_does_not_block_a_disposable_source() {
        let home = std::env::temp_dir().join(format!(
            "t3-gpui-browser-lock-{}",
            crate::settings_voice::uuid()
        ));
        let chrome = home.join("Library/Application Support/Google/Chrome");
        write(&chrome.join("Default/Cookies"), "synthetic");
        let applications = home.join("Applications");
        std::fs::create_dir_all(applications.join("Google Chrome.app")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            format!("{}-999999", hostname()),
            chrome.join("SingletonLock"),
        )
        .unwrap();
        let platform =
            BrowserImportPlatform::synthetic(home.clone(), vec![applications], Platform::MacOs);
        let source = platform.source("chrome").unwrap();
        assert_eq!(source.unavailable, None);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn firefox_profiles_reject_paths_outside_the_root() {
        let root = Path::new("/synthetic/firefox");
        let profiles = parse_firefox_profiles(
            "[Profile0]\nName=Work\nIsRelative=1\nPath=Profiles/work\n\
             [Profile1]\nName=Escape\nIsRelative=1\nPath=../escape\n\
             [Install123]\nDefault=Profiles/ignored\n",
            root,
        );
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "Work");
        assert_eq!(profiles[0].directory, "Profiles/work");
    }
}
