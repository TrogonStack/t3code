//! The Browser tab (`BrowserSettingsPanel`, IntegrationsSettings.tsx). Agent browser access is a
//! server setting that resolves per scope; every other key is a device setting persisted in
//! `client-settings.json` (`settings_browser::BrowserSettings`), which a project scope cannot
//! override, so a write there is refused with the web's "Setting not saved" message. The web
//! shows that and the clear results as toasts; the toast host is not reachable from a panel, so
//! they appear in a notice at the top of the tab, as on the Devices tab.

mod profile_labels;

use super::super::components::{disclosure, row, row_with_preview, row_with_status};
use super::super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::super::devices_panel::widgets::{
    Variant, button, icon_button, menu_item, note, problem,
};
use super::super::scope_inheritance::{PopTrigger, popup_shell};
use super::super::wizard::{wizard_footer, wizard_panel, wizard_popup_with_close};
use super::*;
use crate::browser_import::{
    Check, CookieSource, CookieTarget, FailureReason, FullDiskResume, ImportCoordinator,
    ImportPolicy, ImportRequest, ImportStage, ImportTarget, ImportWizard, ProfileDiscovery,
    TargetProfile, TargetSelection, WizardStep,
};
use crate::browser_import_platform::BrowserImportPlatform;
use crate::settings_browser::{self as web, BrowserSettings, Profile};
use gpui::ElementId;
use std::sync::Arc;

const RESET: &str = "Reset to default";
const REFUSED: &str = "This setting is environment-wide and cannot be overridden by a project.";
const NO_ENVIRONMENT: &str = "Connect to an environment to clear profile data";

/// A rename field of a profile the user made.
struct Name {
    id: String,
    input: Entity<InputState>,
    _subscription: Subscription,
}

fn format_skipped_domains(domains: &[String]) -> String {
    match domains {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, three] => format!("{one}, {two}, and {three}"),
        [one, two, three, rest @ ..] => {
            format!("{one}, {two}, {three}, and {} more", rest.len())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser_import::{
        CookieBatch, CookieTarget, CookieValue, ImportSource, ImportedCookie, SameSite,
        SourceProfile, TargetCapability, UnavailableReason,
    };
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::settings_labs::{Environment, ScopeData};
    use gpui::Entity;
    use std::sync::Mutex;

    struct Harness {
        panel: Entity<ScopedPanel>,
    }

    impl Render for Harness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div()
                .size_full()
                .child(self.panel.clone())
                .children(overlay)
        }
    }

    struct FakeSource {
        source: ImportSource,
        reads: Arc<Mutex<Vec<String>>>,
    }

    impl CookieSource for FakeSource {
        fn profile_names(&self) -> ProfileDiscovery {
            ProfileDiscovery {
                sources: vec![self.source.clone()],
                read_failed: false,
            }
        }

        fn discover(&self) -> Vec<ImportSource> {
            vec![self.source.clone()]
        }

        fn source(&self, id: &str) -> Option<ImportSource> {
            (id == self.source.id).then(|| self.source.clone())
        }

        fn read_cookies(
            &self,
            _source_id: &str,
            profile_directory: &str,
        ) -> Result<CookieBatch, FailureReason> {
            self.reads
                .lock()
                .unwrap()
                .push(profile_directory.to_owned());
            Ok(CookieBatch {
                cookies: vec![ImportedCookie {
                    url: "https://example.test/".into(),
                    name: "session".into(),
                    value: CookieValue::new("disposable-secret"),
                    domain: None,
                    path: "/".into(),
                    secure: true,
                    http_only: true,
                    expiration_unix_seconds: None,
                    same_site: SameSite::Lax,
                }],
                skipped: 0,
                skipped_domains: Vec::new(),
            })
        }
    }

    #[derive(Default)]
    struct FakeTarget {
        writes: Arc<Mutex<Vec<String>>>,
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

    fn source() -> ImportSource {
        ImportSource {
            id: "chrome".into(),
            name: "Chrome".into(),
            profiles: vec![SourceProfile {
                directory: "Default".into(),
                name: "Personal".into(),
                cookie_count: Some(1),
            }],
            unavailable: None,
        }
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn open_panel(
        cx: &mut gpui::TestAppContext,
        source: Arc<dyn CookieSource>,
        target: Arc<dyn CookieTarget>,
    ) -> (Entity<Harness>, gpui::VisualTestContext) {
        cx.update(gpui_component::init);
        let (actions, _calls) = async_channel::unbounded();
        let (harness, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = crate::ui::settings::scope_pickers::ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![Environment {
                            id: "primary".into(),
                            label: "Primary".into(),
                            address: String::new(),
                            display_url: String::new(),
                            machine: crate::projects::MachineKind::Desktop,
                            connected: true,
                            writable: true,
                            permission: PermissionState::granted(
                                ScopeRequirement::OrchestrationRead,
                            ),
                        }],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            let panel = cx.new(|cx| {
                let mut panel =
                    ScopedPanel::new(Page::Browser, 0, actions.clone(), scope, window, cx);
                panel.set_browser_import_adapters_for_test(source, target, ImportPolicy::allowed());
                panel
            });
            Harness { panel }
        });
        draw(&mut cx);
        (harness, cx)
    }

    fn panel(harness: &Entity<Harness>, cx: &mut gpui::VisualTestContext) -> Entity<ScopedPanel> {
        cx.update(|_, cx| harness.read(cx).panel.clone())
    }

    #[gpui::test]
    fn add_profile_detects_disposable_browsers_and_opens_the_wizard(cx: &mut gpui::TestAppContext) {
        let (harness, ref mut cx) = open_panel(
            cx,
            Arc::new(FakeSource {
                source: source(),
                reads: Arc::new(Mutex::new(Vec::new())),
            }),
            Arc::new(FakeTarget::default()),
        );
        click(cx, "settings-browser-add-profile");
        assert!(cx.debug_bounds("settings-browser-import-0").is_some());
        click(cx, "settings-browser-import-0");
        assert!(cx.debug_bounds("cookie-import-wizard").is_some());
        let panel = panel(&harness, cx);
        let wizard = cx.update(|_, cx| panel.read(cx).browser.wizard.clone().unwrap());
        assert_eq!(wizard.step, WizardStep::Configure);
        assert_eq!(wizard.source_profile_directory, "Default");
    }

    #[gpui::test]
    fn a_profile_name_can_be_copied_without_access_to_browser_sessions(
        cx: &mut gpui::TestAppContext,
    ) {
        let reads = Arc::new(Mutex::new(Vec::new()));
        let mut browser = source();
        browser.unavailable = Some(UnavailableReason::BrowserRunning);
        browser.profiles.push(SourceProfile {
            directory: "Profile 2".into(),
            name: "Work".into(),
            cookie_count: None,
        });
        let (harness, ref mut cx) = open_panel(
            cx,
            Arc::new(FakeSource {
                source: browser,
                reads: reads.clone(),
            }),
            Arc::new(crate::browser_import::UnavailableCookieTarget),
        );
        let panel = panel(&harness, cx);
        click(cx, "settings-browser-add-profile");
        click(cx, "settings-browser-import-0");
        click(cx, "profile-name-source-1");
        assert!(cx.update(|_, cx| panel.read(cx).browser.settings.profiles.is_empty()));
        let path =
            std::env::temp_dir().join(format!("gpui-profile-{}.json", getrandom::u64().unwrap()));
        std::fs::write(&path, "{").unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.browser.settings_path = Some(path.clone())
            })
        });
        click(cx, "create-empty-profile");
        cx.update(|_, cx| {
            let browser = &panel.read(cx).browser;
            assert!(browser.settings.profiles.is_empty());
            assert_eq!(
                browser.wizard.as_ref().unwrap().step,
                WizardStep::ProfileName {
                    selected: [1].into()
                }
            );
            assert!(browser.notice.as_ref().unwrap().error);
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
        std::fs::write(&path, r#"{"settings":{"language":"pl"}}"#).unwrap();
        click(cx, "create-empty-profile");
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&saved).unwrap()["settings"]["language"],
            "pl"
        );
        assert_eq!(
            BrowserSettings::parse(&saved).unwrap().profiles[0].name,
            "Work"
        );
        cx.update(|_, cx| {
            let browser = &panel.read(cx).browser;
            assert!(browser.wizard.is_none());
            assert!(browser.notice.is_none());
            assert_eq!(browser.settings.profiles.len(), 1);
            assert_eq!(browser.settings.profiles[0].name, "Work");
            assert_ne!(browser.settings.profiles[0].id, "Profile 2");
        });
        assert!(reads.lock().unwrap().is_empty());
    }

    #[gpui::test]
    fn profile_name_rescan_and_batch_confirmation_respect_capacity_and_policy(
        cx: &mut gpui::TestAppContext,
    ) {
        let home =
            std::env::temp_dir().join(format!("gpui-profiles-{}", crate::settings_voice::uuid()));
        let metadata = home.join(".zen/profiles.ini");
        std::fs::create_dir_all(metadata.parent().unwrap()).unwrap();
        let (harness, ref mut cx) = open_panel(
            cx,
            Arc::new(BrowserImportPlatform::synthetic(
                home.clone(),
                vec![],
                crate::browser_import::Platform::Linux,
            )),
            Arc::new(crate::browser_import::UnavailableCookieTarget),
        );
        let panel = panel(&harness, cx);
        click(cx, "settings-browser-add-profile");
        assert!(cx.debug_bounds("settings-browser-no-sources").is_some());
        std::fs::write(&metadata, "invalid").unwrap();
        click(cx, "settings-browser-rescan");
        assert!(cx.debug_bounds("settings-browser-read-failed").is_some());
        std::fs::write(&metadata,
            "[Profile0]\nName=Work\nPath=first\n[Profile1]\nName=Work\nPath=second\n[Profile2]\nName=Skip\nPath=third\n",
        ).unwrap();
        click(cx, "settings-browser-rescan");
        click(cx, "settings-browser-import-0");
        click(cx, "profile-name-source-1");
        click(cx, "profile-name-source-0");
        click(cx, "profile-name-source-2");
        click(cx, "profile-name-source-2");
        let path = home.join("settings.json");
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.browser.settings_path = Some(path.clone());
                for _ in 1..web::PROFILE_MAX_COUNT {
                    panel.browser.settings.add_profile("Work").unwrap();
                }
            })
        });
        click(cx, "create-empty-profile");
        assert!(!path.exists());
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                assert_eq!(panel.browser.settings.remaining_profile_slots(), 1);
                panel.browser.settings = BrowserSettings::default();
                panel.browser.import_policy.denial = Some("Blocked".into());
            })
        });
        click(cx, "create-empty-profile");
        assert!(!path.exists());
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.browser.import_policy = ImportPolicy::allowed();
            })
        });
        click(cx, "create-empty-profile");
        let saved = BrowserSettings::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.profiles.len(), 2);
        assert_eq!(saved.profiles[0].name, "Work");
        assert_eq!(saved.profiles[1].name, "Work 2");
        assert_ne!(saved.profiles[0].id, saved.profiles[1].id);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn browser_controls_follow_the_selected_locale_and_preserve_brand_names() {
        let _language = crate::localization::test_locale("pl");
        assert_eq!(profile_labels::labels().create, "Utwórz puste profile");
        assert_eq!(
            ScopedPanel::browser_labels(Pick::LinkTarget),
            ["Twoja domyślna przeglądarka", "T3 Code"]
        );
        let engines = ScopedPanel::browser_labels(Pick::SearchEngine);
        assert_eq!(engines[0], "DuckDuckGo");
        assert_eq!(engines.last().unwrap(), "Niestandardowy");
        let _language = crate::localization::test_locale("ja");
        assert_eq!(
            profile_labels::labels().empty,
            "プロファイル名が見つかりません"
        );
        assert_eq!(
            &ScopedPanel::browser_labels(Pick::Viewport)[..2],
            ["パネルに合わせる", "レスポンシブ"]
        );
        assert_eq!(
            ScopedPanel::browser_labels(Pick::Appearance),
            ["システム", "ライト", "ダーク"]
        );
    }

    #[gpui::test]
    fn add_profile_shows_detection_and_managed_policy_states(cx: &mut gpui::TestAppContext) {
        let (harness, ref mut cx) = open_panel(
            cx,
            Arc::new(FakeSource {
                source: source(),
                reads: Arc::new(Mutex::new(Vec::new())),
            }),
            Arc::new(FakeTarget::default()),
        );
        let panel = panel(&harness, cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.browser.sources = None;
                panel.browser.detecting_sources = true;
            })
        });
        click(cx, "settings-browser-add-profile");
        assert!(cx.debug_bounds("settings-browser-detecting").is_some());
    }

    #[gpui::test]
    fn wizard_imports_disposable_cookies_through_both_platform_boundaries(
        cx: &mut gpui::TestAppContext,
    ) {
        let reads = Arc::new(Mutex::new(Vec::new()));
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (harness, ref mut cx) = open_panel(
            cx,
            Arc::new(FakeSource {
                source: source(),
                reads: reads.clone(),
            }),
            Arc::new(FakeTarget {
                writes: writes.clone(),
            }),
        );
        let panel = panel(&harness, cx);
        let new_profile_id = cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_import_wizard(source(), cx);
                panel
                    .browser
                    .wizard
                    .as_ref()
                    .unwrap()
                    .new_profile_id
                    .clone()
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("cookie-import-start").is_some());
        click(cx, "cookie-import-start");
        let (step, profile) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.browser.wizard.as_ref().unwrap().step.clone(),
                panel
                    .browser
                    .settings
                    .profiles
                    .iter()
                    .find(|profile| profile.id == new_profile_id)
                    .cloned(),
            )
        });
        assert_eq!(
            step,
            WizardStep::Done {
                imported: 1,
                skipped: 0,
                skipped_domains: Vec::new(),
                target_name: "Chrome".into(),
            }
        );
        assert_eq!(profile.unwrap().name, "Chrome");
        assert_eq!(*reads.lock().unwrap(), ["Default"]);
        assert_eq!(*writes.lock().unwrap(), ["disposable-secret"]);
    }

    #[gpui::test]
    fn managed_policy_denial_is_exposed_to_the_import_menu(cx: &mut gpui::TestAppContext) {
        let (harness, ref mut _cx) = open_panel(
            cx,
            Arc::new(FakeSource {
                source: source(),
                reads: Arc::new(Mutex::new(Vec::new())),
            }),
            Arc::new(FakeTarget::default()),
        );
        let panel = panel(&harness, _cx);
        let policy: crate::providers::ManagedPolicy = serde_json::from_value(json!({
            "organization": "Example Org",
            "limits": {"browserCookieImport": false}
        }))
        .unwrap();
        _cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.set_browser_managed_policy(Some(&policy))
            })
        });
        click(_cx, "settings-browser-add-profile");
        assert!(_cx.debug_bounds("settings-browser-import-policy").is_some());
        assert!(_cx.debug_bounds("settings-browser-import-0").is_none());
        let denial = _cx.update(|_, cx| panel.read(cx).browser.import_policy.denial.clone());
        assert_eq!(
            denial.as_deref(),
            Some("Example Org's policy does not allow importing browser cookies.")
        );
    }

    #[test]
    fn unavailable_sources_keep_their_reason_and_never_read_cookies() {
        let source = ImportSource {
            unavailable: Some(UnavailableReason::BrowserRunning),
            ..source()
        };
        let reads = Arc::new(Mutex::new(Vec::new()));
        let fake = FakeSource {
            source: source.clone(),
            reads: reads.clone(),
        };
        assert_eq!(
            fake.source("chrome").unwrap().unavailable,
            Some(UnavailableReason::BrowserRunning)
        );
        assert!(reads.lock().unwrap().is_empty());
    }
}

/// A clear or remove the user is asked to confirm, or that is on its way to the server.
#[derive(Clone)]
struct Confirm {
    id: String,
    name: String,
    remove: bool,
    error: Option<String>,
}

struct Job {
    token: u64,
    confirm: Confirm,
}

struct Notice {
    title: String,
    description: Option<String>,
    error: bool,
}

pub(super) struct State {
    pub settings: BrowserSettings,
    settings_path: Option<std::path::PathBuf>,
    server_browser: bool,
    sources: Option<ProfileDiscovery>,
    detecting_sources: bool,
    wizard: Option<ImportWizard>,
    import_policy: ImportPolicy,
    cookie_source: Arc<dyn CookieSource>,
    cookie_target: Arc<dyn CookieTarget>,
    names: Vec<Name>,
    add_menu: bool,
    row_menu: Option<String>,
    confirm: Option<Confirm>,
    job: Option<Job>,
    notice: Option<Notice>,
}

impl State {
    fn commit(&mut self, next: BrowserSettings) -> bool {
        if self
            .settings_path
            .as_ref()
            .is_some_and(|path| next.save_to(path).is_err())
        {
            self.notice = Some(Notice {
                title: tr("Could not save settings"),
                description: None,
                error: true,
            });
            return false;
        }
        self.settings = next;
        self.notice = None;
        true
    }

    pub(super) fn new() -> Self {
        Self {
            settings: BrowserSettings::load(),
            settings_path: if cfg!(test) {
                None
            } else {
                BrowserSettings::path()
            },
            server_browser: false,
            sources: None,
            detecting_sources: false,
            wizard: None,
            import_policy: ImportPolicy::allowed(),
            cookie_source: Arc::new(BrowserImportPlatform::system()),
            cookie_target: Arc::new(crate::browser_import::UnavailableCookieTarget),
            names: Vec::new(),
            add_menu: false,
            row_menu: None,
            confirm: None,
            job: None,
            notice: None,
        }
    }
}

impl ScopedPanel {
    pub fn browser_auto_show(&self) -> bool {
        self.browser.settings.auto_show
    }

    #[cfg(test)]
    pub fn set_browser_settings_for_test(&mut self, settings: BrowserSettings) {
        self.browser.settings = settings;
    }

    /// The attached environment can run browser tabs: it can clear a profile's data.
    pub fn set_browser_data(&mut self, server_browser: bool, cx: &mut Context<Self>) {
        if self.browser.server_browser != server_browser {
            self.browser.server_browser = server_browser;
            cx.notify();
        }
    }

    pub(super) fn reload_browser(&mut self) {
        let browser = &mut self.browser;
        browser.settings = BrowserSettings::load();
        browser.sources = None;
        browser.detecting_sources = false;
        browser.add_menu = false;
        browser.row_menu = None;
        browser.notice = None;
        if browser.job.is_none() {
            browser.confirm = None;
        }
        if browser
            .wizard
            .as_ref()
            .is_none_or(|wizard| wizard.step.can_close())
        {
            browser.wizard = None;
        }
    }

    /// Closes an open menu or an idle confirmation; returns whether there was one.
    pub(super) fn close_browser_menus(&mut self) -> bool {
        let browser = &mut self.browser;
        if browser.add_menu || browser.row_menu.is_some() {
            browser.add_menu = false;
            browser.row_menu = None;
            return true;
        }
        if browser.job.is_none() && browser.confirm.take().is_some() {
            return true;
        }
        if browser
            .wizard
            .as_ref()
            .is_some_and(|wizard| wizard.step.can_close())
        {
            browser.wizard = None;
            return true;
        }
        false
    }

    pub(crate) fn set_browser_managed_policy(
        &mut self,
        policy: Option<&crate::providers::ManagedPolicy>,
    ) {
        self.browser.import_policy = ImportPolicy {
            denial: policy.and_then(|policy| policy.browser_cookie_import_denial()),
            readable: true,
        };
    }

    #[cfg(test)]
    pub(super) fn set_browser_import_adapters_for_test(
        &mut self,
        source: Arc<dyn CookieSource>,
        target: Arc<dyn CookieTarget>,
        policy: ImportPolicy,
    ) {
        self.browser.cookie_source = source;
        self.browser.cookie_target = target;
        self.browser.import_policy = policy;
        self.browser.sources = None;
    }

    fn add_menu_changed(&mut self, open: bool, cx: &mut Context<Self>) {
        self.browser.add_menu = open;
        if open {
            self.refresh_import_sources(cx);
        }
        cx.notify();
    }

    fn refresh_import_sources(&mut self, cx: &mut Context<Self>) {
        if self.browser.detecting_sources
            || self.browser.import_policy.denial.is_some()
            || !self.browser.import_policy.readable
        {
            return;
        }
        self.browser.detecting_sources = true;
        let source = self.browser.cookie_source.clone();
        let names_only = self.browser.cookie_target.capability()
            == crate::browser_import::TargetCapability::Unavailable;
        cx.spawn(async move |this, cx| {
            let sources = cx
                .background_executor()
                .spawn(async move {
                    if names_only {
                        source.profile_names()
                    } else {
                        ProfileDiscovery {
                            sources: source.discover(),
                            read_failed: false,
                        }
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.browser.sources = Some(sources);
                this.browser.detecting_sources = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_import_wizard(
        &mut self,
        source: crate::browser_import::ImportSource,
        cx: &mut Context<Self>,
    ) {
        let target_profiles = self
            .browser
            .settings
            .listed()
            .into_iter()
            .map(|profile| TargetProfile {
                id: profile.id,
                name: profile.name,
            })
            .collect();
        let can_create = !self.browser.settings.at_profile_limit();
        let new_profile_id = format!("profile-{}", crate::settings_voice::uuid());
        let mut wizard = ImportWizard::new(source, target_profiles, can_create, new_profile_id);
        if self.browser.cookie_target.capability()
            == crate::browser_import::TargetCapability::Unavailable
        {
            wizard.step = WizardStep::ProfileName {
                selected: (wizard.source.profiles.len() == 1)
                    .then_some(0)
                    .into_iter()
                    .collect(),
            };
        }
        let needs_permission = matches!(wizard.step, WizardStep::FullDiskAccess { .. });
        if needs_permission {
            wizard.begin_full_disk_access_check();
        }
        self.browser.notice = None;
        self.browser.wizard = Some(wizard);
        self.browser.add_menu = false;
        if needs_permission {
            self.check_full_disk_access(cx);
        }
        cx.notify();
    }

    fn can_copy_profile_names(&self, count: usize, cx: &App) -> bool {
        count > 0
            && count <= self.browser.settings.remaining_profile_slots()
            && !self.ctx(cx).in_project
            && self.browser.import_policy.readable
            && self.browser.import_policy.denial.is_none()
    }

    fn copy_profile_names(&mut self, cx: &mut Context<Self>) {
        let Some(wizard) = self.browser.wizard.as_ref() else {
            return;
        };
        let WizardStep::ProfileName { selected } = &wizard.step else {
            return;
        };
        if !self.can_copy_profile_names(selected.len(), cx) {
            return;
        }
        let mut next = self.browser.settings.clone();
        for &index in selected {
            let Some(profile) = wizard.source.profiles.get(index) else {
                return;
            };
            if next.add_profile(&profile.name).is_none() {
                return;
            }
        }
        if self.browser.commit(next) {
            self.browser.wizard = None;
        }
        cx.notify();
    }

    fn check_full_disk_access(&mut self, cx: &mut Context<Self>) {
        let Some(wizard) = self.browser.wizard.as_mut() else {
            return;
        };
        wizard.begin_full_disk_access_check();
        let source = self.browser.cookie_source.clone();
        cx.spawn(async move |this, cx| {
            let granted = cx
                .background_executor()
                .spawn(async move { source.full_disk_access_granted() })
                .await;
            this.update(cx, |this, cx| {
                if let Some(wizard) = this.browser.wizard.as_mut() {
                    wizard.finish_full_disk_access_check(granted);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn open_full_disk_access_settings(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.browser.cookie_source.full_disk_access_settings_url() else {
            if let Some(wizard) = self.browser.wizard.as_mut() {
                wizard.permission_error = Some(
                    "Could not open System Settings. Open Privacy & Security manually.".into(),
                );
                cx.notify();
            }
            return;
        };
        if let Some(wizard) = self.browser.wizard.as_mut() {
            wizard.opening_settings = true;
            cx.notify();
        }
        cx.open_url(url);
        if let Some(wizard) = self.browser.wizard.as_mut() {
            wizard.opening_settings = false;
        }
        self.check_full_disk_access(cx);
    }

    fn recheck_import_source(&mut self, full_disk_access: bool, cx: &mut Context<Self>) {
        let Some(wizard) = self.browser.wizard.as_mut() else {
            return;
        };
        let source_id = wizard.source.id.clone();
        wizard.recheck(if full_disk_access {
            Check::FullDiskAccess
        } else {
            Check::Browser
        });
        let source = self.browser.cookie_source.clone();
        cx.spawn(async move |this, cx| {
            let refreshed = cx
                .background_executor()
                .spawn(async move { source.source(&source_id) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(wizard) = this.browser.wizard.as_mut() {
                    wizard.apply_recheck(refreshed, full_disk_access);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn start_cookie_import(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self
            .browser
            .wizard
            .as_mut()
            .and_then(ImportWizard::begin_import)
        else {
            cx.notify();
            return;
        };
        let coordinator = ImportCoordinator::new(
            self.browser.cookie_source.clone(),
            self.browser.cookie_target.clone(),
        );
        let policy = self.browser.import_policy.clone();
        let (progress_tx, progress_rx) = async_channel::unbounded();
        let task = cx.background_executor().spawn(async move {
            let progress = move |stage| {
                let _ = progress_tx.try_send(stage);
            };
            let outcome = coordinator.import(&request, &policy, &progress);
            (request, outcome)
        });
        cx.spawn(async move |this, cx| {
            while let Ok(stage) = progress_rx.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if let Some(wizard) = this.browser.wizard.as_mut() {
                            wizard.progress = Some(stage);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let (request, outcome) = task.await;
            this.update(cx, |this, cx| {
                this.finish_cookie_import(request, outcome, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn finish_cookie_import(
        &mut self,
        request: ImportRequest,
        mut outcome: crate::browser_import::ImportOutcome,
        cx: &mut Context<Self>,
    ) {
        if let Ok(result) = &mut outcome
            && let ImportTarget::New { profile_id, .. } = &request.target
            && result.imported > 0
        {
            let mut next = self.browser.settings.clone();
            match next.add_imported_profile(profile_id, &result.target_name) {
                Some(profile) if self.browser.commit(next) => {
                    result.target_name = profile.name;
                }
                _ => {
                    outcome = Err(crate::browser_import::ImportError::new(
                        FailureReason::ProfileNotSaved,
                    ));
                }
            }
        }
        if let Some(wizard) = self.browser.wizard.as_mut() {
            wizard.finish(outcome);
        }
        cx.notify();
    }

    pub(super) fn browser_labels(pick: Pick) -> Vec<String> {
        match pick {
            Pick::LinkTarget => web::LINK_TARGETS
                .iter()
                .map(|(id, label)| {
                    if *id == "system" {
                        tr(label)
                    } else {
                        (*label).to_owned()
                    }
                })
                .collect(),
            Pick::SearchEngine => web::SEARCH_ENGINES
                .iter()
                .map(|(id, label)| {
                    if *id == "custom" {
                        crate::localization::key_or_text("351355c7f6227ad5", label)
                    } else {
                        (*label).to_owned()
                    }
                })
                .collect(),
            Pick::Viewport => {
                let mut labels = vec![tr("Fill panel"), tr("Responsive")];
                labels.extend(
                    web::PRESETS
                        .iter()
                        .map(|preset| format!("{}\t{}", preset.label, preset.detail)),
                );
                labels
            }
            Pick::Zoom => web::ZOOM_LEVELS
                .iter()
                .map(|z| web::zoom_label(*z))
                .collect(),
            Pick::Appearance => web::APPEARANCES
                .iter()
                .map(|(id, label)| {
                    if *id == "system" {
                        crate::localization::key_or_text("80015361e96c9fa9", label)
                    } else {
                        tr(label)
                    }
                })
                .collect(),
            _ => web::FRAME_RATES
                .iter()
                .map(|r| format!("{r} fps"))
                .collect(),
        }
    }

    fn browser_selected(&self, pick: Pick) -> usize {
        let settings = &self.browser.settings;
        match pick {
            Pick::LinkTarget => web::index_of(&web::LINK_TARGETS, &settings.link_target),
            Pick::SearchEngine => web::index_of(&web::SEARCH_ENGINES, &settings.search_engine),
            Pick::Viewport => settings.viewport.index(),
            Pick::Zoom => web::zoom_index(settings.zoom),
            Pick::Appearance => web::index_of(&web::APPEARANCES, &settings.appearance),
            _ => web::frame_rate_index(settings.frame_rate),
        }
    }

    /// Writes a device setting, or says why a project scope cannot.
    fn browser_write(&mut self, change: impl FnOnce(&mut BrowserSettings), cx: &mut Context<Self>) {
        if self.ctx(cx).in_project {
            self.browser.notice = Some(Notice {
                title: crate::localization::settings_text("Setting not saved"),
                description: Some(REFUSED.to_owned()),
                error: true,
            });
        } else {
            let mut next = self.browser.settings.clone();
            change(&mut next);
            self.browser.commit(next);
        }
        cx.notify();
    }

    pub(super) fn pick_browser(
        &mut self,
        pick: Pick,
        index: usize,
        _ctx: &Ctx,
        cx: &mut Context<Self>,
    ) {
        self.browser_write(
            |settings| match pick {
                Pick::LinkTarget => {
                    if let Some((wire, _)) = web::LINK_TARGETS.get(index) {
                        settings.link_target = (*wire).to_owned();
                    }
                }
                Pick::SearchEngine => {
                    if let Some((wire, _)) = web::SEARCH_ENGINES.get(index) {
                        settings.search_engine = (*wire).to_owned();
                    }
                }
                Pick::Viewport => settings.viewport = settings.viewport.pick(index),
                Pick::Zoom => {
                    if let Some(zoom) = web::ZOOM_LEVELS.get(index) {
                        settings.zoom = *zoom;
                    }
                }
                Pick::Appearance => {
                    if let Some((wire, _)) = web::APPEARANCES.get(index) {
                        settings.appearance = (*wire).to_owned();
                    }
                }
                _ => {
                    if let Some(rate) = web::FRAME_RATES.get(index) {
                        settings.frame_rate = *rate;
                    }
                }
            },
            cx,
        );
    }

    pub(super) fn cell_text(&self, cell: Cell) -> String {
        let settings = &self.browser.settings;
        let (width, height) = settings.viewport.size().unwrap_or(web::RESPONSIVE_SEED);
        match cell {
            Cell::CustomUrl => settings.custom_url.clone(),
            Cell::Width => width.to_string(),
            Cell::Height => height.to_string(),
        }
    }

    /// Saves a Browser text field as the web commits it: on blur or Enter, when valid and changed.
    pub(super) fn commit_cell(
        &mut self,
        cell: Cell,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cell {
            Cell::CustomUrl => {
                let url: String = text.chars().take(web::CUSTOM_URL_MAX).collect();
                if url != self.browser.settings.custom_url {
                    self.browser_write(|settings| settings.custom_url = url, cx);
                }
            }
            Cell::Width | Cell::Height => {
                let axis = if cell == Cell::Width {
                    web::Axis::Width
                } else {
                    web::Axis::Height
                };
                if let Some(next) = self.browser.settings.viewport.resized(axis, text) {
                    self.browser_write(|settings| settings.viewport = next, cx);
                }
            }
        }
        let ctx = self.ctx(cx);
        self.sync_lines(&ctx, window, cx);
    }

    /// Keeps one rename field per profile the user made, showing the saved name when unfocused.
    pub(super) fn sync_names(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let custom: Vec<Profile> = self
            .browser
            .settings
            .listed()
            .into_iter()
            .filter(|profile| !profile.built_in())
            .collect();
        self.browser
            .names
            .retain(|name| custom.iter().any(|profile| profile.id == name.id));
        for profile in &custom {
            if !self.browser.names.iter().any(|name| name.id == profile.id) {
                let input = cx.new(|cx| InputState::new(window, cx));
                let id = profile.id.clone();
                let subscription =
                    cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                            this.rename_profile(&id, cx);
                        }
                    });
                self.browser.names.push(Name {
                    id: profile.id.clone(),
                    input,
                    _subscription: subscription,
                });
            }
        }
        for name in &self.browser.names {
            let Some(profile) = custom.iter().find(|profile| profile.id == name.id) else {
                continue;
            };
            let focused = name.input.read(cx).focus_handle(cx).is_focused(window);
            if !focused && name.input.read(cx).value().as_ref() != profile.name.as_str() {
                let want = profile.name.clone();
                name.input
                    .update(cx, |state, cx| state.set_value(want, window, cx));
            }
        }
    }

    fn rename_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(name) = self.browser.names.iter().find(|name| name.id == id) else {
            return;
        };
        let text = name.input.read(cx).value().to_string();
        let current = self
            .browser
            .settings
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .map(|profile| profile.name.clone());
        let next: String = text.trim().chars().take(web::PROFILE_NAME_MAX).collect();
        if next.is_empty() || current.as_deref() == Some(next.as_str()) {
            return;
        }
        self.browser_write(
            |settings| {
                settings.rename_profile(id, &next);
            },
            cx,
        );
    }

    fn removal_available(&self, ctx: &Ctx) -> bool {
        self.browser.server_browser && ctx.connected
    }

    fn ask_clear(&mut self, profile: &Profile, remove: bool, cx: &mut Context<Self>) {
        self.browser.row_menu = None;
        self.browser.confirm = Some(Confirm {
            id: profile.id.clone(),
            name: profile.name.clone(),
            remove,
            error: None,
        });
        cx.notify();
    }

    /// `preview.clearProfile` for the confirmed profile; removing the profile follows its data.
    fn run_clear(&mut self, cx: &mut Context<Self>) {
        if self.browser.job.is_some() {
            return;
        }
        let Some(mut confirm) = self.browser.confirm.clone() else {
            return;
        };
        let ctx = self.ctx(cx);
        let token = self.next_token;
        let sent = self.removal_available(&ctx) && {
            self.next_token += 1;
            self.actions
                .try_send(Action::Call {
                    token,
                    call: Call::ClearBrowserProfile,
                    payload: json!({"profileId": confirm.id}),
                })
                .is_ok()
        };
        if sent {
            self.browser.job = Some(Job { token, confirm });
        } else if confirm.remove {
            confirm.error = Some(
                crate::localization::settings_text(
                    "Connect to an environment before removing this profile.",
                )
                .into(),
            );
            self.browser.confirm = Some(confirm);
        } else {
            self.browser.confirm = None;
            self.browser.notice = Some(Notice {
                title: format!("Could not clear {}'s data", confirm.name),
                description: Some(crate::localization::settings_text(
                    "You're not connected to a server yet.",
                )),
                error: true,
            });
        }
        cx.notify();
    }

    /// The outcome of `run_clear`; returns whether the token was its own.
    pub(super) fn browser_settled(&mut self, token: u64, event: &CallEvent) -> bool {
        if matches!(event, CallEvent::Progress(_)) {
            return self.browser.job.as_ref().is_some_and(|j| j.token == token);
        }
        if !self.browser.job.as_ref().is_some_and(|j| j.token == token) {
            return false;
        }
        let Some(Job { mut confirm, .. }) = self.browser.job.take() else {
            return false;
        };
        match event {
            CallEvent::Failed(message) if confirm.remove => {
                confirm.error = Some(
                    crate::localization::settings_text(
                        "Profile data could not be deleted. Try again.",
                    )
                    .into(),
                );
                self.browser.confirm = Some(confirm);
            }
            CallEvent::Failed(message) => {
                self.browser.confirm = None;
                self.browser.notice = Some(Notice {
                    title: format!("Could not clear {}'s data", confirm.name),
                    description: Some(message.clone()),
                    error: true,
                });
            }
            _ if confirm.remove => {
                let mut next = self.browser.settings.clone();
                next.remove_profile(&confirm.id);
                self.browser.commit(next);
                self.browser.confirm = None;
            }
            _ => {
                self.browser.confirm = None;
                self.browser.notice = Some(Notice {
                    title: format!("Cleared {}'s cookies and cache", confirm.name),
                    description: None,
                    error: false,
                });
            }
        }
        true
    }

    pub(super) fn browser(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut sections: Vec<AnyElement> = self.browser_notice(cx).into_iter().collect();
        sections.push(self.agent_access(ctx, window, cx));
        sections.push(self.browsing(ctx, window, cx));
        sections.push(self.recordings(ctx, window, cx));
        sections
    }

    fn browser_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.browser.notice.as_ref()?;
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let tone = if notice.error {
            theme.destructive
        } else {
            theme.foreground
        };
        Some(
            h_flex()
                .items_start()
                .gap_3()
                .rounded(px(8.))
                .border_1()
                .border_color(if notice.error {
                    theme.destructive.opacity(0.5)
                } else {
                    theme.border
                })
                .px_3()
                .py_2()
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tone)
                                .child(notice.title.clone()),
                        )
                        .children(notice.description.clone().map(|text| {
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(text)
                        })),
                )
                .child(
                    icon_button(
                        "settings-browser-notice-close",
                        Variant::GhostMuted,
                        true,
                        cx,
                    )
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.browser.notice = None;
                            cx.notify();
                        })
                    })
                    .child(Icon::new(Icons::X).size(px(14.))),
                )
                .into_any_element(),
        )
    }

    fn agent_access(&self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = Field::AgentBrowserAccess;
        let checked = self.value(field, ctx).as_bool().unwrap_or(true);
        let setting = self.setting(
            ids!("agent-browser-access"),
            "Agent browser access",
            if ctx.in_project {
                tr("Allow agents in this project to use the shared browser. Applies when the agent session next starts.")
            } else {
                tr("Allow agents to use the shared browser. Projects can override it.")
            },
            field,
            self.reset(
                "settings-agent-browser-access-reset",
                RESET,
                &[field],
                ctx,
                window,
                cx,
            ),
            self.toggle(
                "settings-agent-browser-access",
                field,
                checked,
                json!(true),
                json!(false),
                window,
                cx,
            ),
            None,
            ctx,
            window,
            cx,
        );
        section(tr("Agent access"), group(vec![setting], cx)).into_any_element()
    }

    /// A device-setting reset button, shown while the value differs from its default.
    fn device_reset(
        &self,
        id: &'static str,
        shown: bool,
        change: impl Fn(&mut BrowserSettings) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = cx.entity();
        shown.then(|| {
            reset_button_labeled(
                id,
                RESET,
                move |_, _, cx| view.update(cx, |this, cx| this.browser_write(&change, cx)),
                window,
                cx,
            )
        })
    }

    fn device_select(&self, pick: Pick, width: f32, cx: &mut Context<Self>) -> AnyElement {
        self.select(pick, self.browser_selected(pick), width, None, cx)
    }

    fn device_switch(
        &self,
        id: &'static str,
        checked: bool,
        change: impl Fn(&mut BrowserSettings) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        switch(
            id,
            checked,
            Rc::new(move |_, cx| view.update(cx, |this, cx| this.browser_write(&change, cx))),
            window,
            cx,
        )
    }

    fn browsing(&mut self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.browser.settings.clone();
        let mut rows = vec![self.profiles(ctx, window, cx)];
        rows.push(
            row(
                tr("Open links in"),
                tr("Where links in the chat and terminal open. Hold \u{2318} or Ctrl while clicking a link to open it in your default browser either way."),
                self.device_reset(
                    "settings-browser-link-target-reset",
                    settings.link_target != "system",
                    |s| s.link_target = "system".to_owned(),
                    window,
                    cx,
                ),
                self.device_select(Pick::LinkTarget, 160., cx),
                self.wide,
                cx,
            )
            .into_any_element(),
        );
        rows.push(
            row(
                tr("Auto-show floating preview"),
                tr("Show the floating preview when an agent opens a browser or device unless the agent says otherwise, and when you close the right panel."),
                self.device_reset(
                    "settings-browser-auto-show-reset",
                    !settings.auto_show,
                    |s| s.auto_show = true,
                    window,
                    cx,
                ),
                self.device_switch(
                    "settings-browser-auto-show",
                    settings.auto_show,
                    {
                        let next = !settings.auto_show;
                        move |s| s.auto_show = next
                    },
                    window,
                    cx,
                ),
                self.wide,
                cx,
            )
            .into_any_element(),
        );
        rows.push(
            row(
                tr("Search engine"),
                tr("What the address bar searches when you type something that isn't a URL."),
                self.device_reset(
                    "settings-browser-search-engine-reset",
                    settings.search_dirty(),
                    |s| {
                        s.search_engine = web::DEFAULT_SEARCH_ENGINE.to_owned();
                        s.custom_url = String::new();
                    },
                    window,
                    cx,
                ),
                self.device_select(Pick::SearchEngine, 160., cx),
                self.wide,
                cx,
            )
            .into_any_element(),
        );
        if settings.search_engine == "custom" {
            let status = (!web::valid_search_url(&settings.custom_url)).then(|| {
                SharedString::from(
                    "Enter an http or https URL containing %s. Searches use DuckDuckGo until then.",
                )
            });
            rows.push(
                row_with_status(
                    tr("Custom search URL"),
                    tr("Use %s where the search terms go."),
                    status,
                    self.line(Key::Browser(Cell::CustomUrl), 256., false, window, cx),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        let advanced = self.advanced(&settings, window, cx);
        let view = cx.entity();
        rows.push(disclosure(
            "settings-browser-advanced",
            self.advanced_open,
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.advanced_open = !this.advanced_open;
                    cx.notify();
                })
            }),
            advanced,
            window,
            cx,
        ));
        section(tr("Browsing"), group(rows, cx)).into_any_element()
    }

    fn advanced(
        &mut self,
        settings: &BrowserSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let view = cx.entity();
        let sized = settings.viewport.size().is_some();
        let theme = Tokens::of(cx);
        let rotate = {
            let view = view.clone();
            icon_button("settings-browser-rotate", Variant::GhostMuted, true, cx)
                .tooltip(tooltip(crate::localization::settings_text("Rotate")))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.browser_write(|s| s.viewport = s.viewport.rotated(), cx)
                    })
                })
                .child(Icon::new(Icons::RotateCcw).size(px(16.)))
        };
        let size = h_flex()
            .min_w_0()
            .items_center()
            .gap_1()
            .child(self.line(Key::Browser(Cell::Width), 80., false, window, cx))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("\u{d7}"),
            )
            .child(self.line(Key::Browser(Cell::Height), 80., false, window, cx))
            .child(rotate);
        let viewport = h_flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
            .child(self.device_select(Pick::Viewport, 176., cx))
            .when(sized, |control| control.child(size))
            .into_any_element();
        vec![
            row(
                tr("Default browser viewport"),
                tr("Tab size for you and agents. Fill fits the panel; other sizes show the device toolbar."),
                self.device_reset(
                    "settings-browser-viewport-reset",
                    settings.viewport != web::Viewport::Fill,
                    |s| s.viewport = web::Viewport::Fill,
                    window,
                    cx,
                ),
                viewport,
                self.wide,
                cx,
            )
            .into_any_element(),
            row(
                tr("Default browser zoom"),
                tr("Page zoom applied to new browser tabs."),
                self.device_reset(
                    "settings-browser-zoom-reset",
                    (settings.zoom - web::DEFAULT_ZOOM).abs() > 1e-9,
                    |s| s.zoom = web::DEFAULT_ZOOM,
                    window,
                    cx,
                ),
                self.device_select(Pick::Zoom, 160., cx),
                self.wide,
                cx,
            )
            .into_any_element(),
            row(
                tr("Default browser appearance"),
                tr("The color scheme pages are told to prefer. System follows your OS setting."),
                self.device_reset(
                    "settings-browser-appearance-reset",
                    settings.appearance != "system",
                    |s| s.appearance = "system".to_owned(),
                    window,
                    cx,
                ),
                self.device_select(Pick::Appearance, 160., cx),
                self.wide,
                cx,
            )
            .into_any_element(),
        ]
    }

    fn recordings(
        &mut self,
        _ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let settings = self.browser.settings.clone();
        let rows = vec![
            row(
                tr("Browser recording frame rate"),
                tr("Maximum recording rate. 30 fps saves CPU and storage; 60 fps is smoother."),
                self.device_reset(
                    "settings-browser-frame-rate-reset",
                    settings.frame_rate != web::DEFAULT_FRAME_RATE,
                    |s| s.frame_rate = web::DEFAULT_FRAME_RATE,
                    window,
                    cx,
                ),
                self.device_select(Pick::FrameRate, 160., cx),
                self.wide,
                cx,
            )
            .into_any_element(),
            row(
                tr("Show key presses in recordings"),
                tr("Show pressed keys and shortcuts in new recordings. Password fields are excluded."),
                None,
                self.device_switch(
                    "settings-browser-key-presses",
                    settings.key_presses,
                    {
                        let next = !settings.key_presses;
                        move |s| s.key_presses = next
                    },
                    window,
                    cx,
                ),
                self.wide,
                cx,
            )
            .into_any_element(),
            row(
                tr("Show mouse presses in recordings"),
                tr("Highlight mouse presses and held buttons in new recordings."),
                None,
                self.device_switch(
                    "settings-browser-mouse-presses",
                    settings.mouse_presses,
                    {
                        let next = !settings.mouse_presses;
                        move |s| s.mouse_presses = next
                    },
                    window,
                    cx,
                ),
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        section(tr("Recordings"), group(rows, cx)).into_any_element()
    }

    /// A menu item that cannot be chosen: `data-disabled:opacity-64`.
    fn dead_item(id: impl Into<ElementId>, label: &str, cx: &App) -> AnyElement {
        Self::dead_item_element(id, label, cx).into_any_element()
    }

    fn dead_item_element(
        id: impl Into<ElementId>,
        label: &str,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .min_h(px(28.))
            .flex()
            .items_center()
            .px_2()
            .py_1()
            .rounded(px(4.))
            .text_sm()
            .opacity(0.64)
            .text_color(Tokens::of(cx).foreground)
            .child(label.to_owned())
    }

    fn dead_item_debug(id: &'static str, label: &str, cx: &App) -> AnyElement {
        Self::dead_item_element(id, label, cx)
            .debug_selector(move || id.to_owned())
            .into_any_element()
    }

    fn separator(cx: &App) -> AnyElement {
        div()
            .h(px(1.))
            .mx(px(-4.))
            .my(px(4.))
            .bg(Tokens::of(cx).border)
            .into_any_element()
    }

    fn profiles(&mut self, ctx: &Ctx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let disabled = ctx.in_project;
        let listed = self.browser.settings.listed();
        let default_id = self.browser.settings.default_id();
        let removal = self.removal_available(ctx);
        let at_limit = self.browser.settings.at_profile_limit();
        let connected = ctx.connected;
        let names_only = self.browser.cookie_target.capability()
            == crate::browser_import::TargetCapability::Unavailable;
        let discovery = self.browser.sources.clone().unwrap_or_default();
        let read_failed = discovery.read_failed;
        let sources: Vec<_> = discovery
            .sources
            .into_iter()
            .filter(crate::browser_import::ImportSource::importable)
            .collect();
        let detecting_sources = self.browser.detecting_sources || self.browser.sources.is_none();
        let import_denial = self
            .browser
            .import_policy
            .denial
            .clone()
            .or_else(|| (!self.browser.import_policy.readable).then(|| tr("Unavailable")));
        let view = cx.entity();

        let trigger = button(
            "settings-browser-add-profile",
            Variant::Outline,
            !disabled,
            cx,
        )
        .child(Icon::new(Icons::Plus).size(px(14.)))
        .child(tr("Add profile"))
        .debug_selector(|| "settings-browser-add-profile".to_owned());
        let add = if disabled {
            trigger.into_any_element()
        } else {
            let opened = view.clone();
            let content_view = view.clone();
            Popover::new("settings-browser-add-menu")
                .anchor(Anchor::TopRight)
                .offset(px(4.))
                .open(self.browser.add_menu)
                .p_0()
                .appearance(false)
                .on_open_change(move |next, _, cx| {
                    opened.update(cx, |this, cx| this.add_menu_changed(*next, cx))
                })
                .trigger(PopTrigger::new(trigger))
                .content(move |_, _, cx| {
                    let theme = Tokens::of(cx);
                    let mut menu = popup_shell(cx).min_w(px(192.)).p_1();
                    menu = menu.child(if at_limit {
                        Self::dead_item("settings-browser-blank-profile", &tr("Blank profile"), cx)
                    } else {
                        let view = content_view.clone();
                        menu_item(
                            "settings-browser-blank-profile",
                            tr("Blank profile"),
                            false,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.browser.add_menu = false;
                                this.browser_write(
                                    |s| {
                                        s.add_profile("New profile");
                                    },
                                    cx,
                                )
                            })
                        })
                        .into_any_element()
                    });
                    if at_limit {
                        menu = menu.child(Self::dead_item_debug(
                            "settings-browser-profile-limit",
                            &tr("You’ve reached the profile limit"),
                            cx,
                        ));
                    }
                    menu = menu.child(Self::separator(cx)).child(
                        div()
                            .px_2()
                            .py(px(6.))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child(
                                if names_only
                                    && sources.iter().any(|source| source.profiles.len() > 1)
                                {
                                    profile_labels::labels().title
                                } else if names_only {
                                    crate::localization::profile_name_copy().title
                                } else {
                                    "Import from"
                                },
                            ),
                    );
                    if let Some(denial) = &import_denial {
                        menu = menu.child(Self::dead_item_debug(
                            "settings-browser-import-policy",
                            denial,
                            cx,
                        ));
                    } else if detecting_sources {
                        menu = menu.child(Self::dead_item_debug(
                            "settings-browser-detecting",
                            &tr("Looking for browsers…"),
                            cx,
                        ));
                    } else {
                        if read_failed || sources.is_empty() {
                            let message = if read_failed {
                                profile_labels::labels().unreadable.to_owned()
                            } else if names_only {
                                profile_labels::labels().empty.to_owned()
                            } else {
                                tr("No supported browsers found")
                            };
                            menu = menu.child(Self::dead_item_debug(
                                if read_failed {
                                    "settings-browser-read-failed"
                                } else {
                                    "settings-browser-no-sources"
                                },
                                &message,
                                cx,
                            ));
                            if names_only {
                                let view = content_view.clone();
                                menu = menu.child(
                                    menu_item(
                                        "settings-browser-rescan",
                                        tr("Try again"),
                                        false,
                                        cx,
                                    )
                                    .debug_selector(|| "settings-browser-rescan".into())
                                    .on_click(
                                        move |_, _, cx| {
                                            view.update(cx, |this, cx| {
                                                this.refresh_import_sources(cx);
                                                cx.notify();
                                            })
                                        },
                                    ),
                                );
                            }
                        }
                        for (index, source) in sources.iter().enumerate() {
                            if !source.importable() {
                                continue;
                            }
                            let id = ("settings-browser-import", index);
                            menu = menu.child(
                                if (names_only && !at_limit) || (!names_only && connected) {
                                    let (view, source) = (content_view.clone(), source.clone());
                                    menu_item(id, source.name.clone(), false, cx)
                                        .debug_selector(move || {
                                            format!("settings-browser-import-{index}")
                                        })
                                        .on_click(move |_, _, cx| {
                                            view.update(cx, |this, cx| {
                                                this.open_import_wizard(source.clone(), cx)
                                            })
                                        })
                                        .into_any_element()
                                } else {
                                    Self::dead_item(id, &source.name, cx)
                                },
                            );
                        }
                        if !connected && !names_only {
                            menu = menu.child(Self::dead_item(
                                "settings-browser-import-connect",
                                "Connect to an environment to import cookies",
                                cx,
                            ));
                        }
                    }
                    menu
                })
                .into_any_element()
        };

        let mut list = v_flex()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border.opacity(0.6));
        for (index, profile) in listed.iter().enumerate() {
            let built_in = profile.built_in();
            let is_default = profile.id == default_id;
            let name_element = if built_in {
                div()
                    .truncate()
                    .text_sm()
                    .when(disabled, |name| name.opacity(0.64))
                    .child(profile.name.clone())
                    .into_any_element()
            } else {
                match self.browser.names.iter().find(|name| name.id == profile.id) {
                    Some(name) => div()
                        .w_full()
                        .max_w(px(224.))
                        .child(sm_field(&name.input, false, false, disabled, window, cx))
                        .into_any_element(),
                    None => div().into_any_element(),
                }
            };
            let badge = is_default.then(|| {
                div()
                    .when(disabled, |badge| badge.opacity(0.64))
                    .rounded(px(4.))
                    .bg(theme.primary)
                    .px(px(6.))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(gpui::white())
                    .child(tr("Default"))
            });
            let more = icon_button(
                ("settings-browser-profile-more", index),
                Variant::GhostMuted,
                !disabled,
                cx,
            )
            .size(px(24.))
            .child(Icon::new(Icons::EllipsisVertical).size(px(16.)));
            let more = if disabled {
                more.into_any_element()
            } else {
                let opened = view.clone();
                let content_view = view.clone();
                let (key, profile) = (profile.id.clone(), profile.clone());
                let open = self.browser.row_menu.as_deref() == Some(profile.id.as_str());
                Popover::new(("settings-browser-profile-menu", index))
                    .anchor(Anchor::TopRight)
                    .offset(px(4.))
                    .open(open)
                    .p_0()
                    .appearance(false)
                    .on_open_change(move |next, _, cx| {
                        let key = key.clone();
                        opened.update(cx, |this, cx| {
                            this.browser.row_menu = next.then_some(key);
                            cx.notify();
                        })
                    })
                    .trigger(PopTrigger::new(more))
                    .content(move |_, _, cx| {
                        Self::profile_menu(&content_view, &profile, index, is_default, removal, cx)
                    })
                    .into_any_element()
            };
            list = list.child(
                h_flex()
                    .id(("settings-browser-profile", index))
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .when(index > 0, |item| {
                        item.border_t_1().border_color(theme.border.opacity(0.6))
                    })
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_1()
                            .items_center()
                            .gap_2()
                            .child(name_element)
                            .children(badge),
                    )
                    .child(more),
            );
        }
        row_with_preview(
            tr("Browser profiles"),
            tr("Profiles separate cookies and logins. Incognito data is cleared when the app closes."),
            None,
            add,
            div().mt_2().mb_2().child(list).into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }

    fn profile_menu(
        view: &Entity<Self>,
        profile: &Profile,
        index: usize,
        is_default: bool,
        removal: bool,
        cx: &App,
    ) -> gpui::Div {
        let mut menu = popup_shell(cx).min_w(px(160.)).p_1();
        let id = |name: &'static str| (name, index);
        menu = menu.child(if is_default {
            Self::dead_item(id("settings-browser-default"), "Set as default", cx)
        } else {
            let (view, profile) = (view.clone(), profile.id.clone());
            menu_item(id("settings-browser-default"), "Set as default", false, cx)
                .on_click(move |_, _, cx| {
                    let profile = profile.clone();
                    view.update(cx, |this, cx| {
                        this.browser.row_menu = None;
                        this.browser_write(|s| s.default_profile = profile, cx)
                    })
                })
                .into_any_element()
        });
        menu = menu.child(if removal {
            let (view, profile) = (view.clone(), profile.clone());
            menu_item(
                id("settings-browser-clear"),
                "Clear cookies and cache",
                false,
                cx,
            )
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.ask_clear(&profile, false, cx))
            })
            .into_any_element()
        } else {
            Self::dead_item(id("settings-browser-clear"), "Clear cookies and cache", cx)
        });
        if !profile.built_in() {
            menu = menu.child(if removal {
                let (view, profile) = (view.clone(), profile.clone());
                menu_item(
                    id("settings-browser-remove"),
                    "Remove profile and data",
                    true,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.ask_clear(&profile, true, cx))
                })
                .into_any_element()
            } else {
                div()
                    .id(id("settings-browser-remove"))
                    .min_h(px(28.))
                    .flex()
                    .items_center()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .opacity(0.64)
                    .text_color(Tokens::of(cx).destructive)
                    .child(tr("Remove profile and data"))
                    .into_any_element()
            });
        }
        if !removal {
            menu = menu.child(Self::separator(cx)).child(Self::dead_item(
                id("settings-browser-no-environment"),
                NO_ENVIRONMENT,
                cx,
            ));
        }
        menu
    }

    fn wizard_header_text(title: String, description: Option<String>, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        v_flex()
            .gap_2()
            .px_6()
            .pt_6()
            .pb_3()
            .child(
                div()
                    .text_xl()
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(description.map(|description| {
                div()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(theme.muted_foreground)
                    .child(description)
            }))
            .into_any_element()
    }

    fn cookie_button(
        id: &'static str,
        variant: Variant,
        enabled: bool,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        button(id, variant, enabled, cx).debug_selector(move || id.to_owned())
    }

    fn wizard_tile(
        id: impl Into<ElementId>,
        selector: String,
        title: String,
        subtitle: Option<String>,
        selected: bool,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .rounded(px(8.))
            .border_1()
            .border_color(if selected {
                theme.primary
            } else {
                theme.border.opacity(0.6)
            })
            .bg(if selected {
                theme.primary.opacity(0.08)
            } else {
                gpui::transparent_black()
            })
            .px_3()
            .py_2()
            .cursor_pointer()
            .hover(|style| style.bg(theme.accent.opacity(0.5)))
            .on_click(move |_, window, cx| on_click(window, cx))
            .child(
                v_flex()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .children(subtitle.map(|subtitle| {
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(subtitle)
                    })),
            )
            .child(
                div()
                    .size(px(16.))
                    .flex_shrink_0()
                    .rounded_full()
                    .border_1()
                    .border_color(if selected { theme.primary } else { theme.input })
                    .bg(if selected {
                        theme.primary
                    } else {
                        gpui::transparent_black()
                    })
                    .when(selected, |circle| {
                        circle.child(
                            Icon::new(Icons::Check)
                                .size(px(10.))
                                .text_color(gpui::white()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn import_progress_label(stage: Option<ImportStage>) -> &'static str {
        match stage {
            Some(ImportStage::CheckingPolicy) => "Checking policy…",
            Some(ImportStage::CheckingSource) => "Checking browser…",
            Some(ImportStage::ReadingCookies) => "Reading cookies…",
            Some(ImportStage::WritingTarget) => "Adding cookies to the profile…",
            None => "Importing…",
        }
    }

    fn cookie_count(count: u32) -> String {
        match count {
            0 => "no cookies".to_owned(),
            1 => "1 cookie".to_owned(),
            count => format!("{count} cookies"),
        }
    }

    fn import_wizard_overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let wizard = self.browser.wizard.clone()?;
        let destination = self.ctx(cx).label;
        let view = cx.entity();
        let dismiss = {
            let view = view.clone();
            std::rc::Rc::new(move |_: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    if this.close_browser_menus() {
                        cx.notify();
                    }
                })
            })
        };
        let (title, description, body, actions) = match &wizard.step {
            WizardStep::ProfileName { selected } => {
                let mut profiles = v_flex().gap_2();
                let labels = profile_labels::labels();
                let copy = crate::localization::profile_name_copy();
                let multiple = wizard.source.profiles.len() > 1;
                let remaining = self.browser.settings.remaining_profile_slots();
                let allowed = self.can_copy_profile_names(selected.len(), cx);
                let failure = self.browser.notice.as_ref().filter(|notice| notice.error);
                let policy = &self.browser.import_policy;
                let error = if let Some(denial) = &policy.denial {
                    Some(denial.clone())
                } else if !policy.readable {
                    Some(tr("Unavailable"))
                } else if self.ctx(cx).in_project {
                    Some(tr(REFUSED))
                } else if selected.len() > remaining {
                    Some(format!("{} {remaining}", labels.limit))
                } else {
                    failure.map(|notice| notice.title.clone())
                };
                for (index, profile) in wizard.source.profiles.iter().enumerate() {
                    let view = view.clone();
                    profiles = profiles.child(Self::wizard_tile(
                        ("profile-name-source", index),
                        format!("profile-name-source-{index}"),
                        profile.name.clone(),
                        None,
                        selected.contains(&index),
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(WizardStep::ProfileName { selected }) =
                                    this.browser.wizard.as_mut().map(|wizard| &mut wizard.step)
                                {
                                    if !selected.remove(&index) {
                                        selected.insert(index);
                                    }
                                    this.browser.notice = None;
                                    cx.notify();
                                }
                            })
                        },
                        cx,
                    ));
                }
                let (title, description) = if multiple {
                    (labels.title, labels.description)
                } else {
                    (copy.title, copy.description)
                };
                let confirm = if failure.is_some() {
                    tr("Try again")
                } else if multiple {
                    format!("{} ({})", labels.create, selected.len())
                } else {
                    copy.confirm.to_owned()
                };
                (
                    format!("{title} · {}", wizard.source.name),
                    Some(description.to_owned()),
                    v_flex()
                        .min_h_0()
                        .gap_2()
                        .children(error.map(|message| problem(message, cx).flex_shrink_0()))
                        .child(
                            div()
                                .id("profile-name-list")
                                .min_h_0()
                                .max_h(px(384.))
                                .overflow_y_scroll()
                                .child(profiles),
                        )
                        .into_any_element(),
                    vec![
                        Self::cookie_button("profile-name-cancel", Variant::Outline, true, cx)
                            .child(tr("Cancel"))
                            .on_click({
                                let dismiss = dismiss.clone();
                                move |_, window, cx| dismiss(window, cx)
                            })
                            .into_any_element(),
                        Self::cookie_button("create-empty-profile", Variant::Primary, allowed, cx)
                            .child(confirm)
                            .on_click(move |_, _, cx| {
                                view.update(cx, |this, cx| this.copy_profile_names(cx))
                            })
                            .into_any_element(),
                    ],
                )
            }
            WizardStep::Quit => {
                let view = view.clone();
                (
                    format!("Quit {} to import", wizard.source.name),
                    Some(format!(
                        "{} is open, so its cookies can't be read yet. Quit it, then continue.",
                        wizard.source.name
                    )),
                    div().into_any_element(),
                    vec![
                        Self::cookie_button("cookie-import-cancel", Variant::Outline, true, cx)
                            .child(tr("Cancel"))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.browser.wizard = None;
                                        cx.notify();
                                    })
                                }
                            })
                            .into_any_element(),
                        Self::cookie_button(
                            "cookie-import-quit-recheck",
                            Variant::Primary,
                            true,
                            cx,
                        )
                        .child(crate::localization::settings_text("I’ve quit it"))
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| this.recheck_import_source(false, cx))
                        })
                        .into_any_element(),
                    ],
                )
            }
            WizardStep::FullDiskAccess { resume, checked } => {
                let view = view.clone();
                let allow_view = view.clone();
                let continue_view = view.clone();
                let resume_import = *resume == FullDiskResume::Import;
                let granted = wizard.full_disk_access == Some(true);
                let permission = v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(Icons::HardDrive)
                                    .size(px(24.))
                                    .text_color(Tokens::of(cx).muted_foreground),
                            )
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(tr("Full Disk Access")),
                                    )
                                    .child(div().text_xs().text_color(Tokens::of(cx).muted_foreground).child(
                                        format!("Read {}'s cookies for this import.", wizard.source.name),
                                    )),
                            )
                            .child(
                                Self::cookie_button(
                                    "cookie-import-allow",
                                    Variant::Outline,
                                    !wizard.opening_settings,
                                    cx,
                                )
                                    .child(if wizard.opening_settings { crate::localization::settings_text("Opening…") } else { crate::localization::settings_text("Allow") })
                                    .on_click(move |_, _, cx| {
                                        allow_view.update(cx, |this, cx| {
                                            this.open_full_disk_access_settings(cx)
                                        })
                                    }),
                            )
                            .child(div().text_sm().child(if granted { crate::localization::settings_text("Allowed") } else { crate::localization::settings_text("Not allowed") })),
                    )
                    .children(wizard.permission_error.clone().map(|error| {
                        div()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(error)
                    }))
                    .when(!granted, |permission| {
                        permission.child(
                            div()
                                .text_xs()
                                .text_color(Tokens::of(cx).muted_foreground)
                                .child(if *checked {
                                    crate::localization::settings_text("Access is still required. Quit and reopen T3 Code if you just allowed it, then retry the import.")
                                } else {
                                    crate::localization::settings_text("If access doesn't update after you allow it, quit and reopen T3 Code, then retry the import.")
                                }),
                        )
                    });
                (
                    format!("Let T3 Code read {}'s cookies", wizard.source.name),
                    Some(format!(
                        "To import cookies from {}, T3 Code needs Full Disk Access. Turn it on in System Settings, then come back to finish the import. You can revoke it again once the import is done.",
                        wizard.source.name
                    )),
                    permission.into_any_element(),
                    vec![
                        Self::cookie_button("cookie-import-cancel", Variant::Outline, true, cx)
                            .child(tr("Cancel"))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.browser.wizard = None;
                                        cx.notify();
                                    })
                                }
                            })
                            .into_any_element(),
                        Self::cookie_button(
                            "cookie-import-permission-continue",
                            Variant::Primary,
                            !wizard.opening_settings,
                            cx,
                        )
                        .child(tr("Continue"))
                        .on_click(move |_, _, cx| {
                            continue_view.update(cx, |this, cx| {
                                let granted = this
                                    .browser
                                    .wizard
                                    .as_ref()
                                    .and_then(|wizard| wizard.full_disk_access)
                                    == Some(true);
                                if !granted {
                                    this.check_full_disk_access(cx);
                                } else if resume_import {
                                    this.start_cookie_import(cx);
                                } else {
                                    this.recheck_import_source(true, cx);
                                }
                            })
                        })
                        .into_any_element(),
                    ],
                )
            }
            WizardStep::Configure => {
                let mut source_tiles = v_flex().gap_2();
                for (index, profile) in wizard.source.profiles.iter().enumerate() {
                    let selected = wizard.source_profile_directory == profile.directory;
                    let view = view.clone();
                    let directory = profile.directory.clone();
                    source_tiles = source_tiles.child(Self::wizard_tile(
                        ("cookie-import-source", index),
                        format!("cookie-import-source-{index}"),
                        profile.name.clone(),
                        profile.cookie_count.map(Self::cookie_count),
                        selected,
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(wizard) = this.browser.wizard.as_mut() {
                                    wizard.source_profile_directory = directory.clone();
                                    wizard.target_error = None;
                                    cx.notify();
                                }
                            })
                        },
                        cx,
                    ));
                }
                let mut target_tiles = v_flex().gap_2();
                if wizard.can_create_profile {
                    let view = view.clone();
                    target_tiles = target_tiles.child(Self::wizard_tile(
                        "cookie-import-target-new",
                        "cookie-import-target-new".to_owned(),
                        "New profile".to_owned(),
                        Some(crate::localization::settings_text(
                            "Created for these cookies",
                        )),
                        matches!(wizard.target, TargetSelection::New),
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(wizard) = this.browser.wizard.as_mut() {
                                    wizard.select_target(TargetSelection::New);
                                    cx.notify();
                                }
                            })
                        },
                        cx,
                    ));
                }
                for (index, profile) in wizard.target_profiles.iter().enumerate() {
                    let view = view.clone();
                    let profile_id = profile.id.clone();
                    target_tiles = target_tiles.child(Self::wizard_tile(
                        ("cookie-import-target", index),
                        format!("cookie-import-target-{index}"),
                        profile.name.clone(),
                        Some(crate::localization::settings_text("Existing profile")),
                        matches!(&wizard.target, TargetSelection::Existing { profile_id: selected } if selected == &profile.id),
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(wizard) = this.browser.wizard.as_mut() {
                                    wizard.select_target(TargetSelection::Existing {
                                        profile_id: profile_id.clone(),
                                    });
                                    cx.notify();
                                }
                            })
                        },
                        cx,
                    ));
                }
                let feedback = wizard.target_error.clone().or_else(|| {
                    if wizard.target_missing() {
                        Some(
                            crate::localization::settings_text("That profile is no longer available. Choose where to import these cookies."),
                        )
                    } else if wizard.target_uncreatable() {
                        Some(
                            crate::localization::settings_text("You've reached the profile limit. Choose an existing profile to import into."),
                        )
                    } else {
                        None
                    }
                });
                let body = v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .items_start()
                            .gap_4()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Tokens::of(cx).muted_foreground)
                                            .child(crate::localization::key_or_text(
                                                "85ad4f28189b521f",
                                                "From",
                                            )),
                                    )
                                    .child(source_tiles),
                            )
                            .child(
                                div()
                                    .pt_8()
                                    .text_color(Tokens::of(cx).muted_foreground)
                                    .child(Icon::new(Icons::ArrowRight).size(px(16.))),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Tokens::of(cx).muted_foreground)
                                            .child(tr("Into")),
                                    )
                                    .child(target_tiles),
                            ),
                    )
                    .children(feedback.map(|feedback| {
                        div()
                            .text_sm()
                            .text_color(Tokens::of(cx).destructive)
                            .child(feedback)
                    }))
                    .into_any_element();
                (
                    format!("Import from {}", wizard.source.name),
                    Some(format!("Choose which cookies to import for {destination}.")),
                    body,
                    vec![
                        Self::cookie_button("cookie-import-cancel", Variant::Outline, true, cx)
                            .child(tr("Cancel"))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.browser.wizard = None;
                                        cx.notify();
                                    })
                                }
                            })
                            .into_any_element(),
                        Self::cookie_button(
                            "cookie-import-start",
                            Variant::Primary,
                            wizard.can_import(),
                            cx,
                        )
                        .child(tr("Import"))
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| view.update(cx, |this, cx| this.start_cookie_import(cx))
                        })
                        .into_any_element(),
                    ],
                )
            }
            WizardStep::Checking { check } => (
                format!("Checking {}", wizard.source.name),
                Some(match check {
                    Check::FullDiskAccess => {
                        crate::localization::settings_text("Checking Full Disk Access.")
                    }
                    Check::Browser => crate::localization::settings_text(
                        "Checking whether the browser has closed.",
                    ),
                }),
                h_flex()
                    .items_center()
                    .gap_3()
                    .py_2()
                    .child(super::super::devices_panel::widgets::spinner(
                        16.,
                        Tokens::of(cx).muted_foreground,
                    ))
                    .child(
                        div()
                            .text_sm()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(match check {
                                Check::FullDiskAccess => "Checking access…",
                                Check::Browser => "Checking…",
                            }),
                    )
                    .into_any_element(),
                Vec::new(),
            ),
            WizardStep::Importing => (
                crate::localization::settings_text("Importing cookies"),
                Some(crate::localization::settings_text(
                    "This may take a moment.",
                )),
                h_flex()
                    .items_center()
                    .gap_3()
                    .py_2()
                    .child(super::super::devices_panel::widgets::spinner(
                        16.,
                        Tokens::of(cx).muted_foreground,
                    ))
                    .child(
                        div()
                            .text_sm()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(Self::import_progress_label(wizard.progress)),
                    )
                    .into_any_element(),
                Vec::new(),
            ),
            WizardStep::Done {
                imported,
                skipped,
                skipped_domains,
                target_name,
            } => {
                let title = if *imported > 0 {
                    format!(
                        "Imported {imported} {}",
                        if *imported == 1 { "cookie" } else { "cookies" }
                    )
                } else if *skipped > 0 {
                    format!(
                        "Skipped {skipped} {}",
                        if *skipped == 1 { "cookie" } else { "cookies" }
                    )
                } else {
                    crate::localization::settings_text("No cookies found")
                };
                let description = if *imported > 0 {
                    let mut text = format!("Added to {target_name} for {destination}.");
                    if *skipped > 0 {
                        text.push_str(&format!(
                            " {skipped} {} skipped.",
                            if *skipped == 1 { "cookie" } else { "cookies" }
                        ));
                    }
                    text
                } else if *skipped > 0 {
                    format!("No cookies were imported for {destination}.")
                } else {
                    format!("There were no cookies to import for {destination}.")
                };
                let body = if skipped_domains.is_empty() {
                    div().into_any_element()
                } else {
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Tokens::of(cx).muted_foreground)
                                .child(tr("Skipped")),
                        )
                        .child(
                            div()
                                .text_sm()
                                .child(format_skipped_domains(skipped_domains)),
                        )
                        .into_any_element()
                };
                (
                    title,
                    Some(description),
                    body,
                    vec![
                        Self::cookie_button("cookie-import-done", Variant::Primary, true, cx)
                            .child(tr("Done"))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.browser.wizard = None;
                                        cx.notify();
                                    })
                                }
                            })
                            .into_any_element(),
                    ],
                )
            }
            WizardStep::Blocked { reason, message } => {
                let retryable = message.is_none() && reason.retryable();
                let description = message
                    .clone()
                    .unwrap_or_else(|| reason.message().to_owned());
                let mut actions = vec![
                    Self::cookie_button("cookie-import-close", Variant::Outline, true, cx)
                        .child(tr("Close"))
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.browser.wizard = None;
                                    cx.notify();
                                })
                            }
                        })
                        .into_any_element(),
                ];
                if retryable {
                    actions.push(
                        Self::cookie_button("cookie-import-retry", Variant::Primary, true, cx)
                            .child(tr("Try again"))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| this.start_cookie_import(cx))
                                }
                            })
                            .into_any_element(),
                    );
                }
                (
                    format!("Couldn't import from {}", wizard.source.name),
                    Some(description),
                    div().into_any_element(),
                    actions,
                )
            }
        };
        let header = Self::wizard_header_text(title, description, cx);
        let footer = wizard_footer(None, actions);
        if matches!(wizard.step, WizardStep::ProfileName { .. }) {
            return Some(super::super::wizard::wizard_popup_with_scroll_body(
                "profile-name-wizard",
                [header, body, footer],
                dismiss,
                cx,
            ));
        }
        let panel = wizard_panel(body, cx);
        Some(wizard_popup_with_close(
            "cookie-import-wizard",
            [header, panel, footer],
            dismiss,
            wizard.step.can_close(),
            cx,
        ))
    }

    /// The clear and remove confirmations (`AlertDialog`s of `BrowserProfilesSetting`).
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.page != Page::Browser {
            return None;
        }
        if self.browser.wizard.is_some() {
            return self.import_wizard_overlay(window, cx);
        }
        let confirm = self.browser.confirm.clone()?;
        let ctx = self.ctx(cx);
        let busy = self.browser.job.is_some();
        let removal = self.removal_available(&ctx);
        let (run, dismiss) = (cx.entity(), cx.entity());
        let (title, description, action) = if confirm.remove {
            (
                format!("Remove \u{201c}{}\u{201d}?", confirm.name),
                "Its cookies and logins are deleted. Desktop tabs already open in this profile stay open until you close them; server browser tabs close now.",
                if busy {
                    "Removing\u{2026}"
                } else {
                    "Remove profile"
                },
            )
        } else {
            (
                format!(
                    "Clear \u{201c}{}\u{201d}'s cookies and cache?",
                    confirm.name
                ),
                "You are signed out of its sites. Server browser tabs open in this profile close now.",
                if busy {
                    "Clearing\u{2026}"
                } else {
                    "Clear data"
                },
            )
        };
        let mut body: Vec<AnyElement> = Vec::new();
        if confirm.remove && !removal {
            body.push(
                note(
                    crate::localization::settings_text(
                        "Connect to an environment to remove this profile and its data.",
                    ),
                    cx,
                )
                .into_any_element(),
            );
        }
        if let Some(error) = confirm.error.clone() {
            body.push(problem(error, cx).into_any_element());
        }
        Some(confirm_dialog(
            ConfirmSpec::titled("settings-browser-confirm", title, description)
                .destructive()
                .confirm_label(action)
                .busy(busy)
                .confirm_enabled(removal || !confirm.remove)
                .extra(body),
            move |_, cx| run.update(cx, |this, cx| this.run_clear(cx)),
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    if this.browser.job.is_none() {
                        this.browser.confirm = None;
                        cx.notify();
                    }
                })
            },
            window,
            cx,
        ))
    }
}
