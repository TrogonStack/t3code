//! Browser cookie import, kept independent of browser profile stores and the GPUI view layer.
//!
//! The service is the boundary between two platform adapters: one reads a browser the user
//! explicitly selected, and one writes the chosen target profile. Tests replace both adapters;
//! production never needs to exercise a real browser profile.

use std::fmt;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
    Other,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else {
            Self::Other
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserEngine {
    Chromium,
    Firefox,
    Safari,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnavailableReason {
    NotInstalled,
    NeedsKeychainApproval,
    KeychainItemMissing,
    NeedsFullDiskAccess,
    BrowserRunning,
    UnsupportedPlatform,
}

impl UnavailableReason {
    pub fn wire(self) -> &'static str {
        match self {
            Self::NotInstalled => "notInstalled",
            Self::NeedsKeychainApproval => "needsKeychainApproval",
            Self::KeychainItemMissing => "keychainItemMissing",
            Self::NeedsFullDiskAccess => "needsFullDiskAccess",
            Self::BrowserRunning => "browserRunning",
            Self::UnsupportedPlatform => "unsupportedPlatform",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::NotInstalled => "Not installed on this machine.",
            Self::NeedsKeychainApproval => "Needs Keychain access to read its cookies.",
            Self::KeychainItemMissing => {
                "No encryption key in your Keychain. Sign in to that browser once, then retry."
            }
            Self::NeedsFullDiskAccess => {
                "Give T3 Code Full Disk Access in System Settings → Privacy & Security, then retry."
            }
            Self::BrowserRunning => "Quit the browser first so its cookie database can be read.",
            Self::UnsupportedPlatform => {
                "Importing from this browser isn't possible on this platform."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureReason {
    Unavailable(UnavailableReason),
    KeychainUnavailable,
    UnknownSource,
    UnknownSourceProfile,
    SessionUnavailable,
    ProfileNotSaved,
    ProfileLimitReached,
    ReadFailed,
}

impl FailureReason {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Unavailable(reason) => reason.wire(),
            Self::KeychainUnavailable => "keychainUnavailable",
            Self::UnknownSource => "unknownSource",
            Self::UnknownSourceProfile => "unknownSourceProfile",
            Self::SessionUnavailable => "sessionUnavailable",
            Self::ProfileNotSaved => "profileNotSaved",
            Self::ProfileLimitReached => "profileLimitReached",
            Self::ReadFailed => "readFailed",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Unavailable(reason) => reason.message(),
            Self::KeychainUnavailable => {
                "The system keyring could not be accessed. Make sure your desktop keyring is running and unlocked, then retry."
            }
            Self::UnknownSource => "That browser is no longer available to import from.",
            Self::UnknownSourceProfile => "That browser profile no longer exists.",
            Self::SessionUnavailable => "The target profile could not be opened.",
            Self::ProfileNotSaved => {
                "The cookies were imported, but the new profile couldn't be saved. Try again."
            }
            Self::ProfileLimitReached => {
                "You've reached the profile limit. Delete a profile or import into an existing one."
            }
            Self::ReadFailed => "The browser's cookie database could not be read.",
        }
    }

    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::Unavailable(
                UnavailableReason::NeedsKeychainApproval | UnavailableReason::KeychainItemMissing
            ) | Self::KeychainUnavailable
                | Self::ReadFailed
                | Self::SessionUnavailable
                | Self::ProfileNotSaved
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceProfile {
    pub directory: String,
    pub name: String,
    pub cookie_count: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSource {
    pub id: String,
    pub name: String,
    pub profiles: Vec<SourceProfile>,
    pub unavailable: Option<UnavailableReason>,
}

impl ImportSource {
    pub fn importable(&self) -> bool {
        !matches!(
            self.unavailable,
            Some(UnavailableReason::NotInstalled | UnavailableReason::UnsupportedPlatform)
        )
    }
}

/// A cookie value is a credential. Keep it out of logs and debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct CookieValue(String);

impl CookieValue {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for CookieValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("CookieValue(<redacted>)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedCookie {
    pub url: String,
    pub name: String,
    pub value: CookieValue,
    pub domain: Option<String>,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub expiration_unix_seconds: Option<i64>,
    pub same_site: SameSite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite {
    Unspecified,
    NoRestriction,
    Lax,
    Strict,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CookieBatch {
    pub cookies: Vec<ImportedCookie>,
    pub skipped: u32,
    pub skipped_domains: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportStage {
    CheckingPolicy,
    CheckingSource,
    ReadingCookies,
    WritingTarget,
}

pub trait Progress: Send + Sync {
    fn stage(&self, stage: ImportStage);
}

impl<F> Progress for F
where
    F: Fn(ImportStage) + Send + Sync,
{
    fn stage(&self, stage: ImportStage) {
        self(stage);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPolicy {
    pub denial: Option<String>,
    pub readable: bool,
}

impl ImportPolicy {
    pub fn allowed() -> Self {
        Self {
            denial: None,
            readable: true,
        }
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self {
            denial: Some(message.into()),
            readable: true,
        }
    }

    pub fn unreadable() -> Self {
        Self {
            denial: None,
            readable: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRequest {
    pub source_id: String,
    pub source_profile_directory: String,
    pub target: ImportTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportTarget {
    New { profile_id: String, name: String },
    Existing { profile_id: String, name: String },
}

impl ImportTarget {
    pub fn profile_id(&self) -> &str {
        match self {
            Self::New { profile_id, .. } | Self::Existing { profile_id, .. } => profile_id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::New { name, .. } | Self::Existing { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportResult {
    pub imported: u32,
    pub skipped: u32,
    pub skipped_domains: Vec<String>,
    pub target_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportError {
    pub reason: FailureReason,
    /// Managed-policy refusal copy, when policy is the reason.
    pub message: Option<String>,
}

impl ImportError {
    pub fn new(reason: FailureReason) -> Self {
        Self {
            reason,
            message: None,
        }
    }

    pub fn policy(message: impl Into<String>) -> Self {
        Self {
            reason: FailureReason::ReadFailed,
            message: Some(message.into()),
        }
    }

    pub fn message_text(&self) -> String {
        self.message
            .clone()
            .unwrap_or_else(|| self.reason.message().to_owned())
    }
}

pub type ImportOutcome = Result<ImportResult, ImportError>;

#[derive(Clone, Debug, Default)]
pub struct ProfileDiscovery {
    pub sources: Vec<ImportSource>,
    pub read_failed: bool,
}

pub trait CookieSource: Send + Sync {
    fn discover(&self) -> Vec<ImportSource>;
    fn profile_names(&self) -> ProfileDiscovery {
        ProfileDiscovery::default()
    }
    fn source(&self, id: &str) -> Option<ImportSource>;
    fn read_cookies(
        &self,
        source_id: &str,
        profile_directory: &str,
    ) -> Result<CookieBatch, FailureReason>;
    fn full_disk_access_granted(&self) -> bool {
        false
    }
    fn full_disk_access_settings_url(&self) -> Option<&'static str> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetCapability {
    Available,
    Unavailable,
}

pub trait CookieTarget: Send + Sync {
    fn capability(&self) -> TargetCapability;
    fn unavailable_message(&self) -> &'static str {
        "The target browser profile could not be opened."
    }
    fn write(
        &self,
        target: &ImportTarget,
        cookies: &[ImportedCookie],
    ) -> Result<(u32, u32, Vec<String>), FailureReason>;
}

/// The production target used until GPUI has a native browser profile store.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnavailableCookieTarget;

impl CookieTarget for UnavailableCookieTarget {
    fn capability(&self) -> TargetCapability {
        TargetCapability::Unavailable
    }

    fn unavailable_message(&self) -> &'static str {
        "Cookie import needs a native browser profile. This GPUI build cannot open one yet."
    }

    fn write(
        &self,
        _target: &ImportTarget,
        _cookies: &[ImportedCookie],
    ) -> Result<(u32, u32, Vec<String>), FailureReason> {
        Err(FailureReason::SessionUnavailable)
    }
}

pub struct ImportCoordinator {
    source: Arc<dyn CookieSource>,
    target: Arc<dyn CookieTarget>,
}

impl ImportCoordinator {
    pub fn new(source: Arc<dyn CookieSource>, target: Arc<dyn CookieTarget>) -> Self {
        Self { source, target }
    }

    /// Runs every check before touching cookie values. Policy, source, and destination checks
    /// all happen before the source adapter is asked for cookies.
    pub fn import(
        &self,
        request: &ImportRequest,
        policy: &ImportPolicy,
        progress: &dyn Progress,
    ) -> ImportOutcome {
        progress.stage(ImportStage::CheckingPolicy);
        if !policy.readable {
            return Err(ImportError::policy(
                "The managed policy could not be read, so importing browser cookies is not allowed.",
            ));
        }
        if let Some(denial) = &policy.denial {
            return Err(ImportError::policy(denial));
        }
        progress.stage(ImportStage::CheckingSource);
        let source = self
            .source
            .source(&request.source_id)
            .ok_or(ImportError::new(FailureReason::UnknownSource))?;
        if let Some(reason) = source.unavailable {
            return Err(ImportError::new(FailureReason::Unavailable(reason)));
        }
        if !source
            .profiles
            .iter()
            .any(|profile| profile.directory == request.source_profile_directory)
        {
            return Err(ImportError::new(FailureReason::UnknownSourceProfile));
        }
        if self.target.capability() != TargetCapability::Available {
            return Err(ImportError {
                reason: FailureReason::SessionUnavailable,
                message: Some(self.target.unavailable_message().to_owned()),
            });
        }

        progress.stage(ImportStage::ReadingCookies);
        let batch = self
            .source
            .read_cookies(&request.source_id, &request.source_profile_directory)
            .map_err(ImportError::new)?;

        progress.stage(ImportStage::WritingTarget);
        let (imported, skipped, skipped_domains) = self
            .target
            .write(&request.target, &batch.cookies)
            .map_err(ImportError::new)?;
        Ok(ImportResult {
            imported,
            skipped: batch.skipped.saturating_add(skipped),
            skipped_domains: merge_domains(batch.skipped_domains, skipped_domains),
            target_name: request.target.name().to_owned(),
        })
    }
}

fn merge_domains(mut left: Vec<String>, right: Vec<String>) -> Vec<String> {
    for domain in right {
        if !left.contains(&domain) {
            left.push(domain);
        }
    }
    left.truncate(20);
    left
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FullDiskResume {
    Configure,
    Import,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    Browser,
    FullDiskAccess,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WizardStep {
    ProfileName {
        selected: std::collections::BTreeSet<usize>,
    },
    Quit,
    FullDiskAccess {
        resume: FullDiskResume,
        checked: bool,
    },
    Configure,
    Checking {
        check: Check,
    },
    Importing,
    Done {
        imported: u32,
        skipped: u32,
        skipped_domains: Vec<String>,
        target_name: String,
    },
    Blocked {
        reason: FailureReason,
        message: Option<String>,
    },
}

impl WizardStep {
    pub fn can_close(&self) -> bool {
        !matches!(self, Self::Importing)
    }
}

pub fn initial_step(source: &ImportSource) -> WizardStep {
    match source.unavailable {
        Some(UnavailableReason::BrowserRunning) => WizardStep::Quit,
        Some(UnavailableReason::NeedsFullDiskAccess) => WizardStep::FullDiskAccess {
            resume: FullDiskResume::Configure,
            checked: false,
        },
        Some(reason) => WizardStep::Blocked {
            reason: FailureReason::Unavailable(reason),
            message: None,
        },
        None if source.profiles.is_empty() => WizardStep::Blocked {
            reason: FailureReason::UnknownSourceProfile,
            message: None,
        },
        None => WizardStep::Configure,
    }
}

pub fn outcome_step(outcome: ImportOutcome) -> WizardStep {
    match outcome {
        Ok(result) => WizardStep::Done {
            imported: result.imported,
            skipped: result.skipped,
            skipped_domains: result.skipped_domains,
            target_name: result.target_name,
        },
        Err(error) => match error.reason {
            FailureReason::Unavailable(UnavailableReason::BrowserRunning) => WizardStep::Quit,
            FailureReason::Unavailable(UnavailableReason::NeedsFullDiskAccess) => {
                WizardStep::FullDiskAccess {
                    resume: FullDiskResume::Import,
                    checked: true,
                }
            }
            _ => WizardStep::Blocked {
                reason: error.reason,
                message: error.message,
            },
        },
    }
}

pub fn refreshed_source_step(source: Option<&ImportSource>) -> WizardStep {
    source.map_or(
        WizardStep::Blocked {
            reason: FailureReason::UnknownSource,
            message: None,
        },
        initial_step,
    )
}

pub fn full_disk_access_recheck_step(source: Option<&ImportSource>) -> WizardStep {
    match refreshed_source_step(source) {
        WizardStep::FullDiskAccess { resume, .. } => WizardStep::FullDiskAccess {
            resume,
            checked: true,
        },
        step => step,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetSelection {
    New,
    Existing { profile_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetProfile {
    pub id: String,
    pub name: String,
}

pub fn initial_target_selection(
    can_create_profile: bool,
    profiles: &[TargetProfile],
) -> TargetSelection {
    if can_create_profile {
        return TargetSelection::New;
    }
    profiles
        .first()
        .map_or(TargetSelection::New, |profile| TargetSelection::Existing {
            profile_id: profile.id.clone(),
        })
}

pub fn resolve_target(
    selection: &TargetSelection,
    new_profile_id: &str,
    new_profile_name: &str,
    profiles: &[TargetProfile],
) -> Option<ImportTarget> {
    match selection {
        TargetSelection::New => Some(ImportTarget::New {
            profile_id: new_profile_id.to_owned(),
            name: new_profile_name.to_owned(),
        }),
        TargetSelection::Existing { profile_id } => profiles
            .iter()
            .find(|profile| &profile.id == profile_id)
            .map(|profile| ImportTarget::Existing {
                profile_id: profile.id.clone(),
                name: profile.name.clone(),
            }),
    }
}

pub fn refreshed_source_profile_directory(current: &str, source: &ImportSource) -> String {
    if source
        .profiles
        .iter()
        .any(|profile| profile.directory == current)
    {
        current.to_owned()
    } else {
        source
            .profiles
            .first()
            .map_or_else(String::new, |profile| profile.directory.clone())
    }
}

#[derive(Clone, Debug)]
pub struct ImportWizard {
    pub source: ImportSource,
    pub step: WizardStep,
    pub source_profile_directory: String,
    pub target: TargetSelection,
    pub target_profiles: Vec<TargetProfile>,
    pub can_create_profile: bool,
    pub new_profile_id: String,
    pub new_profile_name: String,
    pub target_error: Option<String>,
    pub progress: Option<ImportStage>,
    pub full_disk_access: Option<bool>,
    pub opening_settings: bool,
    pub permission_error: Option<String>,
}

impl ImportWizard {
    pub fn new(
        source: ImportSource,
        target_profiles: Vec<TargetProfile>,
        can_create_profile: bool,
        new_profile_id: String,
    ) -> Self {
        let step = initial_step(&source);
        let source_profile_directory = source
            .profiles
            .first()
            .map_or_else(String::new, |profile| profile.directory.clone());
        let target = initial_target_selection(can_create_profile, &target_profiles);
        let new_profile_name = source.name.clone();
        Self {
            source,
            step,
            source_profile_directory,
            target,
            target_profiles,
            can_create_profile,
            new_profile_id,
            new_profile_name,
            target_error: None,
            progress: None,
            full_disk_access: None,
            opening_settings: false,
            permission_error: None,
        }
    }

    pub fn target_missing(&self) -> bool {
        matches!(&self.target, TargetSelection::Existing { profile_id } if !self
            .target_profiles
            .iter()
            .any(|profile| &profile.id == profile_id))
    }

    pub fn target_uncreatable(&self) -> bool {
        matches!(self.target, TargetSelection::New) && !self.can_create_profile
    }

    pub fn can_import(&self) -> bool {
        !self.source_profile_directory.is_empty()
            && !self.target_missing()
            && !self.target_uncreatable()
    }

    pub fn begin_import(&mut self) -> Option<ImportRequest> {
        if !self.can_import() {
            self.target_error = Some(if self.target_missing() {
                "That profile is no longer available. Choose where to import these cookies."
                    .to_owned()
            } else {
                "You've reached the profile limit. Choose an existing profile to import into."
                    .to_owned()
            });
            self.step = WizardStep::Configure;
            return None;
        }
        let target = resolve_target(
            &self.target,
            &self.new_profile_id,
            &self.new_profile_name,
            &self.target_profiles,
        )?;
        self.target_error = None;
        self.progress = Some(ImportStage::CheckingPolicy);
        self.step = WizardStep::Importing;
        Some(ImportRequest {
            source_id: self.source.id.clone(),
            source_profile_directory: self.source_profile_directory.clone(),
            target,
        })
    }

    pub fn set_source(&mut self, source: ImportSource) {
        self.source_profile_directory =
            refreshed_source_profile_directory(&self.source_profile_directory, &source);
        self.source = source;
    }

    pub fn recheck(&mut self, check: Check) {
        self.step = WizardStep::Checking { check };
    }

    pub fn begin_full_disk_access_check(&mut self) {
        self.full_disk_access = None;
        self.permission_error = None;
    }

    pub fn finish_full_disk_access_check(&mut self, granted: bool) {
        self.full_disk_access = Some(granted);
    }

    pub fn apply_recheck(&mut self, source: Option<ImportSource>, full_disk_access: bool) {
        if let Some(source) = source {
            self.set_source(source);
            self.step = if full_disk_access {
                full_disk_access_recheck_step(Some(&self.source))
            } else {
                refreshed_source_step(Some(&self.source))
            };
        } else {
            self.step = refreshed_source_step(None);
        }
    }

    pub fn finish(&mut self, outcome: ImportOutcome) {
        self.progress = None;
        self.step = outcome_step(outcome);
    }

    pub fn select_target(&mut self, target: TargetSelection) {
        self.target = target;
        self.target_error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn profile(directory: &str) -> SourceProfile {
        SourceProfile {
            directory: directory.into(),
            name: directory.into(),
            cookie_count: Some(2),
        }
    }

    fn source(unavailable: Option<UnavailableReason>) -> ImportSource {
        ImportSource {
            id: "chrome".into(),
            name: "Chrome".into(),
            profiles: vec![profile("Default")],
            unavailable,
        }
    }

    fn cookie(name: &str, value: &str) -> ImportedCookie {
        ImportedCookie {
            url: "https://example.test/".into(),
            name: name.into(),
            value: CookieValue::new(value),
            domain: None,
            path: "/".into(),
            secure: true,
            http_only: true,
            expiration_unix_seconds: None,
            same_site: SameSite::Lax,
        }
    }

    #[derive(Default)]
    struct FakeSource {
        reads: Mutex<Vec<String>>,
    }

    impl CookieSource for FakeSource {
        fn discover(&self) -> Vec<ImportSource> {
            vec![source(None)]
        }

        fn source(&self, id: &str) -> Option<ImportSource> {
            (id == "chrome").then(|| source(None))
        }

        fn read_cookies(
            &self,
            _source_id: &str,
            profile_directory: &str,
        ) -> Result<CookieBatch, FailureReason> {
            self.reads.lock().unwrap().push(profile_directory.into());
            Ok(CookieBatch {
                cookies: vec![cookie("session", "secret-one")],
                skipped: 1,
                skipped_domains: vec!["skip.invalid".into()],
            })
        }
    }

    #[derive(Default)]
    struct FakeTarget {
        writes: Mutex<Vec<String>>,
    }

    impl CookieTarget for FakeTarget {
        fn capability(&self) -> TargetCapability {
            TargetCapability::Available
        }

        fn write(
            &self,
            _target: &ImportTarget,
            cookies: &[ImportedCookie],
        ) -> Result<(u32, u32, Vec<String>), FailureReason> {
            self.writes.lock().unwrap().extend(
                cookies
                    .iter()
                    .map(|cookie| cookie.value.expose().to_owned()),
            );
            Ok((cookies.len() as u32, 0, Vec::new()))
        }
    }

    fn request() -> ImportRequest {
        ImportRequest {
            source_id: "chrome".into(),
            source_profile_directory: "Default".into(),
            target: ImportTarget::Existing {
                profile_id: "profile-1".into(),
                name: "Work".into(),
            },
        }
    }

    #[test]
    fn import_checks_policy_and_target_before_reading_source_cookies() {
        let source = Arc::new(FakeSource::default());
        let target = Arc::new(UnavailableCookieTarget);
        let coordinator = ImportCoordinator::new(source.clone(), target);
        let error = coordinator
            .import(&request(), &ImportPolicy::denied("No imports."), &|_| {})
            .unwrap_err();
        assert_eq!(error.message.as_deref(), Some("No imports."));
        assert!(source.reads.lock().unwrap().is_empty());

        let error = coordinator
            .import(&request(), &ImportPolicy::allowed(), &|_| {})
            .unwrap_err();
        assert_eq!(error.reason, FailureReason::SessionUnavailable);
        assert!(source.reads.lock().unwrap().is_empty());
    }

    #[test]
    fn import_reports_real_stages_and_results_on_disposable_values() {
        let source = Arc::new(FakeSource::default());
        let target = Arc::new(FakeTarget::default());
        let coordinator = ImportCoordinator::new(source.clone(), target.clone());
        let stages = Mutex::new(Vec::new());
        let result = coordinator
            .import(&request(), &ImportPolicy::allowed(), &|stage| {
                stages.lock().unwrap().push(stage)
            })
            .unwrap();
        assert_eq!(result.target_name, "Work");
        assert_eq!((result.imported, result.skipped), (1, 1));
        assert_eq!(result.skipped_domains, ["skip.invalid"]);
        assert_eq!(
            *stages.lock().unwrap(),
            [
                ImportStage::CheckingPolicy,
                ImportStage::CheckingSource,
                ImportStage::ReadingCookies,
                ImportStage::WritingTarget,
            ]
        );
        assert_eq!(*source.reads.lock().unwrap(), ["Default"]);
        assert_eq!(*target.writes.lock().unwrap(), ["secret-one"]);
    }

    #[test]
    fn wizard_matches_browser_and_permission_refresh_stages() {
        let running = source(Some(UnavailableReason::BrowserRunning));
        assert_eq!(initial_step(&running), WizardStep::Quit);
        assert_eq!(
            refreshed_source_step(Some(&source(Some(UnavailableReason::NeedsFullDiskAccess)))),
            WizardStep::FullDiskAccess {
                resume: FullDiskResume::Configure,
                checked: false,
            }
        );
        assert_eq!(
            full_disk_access_recheck_step(Some(&source(Some(
                UnavailableReason::NeedsFullDiskAccess
            )))),
            WizardStep::FullDiskAccess {
                resume: FullDiskResume::Configure,
                checked: true,
            }
        );
        assert_eq!(
            outcome_step(Err(ImportError::new(FailureReason::Unavailable(
                UnavailableReason::NeedsFullDiskAccess
            )))),
            WizardStep::FullDiskAccess {
                resume: FullDiskResume::Import,
                checked: true,
            }
        );
        assert!(!WizardStep::Importing.can_close());
        assert!(WizardStep::Configure.can_close());
    }

    #[test]
    fn targets_keep_new_profiles_until_the_import_succeeds() {
        let profiles = vec![TargetProfile {
            id: "profile-1".into(),
            name: "Work".into(),
        }];
        assert_eq!(
            initial_target_selection(false, &profiles),
            TargetSelection::Existing {
                profile_id: "profile-1".into()
            }
        );
        assert_eq!(
            resolve_target(&TargetSelection::New, "profile-new", "Chrome", &profiles),
            Some(ImportTarget::New {
                profile_id: "profile-new".into(),
                name: "Chrome".into(),
            })
        );
        assert_eq!(
            resolve_target(
                &TargetSelection::Existing {
                    profile_id: "missing".into()
                },
                "profile-new",
                "Chrome",
                &profiles,
            ),
            None
        );
    }

    #[test]
    fn wizard_tracks_checks_progress_and_target_availability() {
        let mut wizard = ImportWizard::new(
            source(None),
            vec![TargetProfile {
                id: "profile-1".into(),
                name: "Work".into(),
            }],
            true,
            "profile-new".into(),
        );
        assert_eq!(wizard.step, WizardStep::Configure);
        assert!(wizard.can_import());
        wizard.recheck(Check::Browser);
        assert_eq!(
            wizard.step,
            WizardStep::Checking {
                check: Check::Browser
            }
        );
        wizard.apply_recheck(Some(source(None)), false);
        assert_eq!(wizard.step, WizardStep::Configure);
        let request = wizard.begin_import().unwrap();
        assert_eq!(request.target.profile_id(), "profile-new");
        assert_eq!(wizard.progress, Some(ImportStage::CheckingPolicy));
        wizard.finish(Ok(ImportResult {
            imported: 2,
            skipped: 0,
            skipped_domains: Vec::new(),
            target_name: "Chrome".into(),
        }));
        assert_eq!(
            wizard.step,
            WizardStep::Done {
                imported: 2,
                skipped: 0,
                skipped_domains: Vec::new(),
                target_name: "Chrome".into(),
            }
        );
    }
}
