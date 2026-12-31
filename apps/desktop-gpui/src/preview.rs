use crate::rpc::Method;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub struct SubscribeBrowser;
impl Method for SubscribeBrowser {
    const TAG: &'static str = "subscribePreviewEvents";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

pub struct ListBrowsers;
impl Method for ListBrowsers {
    const TAG: &'static str = "preview.list";
    type Payload = Value;
    type Success = Value;
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Thread {
    pub environment: String,
    pub id: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Source {
    Browser(String),
    Device { host_id: String, device_id: String },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "_tag")]
pub enum Navigation {
    Idle,
    Loading { title: String, url: Option<PageUrl> },
    Success { title: String, url: Option<PageUrl> },
    LoadFailed { title: String, url: Option<PageUrl> },
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct PageUrl(String);

#[cfg(unix)]
impl PageUrl {
    pub(crate) fn from_url(url: &url::Url) -> Self {
        Self(url.to_string())
    }
    pub(crate) fn validated(&self) -> Option<url::Url> {
        page_url(&self.0)
    }
}

impl std::fmt::Debug for PageUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PageUrl(..)")
    }
}

pub fn page_url(raw: &str) -> Option<url::Url> {
    if raw.trim() != raw || raw.chars().any(char::is_control) {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

impl Navigation {
    fn title(&self) -> Option<&str> {
        match self {
            Self::Idle => None,
            Self::Loading { title, .. }
            | Self::Success { title, .. }
            | Self::LoadFailed { title, .. } => (!title.is_empty()).then_some(title),
        }
    }

    pub fn status(&self) -> &'static str {
        match self {
            Self::Idle => "Waiting for navigation",
            Self::Loading { .. } => "Loading page",
            Self::Success { .. } => "Page loaded",
            Self::LoadFailed { .. } => "Page failed to load",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct RevealRequest {
    id: String,
    force: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Browser {
    thread_id: String,
    tab_id: String,
    runtime: Option<String>,
    reveal: Option<bool>,
    reveal_request: Option<RevealRequest>,
    opener_tab_id: Option<String>,
    nav_status: Navigation,
}

impl Browser {
    fn runtime(&self) -> &str {
        // Only explicit server sessions have a stream. Legacy sessions run on the desktop.
        self.runtime.as_deref().unwrap_or("desktop")
    }

    fn native_preview_supported(&self) -> bool {
        matches!(self.runtime(), "server" | "desktop")
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowserEvent {
    pub thread_id: String,
    pub server_epoch: String,
    pub revision: u64,
    tab_id: String,
    #[serde(flatten)]
    change: BrowserChange,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
enum BrowserChange {
    Opened { snapshot: Browser },
    Navigated { snapshot: Browser },
    Resized { snapshot: Browser },
    Failed { title: String },
    Closed,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowserList {
    pub server_epoch: String,
    pub revision: u64,
    sessions: Vec<Browser>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Device {
    id: String,
    host_id: String,
    name: String,
    #[serde(default)]
    platform: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
struct DeviceSession {
    thread_id: String,
    host_id: String,
    device_id: String,
    opened_at: String,
    #[serde(default)]
    platform: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct DeviceSnapshot {
    devices: Vec<Device>,
    sessions: Vec<DeviceSession>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    BrowserReset,
    BrowserList {
        thread_id: String,
        list: BrowserList,
    },
    BrowserEvent(BrowserEvent),
    Devices(DeviceSnapshot),
    DeviceReset,
}

impl Update {
    pub fn closed_browser(&self) -> Option<(&str, Source)> {
        let Self::BrowserEvent(event) = self else {
            return None;
        };
        matches!(&event.change, BrowserChange::Closed).then(|| {
            (
                event.thread_id.as_str(),
                Source::Browser(event.tab_id.clone()),
            )
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Preview {
    Browser(Browser),
    Device { name: String, platform: String },
}

impl Preview {
    fn label(&self) -> &str {
        match self {
            Self::Browser(browser) => browser.nav_status.title().unwrap_or("Browser"),
            Self::Device { name, .. } => name,
        }
    }

    fn status(&self) -> &'static str {
        match self {
            Self::Browser(browser) => browser.nav_status.status(),
            Self::Device { .. } => "Device session active",
        }
    }
}

struct Tab {
    source: Source,
    preview: Preview,
    listed: bool,
}

#[derive(Default)]
pub struct ThreadPreviews {
    tabs: Vec<Tab>,
    floating: Option<Source>,
}

impl ThreadPreviews {
    pub fn tabs(&self) -> impl Iterator<Item = (&Source, &str)> {
        self.tabs
            .iter()
            .filter(|tab| tab.listed)
            .map(|tab| (&tab.source, tab.preview.label()))
    }

    pub fn metadata(&self, source: &Source) -> Option<(&str, &'static str)> {
        let tab = self.tab(source).filter(|tab| tab.listed)?;
        Some((tab.preview.label(), tab.preview.status()))
    }

    fn tab(&self, source: &Source) -> Option<&Tab> {
        self.tabs.iter().find(|tab| &tab.source == source)
    }

    fn update(&mut self, source: Source, preview: Preview, listed: bool) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.source == source) {
            tab.preview = preview;
            tab.listed |= listed;
        } else {
            self.tabs.push(Tab {
                source,
                preview,
                listed,
            });
        }
    }

    pub fn opener(&self, source: &Source) -> Option<Source> {
        let Preview::Browser(browser) = &self.tab(source)?.preview else {
            return None;
        };
        browser.opener_tab_id.clone().map(Source::Browser)
    }

    pub fn browser_runtime(&self, source: &Source) -> Option<&str> {
        let Preview::Browser(browser) = &self.tab(source)?.preview else {
            return None;
        };
        Some(browser.runtime())
    }

    pub fn desktop_page(&self, source: &Source) -> Option<url::Url> {
        let Preview::Browser(browser) = &self.tab(source)?.preview else {
            return None;
        };
        if browser.runtime() != "desktop" {
            return None;
        }
        match &browser.nav_status {
            Navigation::Idle => None,
            Navigation::Loading { url, .. }
            | Navigation::Success { url, .. }
            | Navigation::LoadFailed { url, .. } => page_url(&url.as_ref()?.0),
        }
    }

    pub fn device_platform(&self, source: &Source) -> Option<&str> {
        let Preview::Device { platform, .. } = &self.tab(source)?.preview else {
            return None;
        };
        Some(platform)
    }

    fn remove(&mut self, source: &Source) {
        let fallback = self.opener(source);
        self.tabs.retain(|tab| &tab.source != source);
        if self.floating.as_ref() == Some(source) {
            self.floating = fallback.filter(|source| self.metadata(source).is_some());
        }
    }

    pub fn floating(&self) -> Option<&Source> {
        self.floating.as_ref()
    }

    pub fn dismiss(&mut self) {
        self.floating = None;
    }

    pub fn dock(&mut self, source: &Source) {
        if self.floating.as_ref() == Some(source) {
            self.dismiss();
        }
    }

    pub fn float_on_close(&mut self, source: &Source) {
        let Some(tab) = self.tab(source).filter(|tab| tab.listed) else {
            return;
        };
        if !matches!(&tab.preview, Preview::Browser(browser) if browser.nav_status == Navigation::Idle)
        {
            self.floating = Some(source.clone());
        }
    }
}

#[derive(Default)]
pub struct State {
    threads: HashMap<Thread, ThreadPreviews>,
    device_baselines: HashMap<String, HashSet<DeviceSession>>,
    browser_revisions: HashMap<Thread, (String, u64)>,
}

impl State {
    pub fn thread(&self, thread: &Thread) -> Option<&ThreadPreviews> {
        self.threads.get(thread)
    }

    pub fn thread_mut(&mut self, thread: &Thread) -> Option<&mut ThreadPreviews> {
        self.threads.get_mut(thread)
    }

    pub(super) fn open_server_reply(
        &mut self,
        thread: &Thread,
        browser: Browser,
    ) -> Option<Source> {
        if browser.thread_id != thread.id
            || browser.runtime() != "server"
            || browser.tab_id.is_empty()
        {
            return None;
        }
        let source = Source::Browser(browser.tab_id.clone());
        let previews = self.threads.entry(thread.clone()).or_default();
        if previews.tab(&source).is_none() {
            previews.update(source.clone(), Preview::Browser(browser), true);
        }
        previews.dock(&source);
        Some(source)
    }

    pub fn apply(
        &mut self,
        environment: &str,
        update: Update,
        auto_show: bool,
        sheet: bool,
        panel_open: impl Fn(&Thread) -> bool,
    ) -> Vec<(Thread, Source)> {
        match update {
            Update::BrowserReset => {
                self.browser_revisions
                    .retain(|thread, _| thread.environment != environment);
                self.reset_sources(environment, |source| matches!(source, Source::Browser(_)));
            }
            Update::BrowserList { thread_id, list } => {
                let thread = Thread {
                    environment: environment.to_owned(),
                    id: thread_id,
                };
                if !self.accept_revision(&thread, &list.server_epoch, list.revision) {
                    return Vec::new();
                }
                let previews = self.threads.entry(thread.clone()).or_default();
                let mut closed: HashSet<_> = previews
                    .tabs
                    .iter()
                    .filter_map(|tab| match &tab.source {
                        Source::Browser(tab_id) => Some(tab_id.clone()),
                        _ => None,
                    })
                    .collect();
                for browser in list.sessions {
                    if browser.thread_id != thread.id || !browser.native_preview_supported() {
                        continue;
                    }
                    closed.remove(&browser.tab_id);
                    let source = Source::Browser(browser.tab_id.clone());
                    let listed = browser.reveal != Some(false);
                    previews.update(source, Preview::Browser(browser), listed);
                }
                for tab_id in closed {
                    previews.remove(&Source::Browser(tab_id));
                }
            }
            Update::BrowserEvent(event) => {
                let thread = Thread {
                    environment: environment.to_owned(),
                    id: event.thread_id,
                };
                if !self.accept_revision(&thread, &event.server_epoch, event.revision) {
                    return Vec::new();
                }
                let previews = self.threads.entry(thread.clone()).or_default();
                let source = Source::Browser(event.tab_id.clone());
                let opened = matches!(&event.change, BrowserChange::Opened { .. });
                match event.change {
                    BrowserChange::Opened { snapshot }
                    | BrowserChange::Navigated { snapshot }
                    | BrowserChange::Resized { snapshot } => {
                        if snapshot.thread_id != thread.id
                            || snapshot.tab_id != event.tab_id
                            || !snapshot.native_preview_supported()
                        {
                            return Vec::new();
                        }
                        let was_listed = previews.metadata(&source).is_some();
                        let previous = previews.tab(&source).and_then(|tab| match &tab.preview {
                            Preview::Browser(browser) => Some(browser),
                            _ => None,
                        });
                        let fresh = snapshot.reveal == Some(true)
                            && match (previous, &snapshot.reveal_request) {
                                (None, _) => opened,
                                (Some(previous), Some(request)) => previous
                                    .reveal_request
                                    .as_ref()
                                    .is_none_or(|previous| previous.id != request.id),
                                _ => false,
                            };
                        let force = snapshot
                            .reveal_request
                            .as_ref()
                            .is_some_and(|request| request.force);
                        let listed = snapshot.reveal != Some(false);
                        previews.update(source.clone(), Preview::Browser(snapshot), listed);
                        if fresh {
                            if force && was_listed {
                                return vec![(thread, source)];
                            }
                            if (force || auto_show) && !(was_listed && panel_open(&thread)) {
                                previews.floating = Some(source);
                            }
                        }
                    }
                    BrowserChange::Failed { title } => {
                        if let Some(tab) = previews.tabs.iter_mut().find(|tab| tab.source == source)
                            && let Preview::Browser(browser) = &mut tab.preview
                        {
                            browser.nav_status = Navigation::LoadFailed { title, url: None };
                        }
                    }
                    BrowserChange::Closed => {
                        previews.remove(&source);
                    }
                }
            }
            Update::Devices(snapshot) => {
                let previous = self.device_baselines.remove(environment);
                let devices: HashMap<_, _> = snapshot
                    .devices
                    .iter()
                    .map(|device| {
                        (
                            (device.host_id.as_str(), device.id.as_str()),
                            (device.name.as_str(), device.platform.as_str()),
                        )
                    })
                    .collect();
                let mut baseline = HashSet::new();
                let mut live = HashSet::new();
                let mut reveal = Vec::new();
                for session in snapshot.sessions {
                    let thread = Thread {
                        environment: environment.to_owned(),
                        id: session.thread_id.clone(),
                    };
                    let source = Source::Device {
                        host_id: session.host_id.clone(),
                        device_id: session.device_id.clone(),
                    };
                    live.insert((thread.clone(), source.clone()));
                    let Some(device) =
                        devices.get(&(session.host_id.as_str(), session.device_id.as_str()))
                    else {
                        continue;
                    };
                    let name = device.0;
                    let platform = if session.platform.is_empty() {
                        device.1
                    } else {
                        session.platform.as_str()
                    };
                    let fresh = previous
                        .as_ref()
                        .is_some_and(|sessions| !sessions.contains(&session))
                        && !sheet;
                    let listed = self
                        .thread(&thread)
                        .is_some_and(|previews| previews.tab(&source).is_some());
                    if fresh || listed {
                        let previews = self.threads.entry(thread.clone()).or_default();
                        previews.update(
                            source.clone(),
                            Preview::Device {
                                name: (*name).to_owned(),
                                platform: platform.to_owned(),
                            },
                            true,
                        );
                        if fresh {
                            if auto_show {
                                previews.floating = Some(source);
                            } else if !listed {
                                reveal.push((thread, source));
                            }
                        }
                    }
                    baseline.insert(session);
                }
                self.device_baselines
                    .insert(environment.to_owned(), baseline);
                self.retain_sources(environment, |thread, source| {
                    !matches!(source, Source::Device { .. })
                        || live.contains(&(thread.clone(), source.clone()))
                });
                return reveal;
            }
            Update::DeviceReset => {
                self.device_baselines.remove(environment);
                self.reset_sources(environment, |source| {
                    matches!(source, Source::Device { .. })
                });
            }
        }
        Vec::new()
    }

    fn reset_sources(&mut self, environment: &str, remove: impl Fn(&Source) -> bool) {
        self.retain_sources(environment, |_, source| !remove(source));
    }

    fn retain_sources(&mut self, environment: &str, keep: impl Fn(&Thread, &Source) -> bool) {
        for (thread, previews) in &mut self.threads {
            if thread.environment == environment {
                previews.tabs.retain(|tab| keep(thread, &tab.source));
                if previews
                    .floating
                    .as_ref()
                    .is_some_and(|source| !keep(thread, source))
                {
                    previews.dismiss();
                }
            }
        }
        self.threads.retain(|_, previews| !previews.tabs.is_empty());
    }

    fn accept_revision(&mut self, thread: &Thread, epoch: &str, revision: u64) -> bool {
        if self
            .browser_revisions
            .get(thread)
            .is_some_and(|(known_epoch, known_revision)| {
                known_epoch != epoch || revision < *known_revision
            })
        {
            return false;
        }
        self.browser_revisions
            .insert(thread.clone(), (epoch.to_owned(), revision));
        true
    }
}
