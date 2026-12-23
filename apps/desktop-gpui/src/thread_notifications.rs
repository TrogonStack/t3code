//! Native thread notification selection, lifecycle gating, and delivery planning.
//!
//! The selectors mirror `ThreadNotificationCoordinator.logic.ts` and the web's shell projection.
//! Platform calls live behind `ThreadNotificationPlatform` so tests can exercise the whole
//! lifecycle with synthetic thread activity and fake effects.

use crate::settings::NotificationMode;
use crate::shell;
use crate::wire::Thread;
use crate::wire::generated::{
    PendingRuntimeRequestKind as RequestKind, ThreadsEntry2LastErrorClass, ThreadsEntry2Status,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const RELEASED_COMPLETION_GRACE_MS: i64 = 5_000;
pub const DEFAULT_NOTIFICATION_DESCRIPTION: &str = "System alerts when a thread finishes, fails, or needs input or approval. Applies to this device while T3 Code is open.";
pub const NOTIFICATION_PERMISSION_WAITING: &str = "Waiting for notification permission...";
pub const NOTIFICATION_PERMISSION_DENIED: &str =
    "Allow notifications in System Settings, then choose this option again.";
pub const NOTIFICATION_PERMISSION_UNAVAILABLE: &str = "Notifications are unavailable right now.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadNotificationKind {
    Input,
    Completion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadAttentionStatus {
    Approval,
    Input,
    Request,
    Failed,
    Limited,
}

impl ThreadAttentionStatus {
    fn key(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Input => "input",
            Self::Request => "request",
            Self::Failed => "failed",
            Self::Limited => "limited",
        }
    }

    fn title(self) -> String {
        let source = match self {
            Self::Approval => "Approval needed",
            Self::Input => "Input needed",
            Self::Request => "Guest request",
            Self::Failed => "Thread failed",
            Self::Limited => "Usage limit reached",
        };
        crate::localization::text(source)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ThreadAttention {
    /// The web's `attention` identity: status and request id, or status and run id.
    pub key: String,
    pub status: ThreadAttentionStatus,
    pub request_id: Option<String>,
    pub occurred_at_ms: Option<i64>,
}

/// One thread as the notification gate needs to see it. This is the native counterpart of
/// `ThreadNotificationObservation` plus the display and read state from `presentThreadShell`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ThreadNotificationActivity {
    pub thread_id: String,
    pub title: String,
    pub attention: Option<ThreadAttention>,
    pub settled: bool,
    pub completed_at_ms: Option<i64>,
    pub background_wake: bool,
    pub stop_requested: bool,
    pub archived: bool,
    pub snoozed: bool,
    pub last_visited_at_ms: Option<i64>,
}

impl ThreadNotificationActivity {
    /// Whether the event this activity would announce was already read in another client.
    pub fn viewed(&self) -> bool {
        let event_at = match &self.attention {
            Some(attention) => attention.occurred_at_ms,
            None => self.completed_at_ms,
        };
        event_at.is_some_and(|event_at| {
            self.last_visited_at_ms
                .is_some_and(|visited_at| event_at <= visited_at)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotificationSettingsSnapshot {
    pub mode: NotificationMode,
    pub in_app: bool,
}

impl NotificationSettingsSnapshot {
    pub fn enabled(self) -> bool {
        self.mode != NotificationMode::Off || self.in_app
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationPermission {
    NotDetermined,
    Granted,
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationPermissionStatus {
    Unknown,
    Available(NotificationPermission),
    Unsupported(String),
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationModeChoice {
    Apply(NotificationMode),
    Request {
        generation: u64,
        mode: NotificationMode,
    },
    Blocked,
}

/// The transient permission state of the General tab. It is deliberately independent of the
/// persisted settings so reset can invalidate an in-flight request without writing user settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationPermissionUi {
    status: NotificationPermissionStatus,
    message: Option<String>,
    requesting: bool,
    generation: u64,
}

impl Default for NotificationPermissionUi {
    fn default() -> Self {
        Self {
            status: NotificationPermissionStatus::Unknown,
            message: None,
            requesting: false,
            generation: 0,
        }
    }
}

impl NotificationPermissionUi {
    #[cfg(test)]
    pub fn status(&self) -> &NotificationPermissionStatus {
        &self.status
    }

    pub fn requesting(&self) -> bool {
        self.requesting
    }

    pub fn choose(
        &mut self,
        mode: NotificationMode,
        capability: Result<(), String>,
    ) -> NotificationModeChoice {
        if !mode.has_desktop_notifications() {
            self.cancel();
            self.message = None;
            self.status = NotificationPermissionStatus::Unknown;
            return NotificationModeChoice::Apply(mode);
        }
        if self.requesting {
            return NotificationModeChoice::Blocked;
        }
        self.message = None;
        if let Err(reason) = capability {
            self.status = NotificationPermissionStatus::Unsupported(reason);
            return NotificationModeChoice::Blocked;
        }
        self.requesting = true;
        self.generation = self.generation.wrapping_add(1);
        NotificationModeChoice::Request {
            generation: self.generation,
            mode,
        }
    }

    /// Returns the mode to persist, if the OS allowed it.
    pub fn finish_request(
        &mut self,
        generation: u64,
        mode: NotificationMode,
        result: Result<NotificationPermission, String>,
    ) -> Option<NotificationMode> {
        if !self.requesting || generation != self.generation {
            return None;
        }
        self.requesting = false;
        match result {
            Ok(NotificationPermission::Granted) => {
                self.status =
                    NotificationPermissionStatus::Available(NotificationPermission::Granted);
                self.message = None;
                Some(mode)
            }
            Ok(NotificationPermission::Denied | NotificationPermission::NotDetermined) => {
                self.status =
                    NotificationPermissionStatus::Available(NotificationPermission::Denied);
                self.message = Some(NOTIFICATION_PERMISSION_DENIED.to_owned());
                None
            }
            Err(error) => {
                self.status = NotificationPermissionStatus::Unavailable(error);
                self.message = Some(NOTIFICATION_PERMISSION_UNAVAILABLE.to_owned());
                None
            }
        }
    }

    pub fn begin_status_refresh(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    pub fn set_permission_result_at(
        &mut self,
        generation: u64,
        result: Result<NotificationPermission, String>,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        let next = match result {
            Ok(permission) => NotificationPermissionStatus::Available(permission),
            Err(error) => NotificationPermissionStatus::Unavailable(error),
        };
        let changed = self.status != next;
        self.status = next;
        self.message = None;
        changed
    }

    pub fn set_unsupported(&mut self, reason: String) {
        self.status = NotificationPermissionStatus::Unsupported(reason);
        self.message = None;
    }

    /// Reset must invalidate any permission request still in flight.
    pub fn reset(&mut self) {
        self.cancel();
        self.status = NotificationPermissionStatus::Unknown;
        self.message = None;
    }

    /// Drops the transient request and any error after a settings write.
    pub fn settings_changed(&mut self) {
        self.cancel();
        self.status = NotificationPermissionStatus::Unknown;
        self.message = None;
    }

    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.requesting = false;
    }

    pub fn description(
        &self,
        _mode: NotificationMode,
        default_description: &str,
        sound_supported: bool,
    ) -> String {
        if self.requesting {
            return crate::localization::text(NOTIFICATION_PERMISSION_WAITING);
        }
        let suffix = sound_supported
            .then_some(crate::localization::text(" Sound only is still available."))
            .unwrap_or_default();
        if let Some(message) = &self.message {
            return format!("{}{suffix}", crate::localization::text(message));
        }
        if _mode.has_notification_sound() && !_mode.has_desktop_notifications() && !sound_supported
        {
            return crate::localization::text(
                "Notification sounds are not available on this platform.",
            );
        }
        match &self.status {
            NotificationPermissionStatus::Unsupported(reason) => {
                format!("{}{suffix}", crate::localization::text(reason))
            }
            NotificationPermissionStatus::Unavailable(_) => {
                format!(
                    "{}{suffix}",
                    crate::localization::text(NOTIFICATION_PERMISSION_UNAVAILABLE)
                )
            }
            NotificationPermissionStatus::Available(NotificationPermission::Denied) => {
                format!(
                    "{}{suffix}",
                    crate::localization::text(NOTIFICATION_PERMISSION_DENIED)
                )
            }
            NotificationPermissionStatus::Unknown | NotificationPermissionStatus::Available(_) => {
                default_description.to_owned()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationTone {
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastNotification {
    pub environment_id: String,
    pub thread_id: String,
    pub title: String,
    pub body: String,
    pub tone: NotificationTone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopNotification {
    /// Stable per environment and thread so a later alert replaces the previous one.
    pub id: String,
    pub environment_id: String,
    pub thread_id: String,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationActivation {
    pub notification_id: String,
    pub environment_id: String,
    pub thread_id: String,
}

pub type NotificationActivationSender = async_channel::Sender<NotificationActivation>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationDelivery {
    Sound(ThreadNotificationKind),
    Toast(ToastNotification),
    Desktop(DesktopNotification),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedNotification {
    pub environment_id: String,
    pub activity: ThreadNotificationActivity,
    pub kind: ThreadNotificationKind,
}

impl ObservedNotification {
    fn title(&self) -> String {
        match self.kind {
            ThreadNotificationKind::Completion => crate::localization::text("Thread completed"),
            ThreadNotificationKind::Input => self.activity.attention.as_ref().map_or_else(
                || crate::localization::text("Input needed"),
                |attention| attention.status.title(),
            ),
        }
    }

    fn tone(&self) -> NotificationTone {
        match self.kind {
            ThreadNotificationKind::Completion => NotificationTone::Success,
            ThreadNotificationKind::Input => match self.activity.attention.as_ref() {
                Some(attention) if attention.status == ThreadAttentionStatus::Failed => {
                    NotificationTone::Error
                }
                _ => NotificationTone::Warning,
            },
        }
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn plan_delivery(
    event: &ObservedNotification,
    settings: NotificationSettingsSnapshot,
    app_active: bool,
    active_thread: Option<&str>,
    platform_supported: bool,
    permission: NotificationPermission,
    sound_supported: bool,
) -> Vec<NotificationDelivery> {
    plan_delivery_for_environment(
        event,
        settings,
        app_active,
        Some(event.environment_id.as_str()),
        active_thread,
        platform_supported,
        permission,
        sound_supported,
    )
}

/// `plan_delivery` with the active thread's environment, so a linked environment's thread with
/// the same id as the selected primary thread is still announced.
#[allow(clippy::too_many_arguments)]
pub fn plan_delivery_for_environment(
    event: &ObservedNotification,
    settings: NotificationSettingsSnapshot,
    app_active: bool,
    active_environment: Option<&str>,
    active_thread: Option<&str>,
    platform_supported: bool,
    permission: NotificationPermission,
    sound_supported: bool,
) -> Vec<NotificationDelivery> {
    let mut deliveries = Vec::new();
    if settings.mode.has_notification_sound() && sound_supported {
        deliveries.push(NotificationDelivery::Sound(event.kind));
    }
    let active = active_environment == Some(event.environment_id.as_str())
        && active_thread == Some(event.activity.thread_id.as_str());
    if app_active {
        if settings.in_app && !active {
            deliveries.push(NotificationDelivery::Toast(ToastNotification {
                environment_id: event.environment_id.clone(),
                thread_id: event.activity.thread_id.clone(),
                title: event.title(),
                body: event.activity.title.clone(),
                tone: event.tone(),
            }));
        }
    } else if settings.mode.has_desktop_notifications()
        && platform_supported
        && permission == NotificationPermission::Granted
    {
        let id = format!("{}:{}", event.environment_id, event.activity.thread_id);
        deliveries.push(NotificationDelivery::Desktop(DesktopNotification {
            id,
            environment_id: event.environment_id.clone(),
            thread_id: event.activity.thread_id.clone(),
            title: event.title(),
            body: event.activity.title.clone(),
        }));
    }
    deliveries
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GateOptions {
    archived: bool,
    quiet: bool,
    snoozed: bool,
    viewed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Release {
    at: i64,
    due_at: i64,
    paused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateEvent {
    pub environment_id: String,
    pub thread_id: String,
    pub kind: ThreadNotificationKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GateOutput {
    pub events: Vec<GateEvent>,
    pub wake_at_ms: Option<i64>,
}

/// The web's `createThreadNotificationGate`, with an explicit clock for synthetic lifecycle tests.
#[derive(Default)]
pub struct ThreadNotificationGate {
    handled: HashMap<(String, String), i64>,
    attended: HashMap<(String, String), HashSet<String>>,
    releases: HashMap<(String, String), Release>,
}

impl ThreadNotificationGate {
    pub fn observe(
        &mut self,
        environment_id: &str,
        prior: Option<&ThreadNotificationActivity>,
        next: &ThreadNotificationActivity,
        now_ms: i64,
    ) -> GateOutput {
        let key = (environment_id.to_owned(), next.thread_id.clone());
        let options = GateOptions {
            archived: next.archived,
            quiet: next.stop_requested,
            snoozed: next.snoozed,
            viewed: next.viewed(),
        };
        let mut output = GateOutput::default();
        let pending = self.releases.get(&key).cloned();
        let silenced = options.archived || options.quiet || options.snoozed || options.viewed;
        if let Some(pending) = pending
            && Some(pending.at) == next.completed_at_ms
            && !silenced
        {
            let release = if pending.paused {
                let release = Release {
                    at: pending.at,
                    due_at: now_ms.saturating_add(RELEASED_COMPLETION_GRACE_MS),
                    paused: false,
                };
                self.releases.insert(key.clone(), release.clone());
                release
            } else {
                pending
            };
            output.wake_at_ms = Some(release.due_at);
            return output;
        }
        self.cancel(&key);

        if prior.is_none() || silenced {
            self.skip(&key, next.completed_at_ms);
        }
        let fresh = self.attend(&key, prior, next);
        if prior.is_none() || options.archived || options.viewed {
            return output;
        }
        if fresh {
            output.events.push(GateEvent {
                environment_id: environment_id.to_owned(),
                thread_id: next.thread_id.clone(),
                kind: ThreadNotificationKind::Input,
            });
            return output;
        }
        let Some(at) = next.completed_at_ms else {
            return output;
        };
        if !next.settled || at <= self.handled.get(&key).copied().unwrap_or(i64::MIN) {
            return output;
        }
        if next.background_wake {
            let due_at = now_ms.saturating_add(RELEASED_COMPLETION_GRACE_MS);
            self.releases.insert(
                key,
                Release {
                    at,
                    due_at,
                    paused: false,
                },
            );
            output.wake_at_ms = Some(due_at);
            return output;
        }
        self.handled.insert(key.clone(), at);
        output.events.push(GateEvent {
            environment_id: environment_id.to_owned(),
            thread_id: next.thread_id.clone(),
            kind: ThreadNotificationKind::Completion,
        });
        output
    }

    pub fn poll(&mut self, now_ms: i64) -> GateOutput {
        let mut output = GateOutput::default();
        let mut due: Vec<_> = self
            .releases
            .iter()
            .filter(|(_, release)| !release.paused && release.due_at <= now_ms)
            .map(|(key, release)| (key.clone(), release.at))
            .collect();
        due.sort();
        for (key, at) in due {
            self.releases.remove(&key);
            self.handled.insert(key.clone(), at);
            output.events.push(GateEvent {
                environment_id: key.0,
                thread_id: key.1,
                kind: ThreadNotificationKind::Completion,
            });
        }
        output.wake_at_ms = self.next_wake_at();
        output
    }

    pub fn pause(&mut self) {
        for release in self.releases.values_mut() {
            release.paused = true;
        }
    }

    pub fn pause_environment(&mut self, environment_id: &str) {
        for (key, release) in &mut self.releases {
            if key.0 == environment_id {
                release.paused = true;
            }
        }
    }

    pub fn retain(&mut self, keys: &HashSet<(String, String)>) {
        self.handled.retain(|key, _| keys.contains(key));
        self.releases.retain(|key, _| keys.contains(key));
        self.attended.retain(|key, _| keys.contains(key));
    }

    pub fn clear(&mut self) {
        self.handled.clear();
        self.attended.clear();
        self.releases.clear();
    }

    pub fn clear_environment(&mut self, environment_id: &str) {
        self.handled.retain(|key, _| key.0 != environment_id);
        self.attended.retain(|key, _| key.0 != environment_id);
        self.releases.retain(|key, _| key.0 != environment_id);
    }

    fn skip(&mut self, key: &(String, String), at: Option<i64>) {
        if let Some(at) = at
            && at > self.handled.get(key).copied().unwrap_or(i64::MIN)
        {
            self.handled.insert(key.clone(), at);
        }
    }

    fn cancel(&mut self, key: &(String, String)) {
        self.releases.remove(key);
    }

    fn attend(
        &mut self,
        key: &(String, String),
        prior: Option<&ThreadNotificationActivity>,
        next: &ThreadNotificationActivity,
    ) -> bool {
        let Some(attention) = &next.attention else {
            self.attended.remove(key);
            return false;
        };
        if attention.request_id.is_none() {
            return prior
                .and_then(|prior| prior.attention.as_ref())
                .is_none_or(|prior| prior.key != attention.key);
        }
        let seen = self.attended.entry(key.clone()).or_default();
        if seen.contains(&attention.key) {
            return false;
        }
        seen.insert(attention.key.clone());
        true
    }

    fn next_wake_at(&self) -> Option<i64> {
        self.releases
            .values()
            .filter(|release| !release.paused)
            .map(|release| release.due_at)
            .min()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoordinatorOutput {
    pub events: Vec<ObservedNotification>,
    pub wake_at_ms: Option<i64>,
}

/// Watches each environment's shell snapshots. The first snapshot of an environment after
/// start, settings re-enable, or reconnect is a silent baseline.
pub struct ThreadNotificationCoordinator {
    settings: NotificationSettingsSnapshot,
    previous: HashMap<(String, String), ThreadNotificationActivity>,
    gate: ThreadNotificationGate,
    initialized: HashSet<String>,
    needs_baseline: HashSet<String>,
}

impl ThreadNotificationCoordinator {
    pub fn new(settings: NotificationSettingsSnapshot) -> Self {
        Self {
            settings,
            previous: HashMap::new(),
            gate: ThreadNotificationGate::default(),
            initialized: HashSet::new(),
            needs_baseline: HashSet::new(),
        }
    }

    pub fn set_settings(&mut self, settings: NotificationSettingsSnapshot) {
        if self.settings == settings {
            return;
        }
        let was_enabled = self.settings.enabled();
        self.settings = settings;
        if was_enabled != settings.enabled() {
            self.needs_baseline.extend(self.initialized.iter().cloned());
            self.gate.clear();
        }
        if !settings.enabled() {
            self.initialized.clear();
            self.needs_baseline.clear();
            self.previous.clear();
            self.gate.clear();
        }
    }

    pub fn disconnect(&mut self) {
        self.needs_baseline.extend(self.initialized.iter().cloned());
        self.gate.pause();
    }

    /// Silences one environment after its connection drops or its read permission is lost.
    pub fn disconnect_environment(&mut self, environment_id: &str) {
        self.needs_baseline.insert(environment_id.to_owned());
        self.gate.pause_environment(environment_id);
    }

    pub fn observe(
        &mut self,
        environment_id: &str,
        activities: &[ThreadNotificationActivity],
        now_ms: i64,
    ) -> CoordinatorOutput {
        if !self.settings.enabled() {
            self.initialized.clear();
            self.needs_baseline.clear();
            self.previous.clear();
            self.gate.clear();
            return CoordinatorOutput {
                events: Vec::new(),
                wake_at_ms: None,
            };
        }
        let baseline = !self.initialized.contains(environment_id)
            || self.needs_baseline.contains(environment_id);
        if baseline {
            self.gate.clear_environment(environment_id);
        }
        let mut next = HashMap::new();
        let mut output = CoordinatorOutput {
            events: Vec::new(),
            wake_at_ms: None,
        };
        for activity in activities {
            let key = (environment_id.to_owned(), activity.thread_id.clone());
            let prior = self.previous.get(&key);
            let unchanged = prior == Some(activity);
            if !baseline && unchanged {
                next.insert(key, activity.clone());
                continue;
            }
            let gate = self.gate.observe(
                environment_id,
                if baseline { None } else { prior },
                activity,
                now_ms,
            );
            if !baseline {
                output
                    .events
                    .extend(gate.events.into_iter().map(|event| ObservedNotification {
                        environment_id: event.environment_id,
                        activity: activity.clone(),
                        kind: event.kind,
                    }));
            }
            output.wake_at_ms = output.wake_at_ms.max(gate.wake_at_ms);
            next.insert(key, activity.clone());
        }
        self.previous
            .retain(|(environment, _), _| environment != environment_id);
        self.previous.extend(next);
        self.gate.retain(
            &self
                .previous
                .keys()
                .cloned()
                .collect::<HashSet<(String, String)>>(),
        );
        if !baseline {
            output.wake_at_ms = self.gate.next_wake_at();
        }
        if baseline {
            self.initialized.insert(environment_id.to_owned());
            self.needs_baseline.remove(environment_id);
            output.events.clear();
            output.wake_at_ms = None;
        }
        output
    }

    pub fn poll(&mut self, now_ms: i64) -> CoordinatorOutput {
        if !self.settings.enabled() {
            return CoordinatorOutput {
                events: Vec::new(),
                wake_at_ms: None,
            };
        }
        let output = self.gate.poll(now_ms);
        CoordinatorOutput {
            events: output
                .events
                .into_iter()
                .filter_map(|event| {
                    let activity = self
                        .previous
                        .get(&(event.environment_id.clone(), event.thread_id.clone()))?
                        .clone();
                    Some(ObservedNotification {
                        environment_id: event.environment_id,
                        activity,
                        kind: event.kind,
                    })
                })
                .collect(),
            wake_at_ms: output.wake_at_ms,
        }
    }
}

pub trait ThreadNotificationPlatform: Send + Sync {
    fn capability(&self) -> Result<(), String>;
    fn permission(&self) -> Result<NotificationPermission, String>;
    fn request_permission(&self) -> Result<NotificationPermission, String>;
    fn deliver(
        &self,
        notification: &DesktopNotification,
        activation: NotificationActivationSender,
    ) -> Result<(), String>;
    fn play_sound(&self, kind: ThreadNotificationKind) -> Result<(), String>;
    fn sound_supported(&self) -> bool;
    fn badge_supported(&self) -> bool;
    fn set_badge(&self, count: usize) -> Result<(), String>;
}

pub type SharedThreadNotificationPlatform = std::sync::Arc<dyn ThreadNotificationPlatform>;

#[cfg(target_os = "macos")]
struct MacNotifications;

#[cfg(target_os = "macos")]
impl ThreadNotificationPlatform for MacNotifications {
    fn capability(&self) -> Result<(), String> {
        mac_usernotifications::check_bundle().map_err(|error| error.to_string())
    }

    fn permission(&self) -> Result<NotificationPermission, String> {
        use mac_usernotifications::AuthorizationStatus;
        let settings = mac_usernotifications::blocking::get_notification_settings()
            .map_err(|error| error.to_string())?;
        Ok(match settings.authorization_status {
            AuthorizationStatus::Authorized
            | AuthorizationStatus::Provisional
            | AuthorizationStatus::Ephemeral => NotificationPermission::Granted,
            AuthorizationStatus::Denied => NotificationPermission::Denied,
            AuthorizationStatus::NotDetermined | AuthorizationStatus::Unknown => {
                NotificationPermission::NotDetermined
            }
        })
    }

    fn request_permission(&self) -> Result<NotificationPermission, String> {
        let granted =
            mac_usernotifications::blocking::request_auth().map_err(|error| error.to_string())?;
        Ok(if granted {
            NotificationPermission::Granted
        } else {
            NotificationPermission::Denied
        })
    }

    fn deliver(
        &self,
        notification: &DesktopNotification,
        activation: NotificationActivationSender,
    ) -> Result<(), String> {
        let handle = mac_usernotifications::Notification::new()
            .id(&notification.id)
            .thread_id(&notification.id)
            .title(&notification.title)
            .message(&notification.body)
            .send_blocking()
            .map_err(|error| error.to_string())?;
        let clicked = NotificationActivation {
            notification_id: notification.id.clone(),
            environment_id: notification.environment_id.clone(),
            thread_id: notification.thread_id.clone(),
        };
        std::thread::Builder::new()
            .name("t3-notification-response".to_owned())
            .spawn(move || {
                let response = mac_usernotifications::block_on(handle.response());
                if response.is_ok_and(|response| response.is_default_action()) {
                    let _ = activation.try_send(clicked);
                }
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn play_sound(&self, kind: ThreadNotificationKind) -> Result<(), String> {
        crate::notification_sound::play(kind).map_err(|error| error.to_string())
    }

    fn sound_supported(&self) -> bool {
        true
    }

    fn badge_supported(&self) -> bool {
        use objc2_foundation::NSProcessInfo;
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(
            objc2_foundation::NSOperatingSystemVersion {
                majorVersion: 13,
                minorVersion: 0,
                patchVersion: 0,
            },
        )
    }

    fn set_badge(&self, count: usize) -> Result<(), String> {
        use objc2_foundation::NSProcessInfo;
        if !NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(
            objc2_foundation::NSOperatingSystemVersion {
                majorVersion: 13,
                minorVersion: 0,
                patchVersion: 0,
            },
        ) {
            return Err("Dock badges require macOS 13 or later.".to_owned());
        }
        let count = count.min(i32::MAX as usize) as objc2_foundation::NSInteger;
        objc2_user_notifications::UNUserNotificationCenter::currentNotificationCenter()
            .setBadgeCount_withCompletionHandler(count, None);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
struct LinuxNotifications;

#[cfg(target_os = "linux")]
impl ThreadNotificationPlatform for LinuxNotifications {
    fn capability(&self) -> Result<(), String> {
        Ok(())
    }

    fn permission(&self) -> Result<NotificationPermission, String> {
        // Freedesktop notifications have no runtime permission prompt.
        Ok(NotificationPermission::Granted)
    }

    fn request_permission(&self) -> Result<NotificationPermission, String> {
        Ok(NotificationPermission::Granted)
    }

    fn deliver(
        &self,
        notification: &DesktopNotification,
        activation: NotificationActivationSender,
    ) -> Result<(), String> {
        let handle = notify_rust::Notification::new()
            .appname("T3 Code")
            .summary(&notification.title)
            .body(&notification.body)
            .action("default", &crate::localization::text("Open thread"))
            .show()
            .map_err(|error| error.to_string())?;
        let clicked = NotificationActivation {
            notification_id: notification.id.clone(),
            environment_id: notification.environment_id.clone(),
            thread_id: notification.thread_id.clone(),
        };
        std::thread::Builder::new()
            .name("t3-notification-response".to_owned())
            .spawn(move || {
                let _ = handle.wait_for_action(|action| {
                    if action == "default" {
                        let _ = activation.try_send(clicked.clone());
                    }
                });
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn play_sound(&self, kind: ThreadNotificationKind) -> Result<(), String> {
        crate::notification_sound::play(kind).map_err(|error| error.to_string())
    }

    fn sound_supported(&self) -> bool {
        true
    }

    fn badge_supported(&self) -> bool {
        false
    }

    fn set_badge(&self, _count: usize) -> Result<(), String> {
        Err("Dock badges are not available on this platform.".to_owned())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
struct UnsupportedNotifications;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl ThreadNotificationPlatform for UnsupportedNotifications {
    fn capability(&self) -> Result<(), String> {
        Err("Desktop notifications are not available on this platform.".to_owned())
    }

    fn permission(&self) -> Result<NotificationPermission, String> {
        Err("Desktop notifications are not available on this platform.".to_owned())
    }

    fn request_permission(&self) -> Result<NotificationPermission, String> {
        self.permission()
    }

    fn deliver(
        &self,
        _notification: &DesktopNotification,
        _activation: NotificationActivationSender,
    ) -> Result<(), String> {
        Err("Desktop notifications are not available on this platform.".to_owned())
    }

    fn play_sound(&self, _kind: ThreadNotificationKind) -> Result<(), String> {
        Err("Notification sounds are not available on this platform.".to_owned())
    }

    fn sound_supported(&self) -> bool {
        false
    }

    fn badge_supported(&self) -> bool {
        false
    }

    fn set_badge(&self, _count: usize) -> Result<(), String> {
        Err("Dock badges are not available on this platform.".to_owned())
    }
}

pub fn platform() -> SharedThreadNotificationPlatform {
    #[cfg(target_os = "macos")]
    {
        std::sync::Arc::new(MacNotifications)
    }
    #[cfg(target_os = "linux")]
    {
        std::sync::Arc::new(LinuxNotifications)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        std::sync::Arc::new(UnsupportedNotifications)
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(crate) struct MockNotificationPlatform {
        capability: Mutex<Result<(), String>>,
        permission_script: Mutex<VecDeque<Result<NotificationPermission, String>>>,
        permission_calls: AtomicUsize,
        deliveries: Mutex<Vec<DesktopNotification>>,
        delivery_result: Mutex<Result<(), String>>,
        activation: Mutex<Option<NotificationActivationSender>>,
        badges: Mutex<Vec<usize>>,
        badge_supported: bool,
    }

    impl Default for MockNotificationPlatform {
        fn default() -> Self {
            Self {
                capability: Mutex::new(Ok(())),
                permission_script: Mutex::new(VecDeque::new()),
                permission_calls: AtomicUsize::new(0),
                deliveries: Mutex::new(Vec::new()),
                delivery_result: Mutex::new(Ok(())),
                activation: Mutex::new(None),
                badges: Mutex::new(Vec::new()),
                badge_supported: true,
            }
        }
    }

    impl MockNotificationPlatform {
        pub(crate) fn new() -> Self {
            Self::default()
        }

        pub(crate) fn permission_calls(&self) -> usize {
            self.permission_calls.load(Ordering::SeqCst)
        }

        pub(crate) fn set_permission_script(
            &self,
            script: impl IntoIterator<Item = Result<NotificationPermission, String>>,
        ) {
            *self.permission_script.lock().expect("permission script") =
                script.into_iter().collect();
        }

        pub(crate) fn deliveries(&self) -> Vec<DesktopNotification> {
            self.deliveries.lock().expect("deliveries").clone()
        }

        pub(crate) fn badges(&self) -> Vec<usize> {
            self.badges.lock().expect("badges").clone()
        }

        pub(crate) fn activate(&self, notification_id: &str) {
            let activation = self.activation.lock().expect("activation").clone();
            let notification = self
                .deliveries
                .lock()
                .expect("deliveries")
                .iter()
                .find(|notification| notification.id == notification_id)
                .cloned();
            if let (Some(activation), Some(notification)) = (activation, notification) {
                let _ = activation.try_send(NotificationActivation {
                    notification_id: notification_id.to_owned(),
                    environment_id: notification.environment_id,
                    thread_id: notification.thread_id,
                });
            }
        }
    }

    impl ThreadNotificationPlatform for MockNotificationPlatform {
        fn capability(&self) -> Result<(), String> {
            self.capability.lock().expect("capability").clone()
        }

        fn permission(&self) -> Result<NotificationPermission, String> {
            self.permission_calls.fetch_add(1, Ordering::SeqCst);
            if let Some(result) = self
                .permission_script
                .lock()
                .expect("permission script")
                .pop_front()
            {
                return result;
            }
            Ok(NotificationPermission::Granted)
        }

        fn request_permission(&self) -> Result<NotificationPermission, String> {
            self.permission()
        }

        fn deliver(
            &self,
            notification: &DesktopNotification,
            activation: NotificationActivationSender,
        ) -> Result<(), String> {
            self.deliveries
                .lock()
                .expect("deliveries")
                .push(notification.clone());
            *self.activation.lock().expect("activation") = Some(activation);
            self.delivery_result
                .lock()
                .expect("delivery result")
                .clone()
        }

        fn play_sound(&self, _kind: ThreadNotificationKind) -> Result<(), String> {
            Ok(())
        }

        fn sound_supported(&self) -> bool {
            true
        }

        fn badge_supported(&self) -> bool {
            self.badge_supported
        }

        fn set_badge(&self, count: usize) -> Result<(), String> {
            self.badges.lock().expect("badges").push(count);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const SNAPSHOT: &str = include_str!("../tests/fixtures/shell-snapshot.json");
    const NOW: i64 = 1_782_000_000_000;

    fn timestamp(text: &str) -> i64 {
        shell::timestamp_ms(text).expect("timestamp")
    }

    fn thread(edit: impl FnOnce(&mut Value)) -> Thread {
        let mut value: Value = serde_json::from_str(SNAPSHOT).expect("fixture");
        let mut thread = value["snapshot"]["threads"][0].take();
        edit(&mut thread);
        serde_json::from_value(thread).expect("thread decodes")
    }

    fn completed_thread(id: &str, completed_at: &str) -> Thread {
        thread(|thread| {
            thread["id"] = id.into();
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "completed".into();
            thread["latestRunCompletedAt"] = completed_at.into();
            thread["updatedAt"] = completed_at.into();
        })
    }

    fn activity(thread_id: &str) -> ThreadNotificationActivity {
        ThreadNotificationActivity {
            thread_id: thread_id.to_owned(),
            title: format!("Thread {thread_id}"),
            attention: None,
            settled: false,
            completed_at_ms: None,
            background_wake: false,
            stop_requested: false,
            archived: false,
            snoozed: false,
            last_visited_at_ms: None,
        }
    }

    fn working(thread_id: &str) -> ThreadNotificationActivity {
        activity(thread_id)
    }

    fn completed(thread_id: &str, at: i64) -> ThreadNotificationActivity {
        ThreadNotificationActivity {
            settled: true,
            completed_at_ms: Some(at),
            ..activity(thread_id)
        }
    }

    fn attention(
        thread_id: &str,
        key: &str,
        status: ThreadAttentionStatus,
        request_id: Option<&str>,
        occurred_at_ms: i64,
    ) -> ThreadNotificationActivity {
        ThreadNotificationActivity {
            attention: Some(ThreadAttention {
                key: key.to_owned(),
                status,
                request_id: request_id.map(str::to_owned),
                occurred_at_ms: Some(occurred_at_ms),
            }),
            ..activity(thread_id)
        }
    }

    fn settings(mode: NotificationMode, in_app: bool) -> NotificationSettingsSnapshot {
        NotificationSettingsSnapshot { mode, in_app }
    }

    fn coordinator(mode: NotificationMode) -> ThreadNotificationCoordinator {
        ThreadNotificationCoordinator::new(settings(mode, false))
    }

    fn observe(
        coordinator: &mut ThreadNotificationCoordinator,
        activities: &[ThreadNotificationActivity],
        now_ms: i64,
    ) -> CoordinatorOutput {
        coordinator.observe("env", activities, now_ms)
    }

    fn event(activity: ThreadNotificationActivity) -> ObservedNotification {
        ObservedNotification {
            environment_id: "env".to_owned(),
            activity,
            kind: ThreadNotificationKind::Completion,
        }
    }

    #[test]
    fn selector_reads_a_completed_run() {
        let completed_at = "2026-06-20T00:10:00.000Z";
        let activity = select_activity(&completed_thread("thread-1", completed_at), NOW).unwrap();
        assert_eq!(activity.thread_id, "thread-1");
        assert_eq!(activity.title, "Thread");
        assert_eq!(activity.completed_at_ms, Some(timestamp(completed_at)));
        assert!(activity.settled);
        assert!(activity.attention.is_none());
        assert!(!activity.viewed());
    }

    #[test]
    fn selector_reads_request_identity_and_attention_status() {
        let approval = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "running".into();
            thread["pendingRuntimeRequest"] = json!({
                "id": "req-1",
                "kind": "permission",
                "createdAt": "2026-06-20T00:05:00.000Z"
            });
        });
        let activity = select_activity(&approval, NOW).unwrap();
        let attention = activity.attention.unwrap();
        assert_eq!(attention.status, ThreadAttentionStatus::Approval);
        assert_eq!(attention.key, "approval:req-1");
        assert_eq!(attention.request_id.as_deref(), Some("req-1"));
        assert_eq!(
            attention.occurred_at_ms,
            Some(timestamp("2026-06-20T00:05:00.000Z"))
        );

        let input = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "running".into();
            thread["pendingRuntimeRequest"] = json!({
                "id": "req-2",
                "kind": "user_input",
                "createdAt": "2026-06-20T00:06:00.000Z"
            });
        });
        let attention = select_activity(&input, NOW).unwrap().attention.unwrap();
        assert_eq!(attention.status, ThreadAttentionStatus::Input);
        assert_eq!(attention.key, "input:req-2");
    }

    #[test]
    fn selector_prefers_requests_then_guest_and_background_waits() {
        let guest = thread(|thread| {
            thread["status"] = "running".into();
            thread["pendingGuestMessageCount"] = 1.into();
        });
        let attention = select_activity(&guest, NOW).unwrap().attention.unwrap();
        assert_eq!(attention.status, ThreadAttentionStatus::Request);
        assert!(attention.request_id.is_none());

        let wait = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "completed".into();
            thread["latestRunCompletedAt"] = "2026-06-20T00:10:00.000Z".into();
            thread["pendingBackgroundTasks"] = json!([{
                "kind": "subagent",
                "taskId": "task-1",
                "needsUserAction": true,
                "needsUserActionAt": "2026-06-20T00:11:00.000Z"
            }]);
        });
        let activity = select_activity(&wait, NOW).unwrap();
        let attention = activity.attention.unwrap();
        assert_eq!(attention.status, ThreadAttentionStatus::Input);
        assert_eq!(
            attention.occurred_at_ms,
            Some(timestamp("2026-06-20T00:11:00.000Z"))
        );
        assert!(!activity.settled, "the runtime parks at idle for the wait");
    }

    #[test]
    fn selector_maps_failed_and_limited_runs() {
        let failed = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "failed".into();
            thread["latestRunCompletedAt"] = "2026-06-20T00:10:00.000Z".into();
        });
        let attention = select_activity(&failed, NOW).unwrap().attention.unwrap();
        assert_eq!(attention.status, ThreadAttentionStatus::Failed);
        assert_eq!(attention.key, "run-1:failed");

        let limited = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "failed".into();
            thread["lastErrorClass"] = "usage_limit".into();
            thread["latestRunCompletedAt"] = "2026-06-20T00:10:00.000Z".into();
        });
        let attention = select_activity(&limited, NOW).unwrap().attention.unwrap();
        assert_eq!(attention.status, ThreadAttentionStatus::Limited);
        assert_eq!(attention.key, "run-1:limited");
    }

    #[test]
    fn selector_holds_monitor_wake_completions_but_not_pull_request_watches() {
        let monitor = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "completed".into();
            thread["latestRunCompletedAt"] = "2026-06-20T00:10:00.000Z".into();
            thread["latestRunBackgroundWake"] = true.into();
            thread["pendingBackgroundTasks"] = json!([{
                "kind": "monitor",
                "taskId": "monitor-1"
            }]);
        });
        let activity = select_activity(&monitor, NOW).unwrap();
        assert!(activity.background_wake);
        assert!(!activity.settled);
        assert_eq!(activity.completed_at_ms, None);

        let watch = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "completed".into();
            thread["latestRunCompletedAt"] = "2026-06-20T00:10:00.000Z".into();
            thread["latestRunBackgroundWake"] = true.into();
            thread["pendingBackgroundTasks"] = json!([{
                "kind": "monitor",
                "taskId": "pull-request-watch:1"
            }]);
        });
        let activity = select_activity(&watch, NOW).unwrap();
        assert!(activity.settled);
        assert_eq!(
            activity.completed_at_ms,
            Some(timestamp("2026-06-20T00:10:00.000Z"))
        );
    }

    #[test]
    fn selector_snooze_keeps_completions_that_landed_during_it_quiet() {
        let during = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "completed".into();
            thread["latestRunCompletedAt"] = "2026-06-20T00:30:00.000Z".into();
            thread["snoozedAt"] = "2026-06-20T00:20:00.000Z".into();
            thread["snoozedUntil"] = "2026-06-20T00:50:00.000Z".into();
        });
        let activity = select_activity(&during, NOW).unwrap();
        assert!(activity.snoozed);

        let before = thread(|thread| {
            thread["latestRunId"] = "run-1".into();
            thread["status"] = "completed".into();
            thread["latestRunCompletedAt"] = "2026-06-20T00:10:00.000Z".into();
            thread["snoozedAt"] = "2026-06-20T00:20:00.000Z".into();
            thread["snoozedUntil"] = "2026-06-20T00:50:00.000Z".into();
        });
        assert!(!select_activity(&before, NOW).unwrap().snoozed);
    }

    #[test]
    fn unseen_completion_uses_the_run_and_visit_watermarks() {
        let mut thread = completed_thread("thread-1", "2026-06-20T00:10:00.000Z");
        assert!(!has_unseen_completion(&thread));

        thread.last_visited_at = Some("2026-06-20T00:09:59.999Z".into());
        assert!(has_unseen_completion(&thread));

        thread.last_visited_at = Some("2026-06-20T00:10:00.000Z".into());
        assert!(!has_unseen_completion(&thread));

        thread.last_visited_at = Some("2026-06-20T00:09:00.000Z".into());
        thread.status = ThreadsEntry2Status::Interrupted;
        assert!(!has_unseen_completion(&thread));

        thread.status = ThreadsEntry2Status::Completed;
        thread.latest_run_completed_at = None;
        assert!(!has_unseen_completion(&thread));
    }

    #[test]
    fn selector_excludes_subagents_and_side_chats() {
        let subagent = thread(|thread| {
            thread["lineage"] = json!({
                "parentThreadId": "parent",
                "relationshipToParent": "subagent",
                "rootThreadId": "parent"
            });
        });
        assert!(select_activity(&subagent, NOW).is_none());

        let side_chat = thread(|thread| {
            thread["lineage"] = json!({
                "parentThreadId": "parent",
                "relationshipToParent": null,
                "rootThreadId": "parent",
                "sideChat": true
            });
        });
        assert!(select_activity(&side_chat, NOW).is_none());
    }

    #[test]
    fn activity_viewed_compares_the_current_event_with_last_visit() {
        let mut completion = completed("thread", 100);
        assert!(!completion.viewed());
        completion.last_visited_at_ms = Some(99);
        assert!(!completion.viewed());
        completion.last_visited_at_ms = Some(100);
        assert!(completion.viewed());

        let mut request = attention(
            "thread",
            "input:req",
            ThreadAttentionStatus::Input,
            Some("req"),
            200,
        );
        request.last_visited_at_ms = Some(200);
        assert!(request.viewed());
        request.last_visited_at_ms = Some(199);
        assert!(!request.viewed());
    }

    #[test]
    fn lifecycle_first_snapshot_is_a_silent_baseline() {
        let mut coordinator = coordinator(NotificationMode::Notifications);
        let output = observe(&mut coordinator, &[working("a"), completed("b", 100)], NOW);
        assert!(output.events.is_empty());
        assert_eq!(output.wake_at_ms, None);

        let output = observe(&mut coordinator, &[working("a"), completed("b", 100)], NOW);
        assert!(output.events.is_empty());

        let output = observe(
            &mut coordinator,
            &[completed("a", 200), completed("b", 100)],
            NOW,
        );
        assert_eq!(output.events.len(), 1);
        assert_eq!(output.events[0].activity.thread_id, "a");
        assert_eq!(output.events[0].kind, ThreadNotificationKind::Completion);
    }

    #[test]
    fn lifecycle_completion_notifies_once_and_only_for_newer_runs() {
        let mut coordinator = coordinator(NotificationMode::Notifications);
        observe(&mut coordinator, &[working("a")], NOW);

        let output = observe(&mut coordinator, &[completed("a", 100)], NOW);
        assert_eq!(output.events.len(), 1);
        assert_eq!(output.events[0].kind, ThreadNotificationKind::Completion);

        let output = observe(&mut coordinator, &[completed("a", 100)], NOW);
        assert!(output.events.is_empty());
        let output = observe(&mut coordinator, &[working("a")], NOW);
        assert!(output.events.is_empty());
        let output = observe(&mut coordinator, &[completed("a", 100)], NOW);
        assert!(output.events.is_empty());

        let output = observe(&mut coordinator, &[working("a")], NOW);
        assert!(output.events.is_empty());
        let output = observe(&mut coordinator, &[completed("a", 200)], NOW);
        assert_eq!(output.events.len(), 1);
    }

    #[test]
    fn lifecycle_attention_is_once_per_request_and_repeats_after_it_clears() {
        let mut coordinator = coordinator(NotificationMode::Notifications);
        observe(&mut coordinator, &[working("a")], NOW);

        let first = attention(
            "a",
            "approval:req-a",
            ThreadAttentionStatus::Approval,
            Some("req-a"),
            100,
        );
        let output = observe(&mut coordinator, &[first.clone()], NOW);
        assert_eq!(output.events.len(), 1);
        assert_eq!(output.events[0].kind, ThreadNotificationKind::Input);
        assert!(
            observe(&mut coordinator, &[first.clone()], NOW)
                .events
                .is_empty()
        );

        let second = attention(
            "a",
            "approval:req-b",
            ThreadAttentionStatus::Approval,
            Some("req-b"),
            200,
        );
        assert_eq!(observe(&mut coordinator, &[second], NOW).events.len(), 1);
        assert!(
            observe(&mut coordinator, &[first.clone()], NOW)
                .events
                .is_empty()
        );

        assert!(
            observe(&mut coordinator, &[working("a")], NOW)
                .events
                .is_empty()
        );
        assert_eq!(observe(&mut coordinator, &[first], NOW).events.len(), 1);
    }

    #[test]
    fn lifecycle_background_wake_waits_out_the_grace() {
        let mut coordinator = coordinator(NotificationMode::Notifications);
        observe(&mut coordinator, &[working("a")], NOW);
        let waking = ThreadNotificationActivity {
            background_wake: true,
            ..working("a")
        };
        assert!(observe(&mut coordinator, &[waking], NOW).events.is_empty());
        let woke = ThreadNotificationActivity {
            background_wake: true,
            ..completed("a", 100)
        };
        let output = observe(&mut coordinator, &[woke], NOW);
        assert!(output.events.is_empty());
        assert_eq!(output.wake_at_ms, Some(NOW + RELEASED_COMPLETION_GRACE_MS));
        assert!(
            coordinator
                .poll(NOW + RELEASED_COMPLETION_GRACE_MS - 1)
                .events
                .is_empty()
        );
        let output = coordinator.poll(NOW + RELEASED_COMPLETION_GRACE_MS);
        assert_eq!(output.events.len(), 1);
        assert_eq!(output.events[0].kind, ThreadNotificationKind::Completion);
    }

    #[test]
    fn lifecycle_quiet_and_snoozed_completions_stay_quiet_but_attention_still_notifies() {
        let mut coordinator = coordinator(NotificationMode::Notifications);
        observe(&mut coordinator, &[working("a")], NOW);
        let quiet = ThreadNotificationActivity {
            stop_requested: true,
            ..completed("a", 100)
        };
        assert!(observe(&mut coordinator, &[quiet], NOW).events.is_empty());
        let unquiet = ThreadNotificationActivity {
            stop_requested: false,
            ..completed("a", 100)
        };
        assert!(observe(&mut coordinator, &[unquiet], NOW).events.is_empty());

        observe(&mut coordinator, &[working("b")], NOW);
        let snoozed = ThreadNotificationActivity {
            snoozed: true,
            ..completed("b", 100)
        };
        assert!(observe(&mut coordinator, &[snoozed], NOW).events.is_empty());
        let unsnoozed = ThreadNotificationActivity {
            snoozed: false,
            ..completed("b", 100)
        };
        assert!(
            observe(&mut coordinator, &[unsnoozed], NOW)
                .events
                .is_empty()
        );

        let input = ThreadNotificationActivity {
            snoozed: true,
            ..attention(
                "b",
                "approval:req",
                ThreadAttentionStatus::Approval,
                Some("req"),
                200,
            )
        };
        let output = observe(&mut coordinator, &[input], NOW);
        assert_eq!(output.events.len(), 1);
        assert_eq!(output.events[0].kind, ThreadNotificationKind::Input);
    }

    #[test]
    fn lifecycle_viewed_completion_is_never_announced() {
        let mut coordinator = coordinator(NotificationMode::Notifications);
        observe(&mut coordinator, &[working("a")], NOW);
        let viewed = ThreadNotificationActivity {
            last_visited_at_ms: Some(100),
            ..completed("a", 100)
        };
        assert!(
            observe(&mut coordinator, &[viewed.clone()], NOW)
                .events
                .is_empty()
        );
        let unread_again = ThreadNotificationActivity {
            last_visited_at_ms: None,
            ..completed("a", 100)
        };
        assert!(
            observe(&mut coordinator, &[unread_again], NOW)
                .events
                .is_empty()
        );
    }

    #[test]
    fn lifecycle_reconnect_is_a_silent_baseline() {
        let mut coordinator = coordinator(NotificationMode::Notifications);
        observe(&mut coordinator, &[working("a")], NOW);
        assert_eq!(
            observe(&mut coordinator, &[completed("a", 100)], NOW)
                .events
                .len(),
            1
        );

        coordinator.disconnect();
        assert!(
            observe(&mut coordinator, &[completed("a", 100)], NOW)
                .events
                .is_empty()
        );
        assert!(
            observe(&mut coordinator, &[working("a")], NOW)
                .events
                .is_empty()
        );
        assert_eq!(
            observe(&mut coordinator, &[completed("a", 200)], NOW)
                .events
                .len(),
            1
        );
    }

    #[test]
    fn lifecycle_off_reenable_and_removed_threads_start_from_baselines() {
        let mut coordinator = coordinator(NotificationMode::Off);
        assert!(
            observe(&mut coordinator, &[working("a")], NOW)
                .events
                .is_empty()
        );

        coordinator.set_settings(settings(NotificationMode::Notifications, false));
        assert!(
            observe(&mut coordinator, &[working("a")], NOW)
                .events
                .is_empty()
        );
        assert_eq!(
            observe(&mut coordinator, &[completed("a", 100)], NOW)
                .events
                .len(),
            1
        );

        coordinator.set_settings(settings(NotificationMode::Off, false));
        assert!(
            observe(&mut coordinator, &[completed("a", 200)], NOW)
                .events
                .is_empty()
        );
        coordinator.set_settings(settings(NotificationMode::Notifications, false));
        assert!(
            observe(&mut coordinator, &[completed("a", 200)], NOW)
                .events
                .is_empty(),
            "re-enabling must not announce an existing completion"
        );
        assert!(
            observe(&mut coordinator, &[working("a")], NOW)
                .events
                .is_empty()
        );
        assert_eq!(
            observe(&mut coordinator, &[completed("a", 300)], NOW)
                .events
                .len(),
            1
        );

        coordinator.set_settings(settings(NotificationMode::Notifications, false));
        assert!(observe(&mut coordinator, &[], NOW).events.is_empty());
        assert!(
            observe(&mut coordinator, &[completed("a", 400)], NOW)
                .events
                .is_empty(),
            "a thread that left the shell is a first sighting when it returns"
        );
    }

    #[test]
    fn delivery_respects_mode_focus_selection_permission_and_capability() {
        let event = event(completed("a", 100));
        let desktop = settings(NotificationMode::Notifications, false);
        assert!(
            plan_delivery(
                &event,
                desktop,
                false,
                None,
                true,
                NotificationPermission::Granted,
                true
            )
            .iter()
            .any(|delivery| matches!(delivery, NotificationDelivery::Desktop(_)))
        );
        assert!(
            plan_delivery(
                &event,
                desktop,
                false,
                None,
                true,
                NotificationPermission::Denied,
                true
            )
            .is_empty()
        );
        assert!(
            plan_delivery(
                &event,
                desktop,
                true,
                Some("a"),
                true,
                NotificationPermission::Granted,
                true
            )
            .is_empty()
        );
        assert!(
            plan_delivery(
                &event,
                desktop,
                true,
                Some("b"),
                true,
                NotificationPermission::Granted,
                true
            )
            .is_empty()
        );

        let both = settings(NotificationMode::NotificationsAndSound, false);
        let deliveries = plan_delivery(
            &event,
            both,
            false,
            None,
            true,
            NotificationPermission::Denied,
            true,
        );
        assert_eq!(
            deliveries,
            vec![NotificationDelivery::Sound(
                ThreadNotificationKind::Completion
            )]
        );
        let deliveries = plan_delivery(
            &event,
            both,
            false,
            None,
            false,
            NotificationPermission::NotDetermined,
            true,
        );
        assert_eq!(
            deliveries,
            vec![NotificationDelivery::Sound(
                ThreadNotificationKind::Completion
            )]
        );

        let toast = settings(NotificationMode::Off, true);
        let deliveries = plan_delivery(
            &event,
            toast,
            true,
            Some("b"),
            false,
            NotificationPermission::NotDetermined,
            false,
        );
        assert!(matches!(
            deliveries.as_slice(),
            [NotificationDelivery::Toast(_)]
        ));
        assert!(
            plan_delivery(
                &event,
                toast,
                true,
                Some("a"),
                false,
                NotificationPermission::NotDetermined,
                false
            )
            .is_empty()
        );
        assert!(
            plan_delivery(
                &event,
                toast,
                false,
                Some("b"),
                false,
                NotificationPermission::NotDetermined,
                false
            )
            .is_empty()
        );

        let sound_only = settings(NotificationMode::Sound, false);
        let deliveries = plan_delivery(
            &event,
            sound_only,
            false,
            None,
            false,
            NotificationPermission::NotDetermined,
            true,
        );
        assert_eq!(
            deliveries,
            vec![NotificationDelivery::Sound(
                ThreadNotificationKind::Completion
            )]
        );
    }

    #[test]
    fn coordinator_baselines_and_dedupes_each_environment_independently() {
        let mut coordinator = coordinator(NotificationMode::Notifications);
        let baseline = |coordinator: &mut ThreadNotificationCoordinator, environment: &str| {
            coordinator.observe(environment, &[working("same")], NOW)
        };
        assert!(baseline(&mut coordinator, "primary").events.is_empty());
        assert!(
            baseline(&mut coordinator, "linked").events.is_empty(),
            "a second environment's baseline must not reset the first"
        );

        let primary = coordinator.observe("primary", &[completed("same", 100)], NOW);
        assert_eq!(primary.events.len(), 1);
        assert_eq!(primary.events[0].environment_id, "primary");
        assert_eq!(primary.events[0].activity.thread_id, "same");

        let linked = coordinator.observe("linked", &[completed("same", 100)], NOW);
        assert_eq!(linked.events.len(), 1);
        assert_eq!(linked.events[0].environment_id, "linked");
        assert_eq!(linked.events[0].activity.thread_id, "same");

        assert!(
            coordinator
                .observe("linked", &[completed("same", 100)], NOW)
                .events
                .is_empty(),
            "an unchanged snapshot is not announced twice"
        );

        coordinator.disconnect_environment("primary");
        assert!(
            coordinator
                .observe("primary", &[working("same")], NOW)
                .events
                .is_empty(),
            "the reconnected environment starts from a fresh baseline"
        );
        let linked = coordinator.observe("linked", &[completed("same", 200)], NOW);
        assert_eq!(
            linked.events.len(),
            1,
            "the other environment keeps notifying"
        );
    }

    #[test]
    fn an_active_primary_thread_does_not_silence_the_same_linked_thread_id() {
        let event = ObservedNotification {
            environment_id: "linked".to_owned(),
            activity: completed("same", 100),
            kind: ThreadNotificationKind::Completion,
        };
        let settings = settings(NotificationMode::Off, true);
        let deliveries = plan_delivery_for_environment(
            &event,
            settings,
            true,
            Some("primary"),
            Some("same"),
            false,
            NotificationPermission::NotDetermined,
            false,
        );
        assert!(
            matches!(deliveries.as_slice(), [NotificationDelivery::Toast(toast)] if toast.environment_id == "linked")
        );
        assert!(
            plan_delivery_for_environment(
                &event,
                settings,
                true,
                Some("linked"),
                Some("same"),
                false,
                NotificationPermission::NotDetermined,
                false,
            )
            .is_empty()
        );
    }

    #[test]
    fn permission_ui_blocks_denied_and_unavailable_modes_and_reset_cancels_requests() {
        let mut ui = NotificationPermissionUi::default();
        assert!(!NotificationMode::Off.has_desktop_notifications());
        assert!(!NotificationMode::Sound.has_desktop_notifications());
        assert!(NotificationMode::Sound.has_notification_sound());
        assert!(NotificationMode::Notifications.has_desktop_notifications());
        assert!(!NotificationMode::Notifications.has_notification_sound());
        assert!(NotificationMode::NotificationsAndSound.has_desktop_notifications());
        assert!(NotificationMode::NotificationsAndSound.has_notification_sound());

        let mode = match ui.choose(NotificationMode::Notifications, Ok(())) {
            NotificationModeChoice::Request { generation, mode } => {
                assert!(ui.requesting());
                assert_eq!(
                    ui.finish_request(generation, mode, Ok(NotificationPermission::Denied)),
                    None
                );
                mode
            }
            _ => panic!("expected a permission request"),
        };
        assert_eq!(mode, NotificationMode::Notifications);
        assert_eq!(
            ui.status(),
            &NotificationPermissionStatus::Available(NotificationPermission::Denied)
        );
        let description = ui.description(NotificationMode::Notifications, "default", true);
        assert!(description.contains("System Settings"));
        assert!(description.contains("Sound only is still available."));
        ui.settings_changed();
        assert_eq!(
            ui.description(NotificationMode::Notifications, "default", true),
            "default",
            "a settings write clears the permission error"
        );

        let generation = match ui.choose(NotificationMode::Notifications, Ok(())) {
            NotificationModeChoice::Request { generation, .. } => generation,
            _ => panic!("expected a permission request"),
        };
        ui.reset();
        assert!(!ui.requesting());
        assert_eq!(
            ui.finish_request(
                generation,
                NotificationMode::Notifications,
                Ok(NotificationPermission::Granted)
            ),
            None,
            "reset must invalidate the in-flight request"
        );
        assert_eq!(
            ui.description(NotificationMode::Off, "default", true),
            "default"
        );

        let mut ui = NotificationPermissionUi::default();
        assert_eq!(
            ui.choose(NotificationMode::Sound, Ok(())),
            NotificationModeChoice::Apply(NotificationMode::Sound)
        );
        assert!(!ui.requesting());

        let mut ui = NotificationPermissionUi::default();
        assert_eq!(
            ui.choose(
                NotificationMode::Notifications,
                Err("Desktop notifications are not available on this platform.".to_owned())
            ),
            NotificationModeChoice::Blocked
        );
        let description = ui.description(NotificationMode::Notifications, "default", false);
        assert!(description.contains("not available on this platform"));
        assert!(!description.contains("Sound only"));
        let description = ui.description(NotificationMode::Off, "default", false);
        assert!(
            description.contains("not available on this platform"),
            "a failed selection reports its error even though the old mode stays active"
        );
    }

    #[test]
    fn permission_ui_surfaces_request_errors_and_ignores_stale_status_reads() {
        let mut ui = NotificationPermissionUi::default();
        let generation = match ui.choose(NotificationMode::Notifications, Ok(())) {
            NotificationModeChoice::Request { generation, .. } => generation,
            _ => panic!("expected a permission request"),
        };
        assert_eq!(
            ui.finish_request(
                generation,
                NotificationMode::Notifications,
                Err("denied by policy".to_owned())
            ),
            None
        );
        let description = ui.description(NotificationMode::Notifications, "default", true);
        assert!(description.contains("unavailable right now"));

        let stale = ui.begin_status_refresh();
        let current = ui.begin_status_refresh();
        ui.set_permission_result_at(stale, Ok(NotificationPermission::Denied));
        assert!(matches!(
            ui.status(),
            NotificationPermissionStatus::Unavailable(_)
        ));
        ui.set_permission_result_at(current, Ok(NotificationPermission::Granted));
        assert_eq!(
            ui.status(),
            &NotificationPermissionStatus::Available(NotificationPermission::Granted)
        );
    }

    #[test]
    fn pending_background_task_decoder_covers_the_generated_union() {
        let tasks: crate::wire::generated::PendingBackgroundTasks = serde_json::from_value(json!([
            {"kind": "subagent", "taskId": "subagent-1"},
            {"kind": "command", "taskId": "command-1"},
            {"kind": "monitor", "taskId": "monitor-1"},
            {"kind": "background_task", "taskId": "task-1"},
            {"kind": "future_kind", "taskId": "future-1"}
        ]))
        .unwrap();
        let tasks = tasks.0.as_array().unwrap();
        let kinds: Vec<_> = tasks.iter().map(|task| task_info(task).0).collect();
        assert_eq!(
            kinds,
            [
                "subagent",
                "command",
                "monitor",
                "background_task",
                "background_task"
            ]
        );
        assert_eq!(task_info(&tasks[1]).1, "command-1");
    }
}

fn pending_tasks(thread: &Thread) -> &[Value] {
    thread
        .pending_background_tasks
        .as_ref()
        .and_then(|tasks| tasks.0.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn task_info(task: &Value) -> (String, String, bool, bool, Option<String>) {
    let raw_kind = task.get("kind").and_then(Value::as_str).unwrap_or_default();
    let known = matches!(
        raw_kind,
        "subagent" | "command" | "monitor" | "background_task"
    );
    let kind = if known {
        raw_kind.to_owned()
    } else {
        // `kindUnionWithFallback` decodes unknown and missing kinds as background tasks.
        "background_task".to_owned()
    };
    let task_id = task
        .get("taskId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let awaited = known && task.get("awaited").and_then(Value::as_bool) == Some(true);
    let needs_user_action =
        known && task.get("needsUserAction").and_then(Value::as_bool) == Some(true);
    let needs_user_action_at = known
        .then(|| {
            task.get("needsUserActionAt")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .flatten();
    (
        kind,
        task_id,
        awaited,
        needs_user_action,
        needs_user_action_at,
    )
}

fn background_work_holds_completion(thread: &Thread) -> bool {
    pending_tasks(thread).iter().any(|task| {
        let (kind, _, awaited, _, _) = task_info(task);
        awaited || kind == "subagent" || kind == "background_task"
    })
}

fn background_wait_user_action(thread: &Thread) -> (bool, Option<i64>) {
    let tasks = pending_tasks(thread);
    let mut newest: Option<i64> = None;
    let mut waits = false;
    for task in tasks {
        let (_, _, _, needs_user_action, at) = task_info(task);
        if needs_user_action {
            waits = true;
            if let Some(at) = at.as_deref().and_then(shell::timestamp_ms) {
                newest = Some(newest.map_or(at, |current| current.max(at)));
            }
        }
    }
    (waits, newest)
}

fn monitor_holds_wake_completion(thread: &Thread) -> bool {
    thread.latest_run_background_wake == Some(true)
        && pending_tasks(thread).iter().any(|task| {
            let (kind, task_id, _, _, _) = task_info(task);
            kind == "monitor" && !task_id.starts_with("pull-request-watch:")
        })
}

fn latest_run_status(thread: &Thread) -> Option<ThreadsEntry2Status> {
    thread.latest_run_id.as_ref()?;
    Some(if thread.status == ThreadsEntry2Status::Idle {
        ThreadsEntry2Status::Completed
    } else {
        thread.status
    })
}

/// The sidebar's unseen-completion state, using the server's run watermark and visit watermark.
pub fn has_unseen_completion(thread: &Thread) -> bool {
    if thread.latest_run_id.is_none() {
        return false;
    }
    let Some(completed_at) = thread
        .latest_run_completed_at
        .as_deref()
        .and_then(shell::timestamp_ms)
    else {
        return false;
    };
    if matches!(
        latest_run_status(thread),
        Some(ThreadsEntry2Status::Interrupted | ThreadsEntry2Status::Cancelled)
    ) {
        return false;
    }
    let Some(visited_at) = thread.last_visited_at.as_deref() else {
        return false;
    };
    match shell::timestamp_ms(visited_at) {
        Some(visited_at) => completed_at > visited_at,
        None => true,
    }
}

fn runtime_status(thread: &Thread) -> Option<ThreadsEntry2Status> {
    let park_at_idle =
        background_work_holds_completion(thread) && thread.status != ThreadsEntry2Status::Failed;
    if thread.latest_run_id.is_none() && !park_at_idle {
        return None;
    }
    Some(if park_at_idle {
        ThreadsEntry2Status::Idle
    } else {
        match thread.activity_run_status {
            Some(crate::wire::generated::ThreadsEntry2ActivityRunStatus::Preparing) => {
                ThreadsEntry2Status::Preparing
            }
            Some(crate::wire::generated::ThreadsEntry2ActivityRunStatus::Starting) => {
                ThreadsEntry2Status::Starting
            }
            Some(crate::wire::generated::ThreadsEntry2ActivityRunStatus::Running) => {
                ThreadsEntry2Status::Running
            }
            Some(crate::wire::generated::ThreadsEntry2ActivityRunStatus::Waiting) => {
                ThreadsEntry2Status::Waiting
            }
            None => thread.status,
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListStatus {
    Approval,
    Input,
    Request,
    Preparing,
    Working,
    Waiting,
    Failed,
    Limited,
    Ready,
}

fn list_status(thread: &Thread) -> (ListStatus, bool, bool, bool) {
    let pending = thread.pending_runtime_request.as_ref();
    let approval = pending.is_some_and(|request| {
        !matches!(
            request.kind,
            RequestKind::UserInput | RequestKind::AuthRefresh
        )
    });
    let input = !approval
        && (pending.is_some_and(|request| request.kind == RequestKind::UserInput)
            || background_wait_user_action(thread).0);
    let guest = !approval && !input && thread.pending_guest_message_count.unwrap_or(0) > 0;
    let status = if approval {
        ListStatus::Approval
    } else if input {
        ListStatus::Input
    } else if guest {
        ListStatus::Request
    } else {
        match runtime_status(thread) {
            Some(ThreadsEntry2Status::Running) if thread.blocked_on_thread_wait == Some(true) => {
                ListStatus::Waiting
            }
            Some(ThreadsEntry2Status::Preparing) => ListStatus::Preparing,
            Some(
                ThreadsEntry2Status::Queued
                | ThreadsEntry2Status::Starting
                | ThreadsEntry2Status::Running
                | ThreadsEntry2Status::Waiting,
            ) => ListStatus::Working,
            Some(ThreadsEntry2Status::Idle) => ListStatus::Waiting,
            Some(ThreadsEntry2Status::Failed)
                if thread.last_error_class == Some(ThreadsEntry2LastErrorClass::UsageLimit) =>
            {
                ListStatus::Limited
            }
            Some(ThreadsEntry2Status::Failed) => ListStatus::Failed,
            _ => ListStatus::Ready,
        }
    };
    (status, approval, input, guest)
}

fn latest_run_completed_at(thread: &Thread) -> Option<i64> {
    thread.latest_run_id.as_ref()?;
    if let Some(at) = thread.latest_run_completed_at.as_deref() {
        return shell::timestamp_ms(at);
    }
    let terminal = matches!(
        thread.status,
        ThreadsEntry2Status::Idle
            | ThreadsEntry2Status::Completed
            | ThreadsEntry2Status::Interrupted
            | ThreadsEntry2Status::Failed
            | ThreadsEntry2Status::Cancelled
            | ThreadsEntry2Status::RolledBack
    );
    terminal
        .then(|| shell::timestamp_ms(&thread.updated_at))
        .flatten()
}

/// `presentThreadShell` plus the coordinator's observation fields, for one native shell thread.
pub fn select_activity(thread: &Thread, now_ms: i64) -> Option<ThreadNotificationActivity> {
    if !shell::is_listed(thread) {
        return None;
    }
    let (status, approval, input, _) = list_status(thread);
    let pending = thread.pending_runtime_request.as_ref();
    let (background_wait, background_wait_at) = background_wait_user_action(thread);
    let background_wait_at = background_wait.then_some(background_wait_at).flatten();
    let attention_status = match status {
        ListStatus::Approval => Some(ThreadAttentionStatus::Approval),
        ListStatus::Input => Some(ThreadAttentionStatus::Input),
        ListStatus::Request => Some(ThreadAttentionStatus::Request),
        ListStatus::Failed => Some(ThreadAttentionStatus::Failed),
        ListStatus::Limited => Some(ThreadAttentionStatus::Limited),
        _ => None,
    };
    let attention = attention_status.map(|attention_status| {
        let request_id = (approval || input)
            .then(|| pending.map(|request| request.id.clone()))
            .flatten();
        let occurred_at_ms = match attention_status {
            ThreadAttentionStatus::Approval => {
                pending.and_then(|request| shell::timestamp_ms(&request.created_at))
            }
            ThreadAttentionStatus::Input => {
                let request_at = pending
                    .filter(|request| request.kind == RequestKind::UserInput)
                    .and_then(|request| shell::timestamp_ms(&request.created_at));
                match (request_at, background_wait_at) {
                    (Some(left), Some(right)) => Some(left.max(right)),
                    (Some(at), None) | (None, Some(at)) => Some(at),
                    (None, None) => None,
                }
            }
            ThreadAttentionStatus::Request => shell::timestamp_ms(&thread.updated_at),
            ThreadAttentionStatus::Failed | ThreadAttentionStatus::Limited => {
                latest_run_completed_at(thread).or_else(|| shell::timestamp_ms(&thread.updated_at))
            }
        };
        let run_id = thread.latest_run_id.as_deref().unwrap_or_default();
        let key = match &request_id {
            Some(request_id) => format!("{}:{}", attention_status.key(), request_id),
            None => format!("{run_id}:{}", attention_status.key()),
        };
        ThreadAttention {
            key,
            status: attention_status,
            request_id,
            occurred_at_ms,
        }
    });
    let completed = status == ListStatus::Ready
        && latest_run_status(thread) == Some(ThreadsEntry2Status::Completed);
    let settled = completed && !monitor_holds_wake_completion(thread);
    let completed_at_ms = settled.then(|| latest_run_completed_at(thread)).flatten();
    let snoozed = shell::snoozed_for_notification(thread, completed_at_ms, now_ms);
    Some(ThreadNotificationActivity {
        thread_id: thread.id.clone(),
        title: thread.title.clone(),
        attention,
        settled,
        completed_at_ms,
        background_wake: thread.latest_run_background_wake == Some(true),
        stop_requested: thread.latest_run_stop_requested == Some(true),
        archived: thread.archived_at.is_some(),
        snoozed,
        last_visited_at_ms: thread
            .last_visited_at
            .as_deref()
            .and_then(shell::timestamp_ms),
    })
}
