//! Server self-update and restart state for every environment this app can reach.
//!
//! The web keeps `ServerUpdateState` per environment and sends `server.updateServer` (or its
//! progress stream) over the connection that owns that environment. This module is the native
//! equivalent: descriptors come from each environment's own `server.getConfig`, updates are
//! routed through `environments::sender`/`Action::Call`, and a machine's progress never changes
//! another machine's state.

use crate::connection::{Action, ActionSender, Call};
use crate::status::CallEvent;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tokio::sync::watch;

pub const TOKEN_BASE: u64 = 1 << 32;
pub const TOKEN_LIMIT: u64 = crate::settings_welcome::TOKEN_BASE;

pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "server maintenance token range exhausted");
    token
}

pub fn client_server_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        let manifest: Value = serde_json::from_str(include_str!("../../server/package.json"))
            .expect("valid bundled server manifest");
        manifest["version"]
            .as_str()
            .expect("bundled server version")
            .to_owned()
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStage {
    Downloading,
    Installing,
    Resuming,
}

impl UpdateStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Downloading => "Downloading\u{2026}",
            Self::Installing => "Installing\u{2026}",
            Self::Resuming => "Restarting and reconnecting\u{2026}",
        }
    }
}

/// `ServerUpdateState` in client-runtime. `Failed` stays until the user retries or the server
/// version changes, which is how the web drops a stale failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Running {
        stage: UpdateStage,
        from_version: String,
        target_version: String,
    },
    Failed {
        stage: UpdateStage,
        from_version: String,
        target_version: String,
        message: String,
    },
}

impl UpdateState {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfUpdateCapability {
    BootService,
    Respawn,
    DesktopManaged,
}

impl SelfUpdateCapability {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "boot-service" => Some(Self::BootService),
            "respawn" => Some(Self::Respawn),
            "desktop-managed" => Some(Self::DesktopManaged),
            _ => None,
        }
    }

    /// These launchers can accept an update and lose the socket before acknowledging it.
    fn survives_handoff(self) -> bool {
        matches!(self, Self::BootService | Self::Respawn)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateChannel {
    Latest,
    Nightly,
}

impl UpdateChannel {
    pub fn spec(self) -> &'static str {
        match self {
            Self::Latest => "latest",
            Self::Nightly => "nightly",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Latest => "Stable",
            Self::Nightly => "Nightly",
        }
    }

    fn release_channel(self) -> ReleaseChannel {
        match self {
            Self::Latest => ReleaseChannel::Stable,
            Self::Nightly => ReleaseChannel::Nightly,
        }
    }

    fn label_for(self, channel: ReleaseChannel) -> &'static str {
        match channel {
            ReleaseChannel::Nightly => "Nightly",
            _ => "Stable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReleaseChannel {
    Stable,
    Nightly,
    Preview,
}

/// `managedUpdatesDenial` and the `allowNightly` limit from a `ManagedPolicySummary`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManagedUpdates {
    pub organization: Option<String>,
    pub off: bool,
    pub nightly_denied: bool,
}

impl ManagedUpdates {
    pub(crate) fn from_policy(policy: Option<&crate::providers::ManagedPolicy>) -> Self {
        let Some(policy) = policy else {
            return Self::default();
        };
        Self {
            organization: Some(policy.organization.clone()),
            off: policy.updates_off(),
            nightly_denied: policy.nightly_updates_denied(),
        }
    }

    pub fn denial(&self, target_version: Option<&str>) -> Option<String> {
        let organization = self.organization.as_deref().unwrap_or("Your organization");
        if self.off {
            return Some(format!("{organization} manages T3 Code updates."));
        }
        if self.nightly_denied
            && target_version
                .is_some_and(|version| release_channel_of(version) != ReleaseChannel::Stable)
        {
            return Some(format!(
                "{organization} manages T3 Code updates. Only stable releases can be installed."
            ));
        }
        None
    }
}

/// The maintenance-relevant slice of one `server.getConfig` descriptor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Descriptor {
    pub server_version: Option<String>,
    pub database_migration: Option<i64>,
    pub self_update: Option<SelfUpdateCapability>,
    pub self_update_progress: bool,
    pub desktop_app_update: bool,
    pub desktop_app_channel_switch: bool,
    pub npm_release_lookup: bool,
    pub platform_os: Option<String>,
    pub managed: ManagedUpdates,
    pub continues_threads: bool,
}

impl Descriptor {
    pub fn decode(
        config: &Value,
        managed_policy: Option<&crate::providers::ManagedPolicy>,
    ) -> Self {
        let environment = config.get("environment");
        let capabilities = environment.and_then(|environment| environment.get("capabilities"));
        let capability = |key: &str| {
            capabilities
                .and_then(|capabilities| capabilities.get(key))
                .and_then(Value::as_bool)
                == Some(true)
        };
        Self {
            server_version: environment
                .and_then(|environment| environment.get("serverVersion"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            database_migration: environment
                .and_then(|environment| environment.get("databaseMigration"))
                .and_then(Value::as_i64),
            self_update: capabilities
                .and_then(|capabilities| capabilities.get("serverSelfUpdate"))
                .and_then(Value::as_str)
                .and_then(SelfUpdateCapability::parse),
            self_update_progress: capability("serverSelfUpdateProgress"),
            desktop_app_update: capability("desktopAppUpdate"),
            desktop_app_channel_switch: capability("desktopAppChannelSwitch"),
            npm_release_lookup: capability("npmReleaseLookup"),
            platform_os: environment
                .and_then(|environment| environment.pointer("/platform/os"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            managed: ManagedUpdates::from_policy(managed_policy),
            continues_threads: config
                .pointer("/settings/continueThreadsAfterServerUpdate")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        }
    }

    pub fn can_self_update(&self) -> bool {
        match self.self_update {
            Some(SelfUpdateCapability::BootService | SelfUpdateCapability::Respawn) => true,
            _ => false,
        }
    }

    /// Whether a client can start this environment's update. Launcher-managed servers update
    /// themselves; a desktop-managed server needs the desktop app's advertised update control.
    pub fn supports_client_update(&self) -> bool {
        match self.self_update {
            Some(SelfUpdateCapability::DesktopManaged) => self.desktop_app_update,
            _ => self.can_self_update(),
        }
    }

    /// Managed-policy check for a regular client-started update. A desktop-managed host installs
    /// its own app's release, so only `updates.mode = "off"` applies; the desktop app gates its
    /// own channel. Launchers install the requested version and keep the nightly limit.
    pub fn client_update_denial(&self, target_version: &str) -> Option<String> {
        if self.self_update == Some(SelfUpdateCapability::DesktopManaged) {
            self.managed.denial(None)
        } else {
            self.managed.denial(Some(target_version))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub label: String,
    pub connected: bool,
    /// The live session's `environment:maintain` grant; unknown/denied stays false.
    pub maintain: bool,
    pub descriptor: Descriptor,
    pub update: UpdateState,
    update_token: Option<u64>,
    update_id: Option<String>,
    ready_at: Option<String>,
    update_from_ready_at: Option<String>,
    desktop_handoff: Option<DesktopHandoff>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DesktopHandoff {
    Committing,
    AwaitingReady,
}

impl Machine {
    fn new(id: String, label: String) -> Self {
        Self {
            id,
            label,
            connected: false,
            maintain: false,
            descriptor: Descriptor::default(),
            update: UpdateState::Idle,
            update_token: None,
            update_id: None,
            ready_at: None,
            update_from_ready_at: None,
            desktop_handoff: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NpmRelease {
    pub version: String,
    pub database_migration: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseLookup {
    Loading,
    Found(Option<NpmRelease>),
    Failed(String),
}

#[derive(Clone)]
struct PendingUpdate {
    environment_id: String,
    target_version: String,
    from_version: String,
    use_progress: bool,
    received_progress: bool,
    complete: bool,
    desktop: bool,
    channel: Option<UpdateChannel>,
}

struct PendingRelease {
    environment_id: String,
    spec: String,
}

struct Registry {
    entries: Mutex<HashMap<String, Machine>>,
    releases: Mutex<HashMap<String, ReleaseLookup>>,
    pending_updates: Mutex<HashMap<u64, PendingUpdate>>,
    release_tokens: Mutex<HashMap<u64, PendingRelease>>,
    version: watch::Sender<u64>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| Registry {
        entries: Mutex::default(),
        releases: Mutex::default(),
        pending_updates: Mutex::default(),
        release_tokens: Mutex::default(),
        version: watch::channel(0).0,
    })
}

fn changed() {
    registry().version.send_modify(|version| *version += 1);
}

pub fn subscribe() -> watch::Receiver<u64> {
    registry().version.subscribe()
}

pub fn get(environment_id: &str) -> Option<Machine> {
    registry()
        .entries
        .lock()
        .ok()
        .and_then(|entries| entries.get(environment_id).cloned())
}

/// Alphabetical for review dialogs and tests; the Environments panel uses its own order.
pub fn snapshot() -> Vec<Machine> {
    let mut machines: Vec<_> = registry()
        .entries
        .lock()
        .map(|entries| entries.values().cloned().collect())
        .unwrap_or_default();
    machines.sort_by(|left, right| left.label.cmp(&right.label));
    machines
}

/// Records one environment's descriptor. Clears a running update when the server reports the
/// target version and a stale failure when the server moved on.
pub fn upsert_descriptor(
    environment_id: &str,
    label: &str,
    connected: bool,
    descriptor: Descriptor,
) {
    let differs = registry().entries.lock().is_ok_and(|mut entries| {
        let entry = entries
            .entry(environment_id.to_owned())
            .or_insert_with(|| Machine::new(environment_id.to_owned(), label.to_owned()));
        let before = entry.clone();
        if !label.is_empty() {
            entry.label = label.to_owned();
        }
        entry.connected = connected;
        entry.descriptor = descriptor;
        let version = entry.descriptor.server_version.as_deref();
        match &entry.update {
            UpdateState::Running {
                stage: UpdateStage::Resuming,
                target_version,
                ..
            } if entry.desktop_handoff.is_none()
                && entry.update_id.is_none()
                && version == Some(target_version.as_str()) =>
            {
                entry.update = UpdateState::Idle;
                entry.update_token = None;
            }
            UpdateState::Failed { from_version, .. }
                if version.is_some() && version != Some(from_version.as_str()) =>
            {
                entry.update = UpdateState::Idle;
            }
            _ => {}
        }
        *entry != before
    });
    if differs {
        changed();
    }
}

pub fn set_connected(environment_id: &str, connected: bool) {
    let differs = registry().entries.lock().is_ok_and(|mut entries| {
        let Some(entry) = entries.get_mut(environment_id) else {
            return false;
        };
        let before = entry.connected;
        entry.connected = connected;
        if !connected {
            entry.maintain = false;
        }
        before != connected
    });
    if differs {
        changed();
    }
}

pub fn set_maintain(environment_id: &str, maintain: bool) {
    let differs = registry().entries.lock().is_ok_and(|mut entries| {
        let entry = entries
            .entry(environment_id.to_owned())
            .or_insert_with(|| Machine::new(environment_id.to_owned(), environment_id.to_owned()));
        let before = entry.maintain;
        entry.maintain = maintain;
        before != maintain
    });
    if differs {
        changed();
    }
}

pub fn remove(environment_id: &str) {
    let removed = registry()
        .entries
        .lock()
        .is_ok_and(|mut entries| entries.remove(environment_id).is_some());
    if let Ok(mut pending) = registry().pending_updates.lock() {
        pending.retain(|_, update| update.environment_id != environment_id);
    }
    if removed {
        changed();
    }
}

fn set_update(environment_id: &str, update: UpdateState) {
    let differs = registry().entries.lock().is_ok_and(|mut entries| {
        let Some(entry) = entries.get_mut(environment_id) else {
            return false;
        };
        let before = entry.update.clone();
        entry.update = update;
        entry.update != before
    });
    if differs {
        changed();
    }
}

pub struct UpdateRequest {
    pub environment_id: String,
    pub target_version: String,
    pub channel: Option<UpdateChannel>,
    pub target_database_migration: Option<i64>,
    /// Track switches may cross Stable/Nightly after the migration checks.
    pub allow_track_crossing: bool,
}

pub fn start_reviewed_update(update: &PlannedUpdate, sender: ActionSender) -> Result<(), String> {
    start_update_with_version(
        UpdateRequest {
            environment_id: update.environment_id.clone(),
            target_version: update.target_version.clone(),
            channel: update.channel,
            target_database_migration: update.target_database_migration,
            allow_track_crossing: update.allow_track_crossing,
        },
        sender,
        Some(&update.from_version),
    )
}

/// Sends `server.updateServer` or `server.updateServerWithProgress` on the environment's own
/// connection. The caller checks permission and managed policy first.
pub fn start_update(request: UpdateRequest, sender: ActionSender) -> Result<(), String> {
    start_update_with_version(request, sender, None)
}

fn start_update_with_version(
    request: UpdateRequest,
    sender: ActionSender,
    reviewed_version: Option<&str>,
) -> Result<(), String> {
    let Some(machine) = get(&request.environment_id) else {
        return Err("This environment is not connected.".to_owned());
    };
    if machine.update.is_running() {
        return Ok(());
    }
    if !machine.connected || !machine.maintain {
        return Err("Your session on this environment cannot update it.".to_owned());
    }
    let descriptor = &machine.descriptor;
    if reviewed_version.is_some_and(|version| descriptor.server_version.as_deref() != Some(version))
    {
        return Err("A reviewed machine changed. Review the release again.".to_owned());
    }
    let desktop = descriptor.self_update == Some(SelfUpdateCapability::DesktopManaged);
    if desktop {
        let server_version = descriptor.server_version.as_deref().unwrap_or_default();
        if let Some(channel) = request.channel {
            if !is_on_track(&request.target_version, channel) {
                return Err("The registry release does not match the requested track.".to_owned());
            }
            track_switch_move(descriptor, is_on_track(server_version, channel))?;
        } else if !descriptor.desktop_app_update {
            return Err("Update T3 Code on that machine.".to_owned());
        }
    } else if !descriptor.can_self_update() {
        return Err("This environment cannot update itself.".to_owned());
    }
    let managed_denial = if request.channel.is_some() {
        descriptor.managed.denial(Some(&request.target_version))
    } else {
        descriptor.client_update_denial(&request.target_version)
    };
    if let Some(denial) = managed_denial {
        return Err(denial);
    }
    if !request.allow_track_crossing
        && let Some(server_version) = machine.descriptor.server_version.as_deref()
        && crosses_release_track(server_version, &request.target_version)
    {
        return Err("Switch the update track instead of crossing it.".to_owned());
    }
    let use_progress =
        machine.descriptor.self_update_progress && machine.descriptor.self_update.is_some();
    let from_version = machine
        .descriptor
        .server_version
        .clone()
        .unwrap_or_else(|| request.target_version.clone());
    if request.allow_track_crossing && crosses_release_track(&from_version, &request.target_version)
    {
        let channel = if release_channel_of(&request.target_version) == ReleaseChannel::Nightly {
            UpdateChannel::Nightly
        } else {
            UpdateChannel::Latest
        };
        if let Some(reason) = migration_block(
            &from_version,
            &NpmRelease {
                version: request.target_version.clone(),
                database_migration: request.target_database_migration,
            },
            machine.descriptor.database_migration,
            channel,
        ) {
            return Err(reason);
        }
    }
    if machine.descriptor.self_update == Some(SelfUpdateCapability::BootService)
        && compare_semver(&request.target_version, &from_version) != Ordering::Greater
    {
        return Err("The background service needs a newer version.".to_owned());
    }
    let token = next_token();
    {
        let unavailable = || "The environment is not connected.".to_owned();
        let mut pending = registry()
            .pending_updates
            .lock()
            .map_err(|_| unavailable())?;
        let mut entries = registry().entries.lock().map_err(|_| unavailable())?;
        let entry = entries
            .get_mut(&request.environment_id)
            .ok_or_else(unavailable)?;
        if entry.update.is_running() {
            return Ok(());
        }
        if !entry.connected || !entry.maintain || &entry.descriptor != descriptor {
            return Err("The environment changed. Review the release again.".to_owned());
        }
        pending.insert(
            token,
            PendingUpdate {
                environment_id: request.environment_id.clone(),
                target_version: request.target_version.clone(),
                from_version: from_version.clone(),
                use_progress,
                received_progress: false,
                complete: false,
                desktop,
                channel: request.channel,
            },
        );
        entry.update_token = Some(token);
        entry.update_id = None;
        entry.desktop_handoff = None;
        entry.update_from_ready_at = entry.ready_at.clone();
        entry.update = UpdateState::Running {
            stage: UpdateStage::Downloading,
            from_version,
            target_version: request.target_version.clone(),
        };
    }
    changed();

    let mut payload = json!({ "targetVersion": request.target_version });
    if let Some(channel) = request.channel {
        payload["channel"] = json!(channel.spec());
    }
    if let Some(migration) = request.target_database_migration {
        payload["targetDatabaseMigration"] = json!(migration);
    }
    let call = if use_progress {
        Call::UpdateServerWithProgress
    } else {
        Call::UpdateServer
    };
    if sender
        .try_send(Action::Call {
            token,
            call,
            payload,
        })
        .is_err()
    {
        finish_failed(token, "The environment is not connected.".to_owned());
        return Err("The environment is not connected.".to_owned());
    }
    Ok(())
}

/// `server.getNpmRelease` through the server that can answer it.
pub fn lookup_release(environment_id: &str, spec: &str, sender: ActionSender) {
    let token = next_token();
    if let Ok(mut tokens) = registry().release_tokens.lock() {
        tokens.insert(
            token,
            PendingRelease {
                environment_id: environment_id.to_owned(),
                spec: spec.to_owned(),
            },
        );
    }
    if let Ok(mut releases) = registry().releases.lock() {
        releases.insert(spec.to_owned(), ReleaseLookup::Loading);
    }
    changed();
    if sender
        .try_send(Action::Call {
            token,
            call: Call::GetNpmRelease,
            payload: json!({ "spec": spec }),
        })
        .is_err()
    {
        finish_release(token, Err("The environment is not connected.".to_owned()));
    }
}

pub fn release(spec: &str) -> Option<ReleaseLookup> {
    registry()
        .releases
        .lock()
        .ok()
        .and_then(|releases| releases.get(spec).cloned())
}

fn finish_release(token: u64, result: Result<Option<NpmRelease>, String>) {
    let request = registry()
        .release_tokens
        .lock()
        .ok()
        .and_then(|mut tokens| tokens.remove(&token));
    let Some(request) = request else {
        return;
    };
    if let Ok(mut releases) = registry().releases.lock() {
        releases.insert(
            request.spec,
            match result {
                Ok(release) => ReleaseLookup::Found(release),
                Err(message) => ReleaseLookup::Failed(message),
            },
        );
    }
    changed();
}

fn finish_failed(token: u64, message: String) {
    let pending = registry()
        .pending_updates
        .lock()
        .ok()
        .and_then(|mut pending| pending.remove(&token));
    if let Some(pending) = pending {
        fail_pending(token, pending, message);
    }
}

fn fail_pending(token: u64, pending: PendingUpdate, message: String) {
    if let Ok(mut entries) = registry().entries.lock()
        && let Some(entry) = entries.get_mut(&pending.environment_id)
    {
        if entry.update_token != Some(token) {
            return;
        }
        entry.update_token = None;
        entry.update_id = None;
        let stage = match &entry.update {
            UpdateState::Running { stage, .. } => *stage,
            _ => UpdateStage::Downloading,
        };
        entry.update = UpdateState::Failed {
            stage,
            from_version: pending.from_version,
            target_version: pending.target_version,
            message,
        };
    }
    changed();
}

/// Returns a desktop preparation's token to the socket that received it.
pub fn on_call(token: u64, event: CallEvent) -> Option<String> {
    if registry()
        .release_tokens
        .lock()
        .is_ok_and(|tokens| tokens.contains_key(&token))
    {
        let result = match event {
            CallEvent::Done(value) => Ok(if value.is_null() {
                None
            } else {
                Some(NpmRelease {
                    version: value
                        .get("version")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    database_migration: value.get("databaseMigration").and_then(Value::as_i64),
                })
            }),
            CallEvent::Failed(message) => Err(message),
            CallEvent::Progress(_) => return None,
        };
        finish_release(token, result);
        return None;
    }

    let terminal = !matches!(event, CallEvent::Progress(_));
    let pending = registry()
        .pending_updates
        .lock()
        .ok()
        .and_then(|mut pending| {
            if terminal {
                pending.remove(&token)
            } else {
                pending.get(&token).cloned()
            }
        });
    let Some(mut pending) = pending else {
        return None;
    };

    if pending.desktop {
        match &event {
            CallEvent::Progress(value)
                if value.get("type").and_then(Value::as_str) == Some("complete") =>
            {
                if let Ok(mut updates) = registry().pending_updates.lock() {
                    updates.remove(&token);
                }
                return finish_desktop_preparation(token, pending, value.get("result"));
            }
            CallEvent::Done(value) if !pending.use_progress => {
                return finish_desktop_preparation(token, pending, Some(value));
            }
            _ => {}
        }
    }

    match event {
        CallEvent::Progress(value) => {
            if value.get("type").and_then(Value::as_str) == Some("complete") {
                pending.complete = true;
                if let Some(result) = value.get("result") {
                    remember_update_id(token, &pending.environment_id, result);
                }
                if let Some(target) = value
                    .pointer("/result/targetVersion")
                    .and_then(Value::as_str)
                {
                    pending.target_version = target.to_owned();
                }
                update_running(token, &pending, UpdateStage::Resuming);
            } else {
                pending.received_progress = true;
                let stage = match value.get("stage").and_then(Value::as_str) {
                    Some("installing") => UpdateStage::Installing,
                    _ => UpdateStage::Downloading,
                };
                update_running(token, &pending, stage);
            }
            if let Ok(mut updates) = registry().pending_updates.lock() {
                updates.insert(token, pending);
            }
        }
        CallEvent::Done(value) => {
            if pending.use_progress {
                if pending.complete {
                    update_running(token, &pending, UpdateStage::Resuming);
                } else {
                    fail_pending(token, pending, "Server update did not complete.".to_owned());
                }
                return None;
            }
            if let Some(target) = value.get("targetVersion").and_then(Value::as_str) {
                pending.target_version = target.to_owned();
            }
            remember_update_id(token, &pending.environment_id, &value);
            update_running(token, &pending, UpdateStage::Resuming);
        }
        CallEvent::Failed(message) => {
            let handoff = !pending.desktop
                && machine_handoff(&pending.environment_id)
                && (!pending.use_progress || pending.received_progress)
                && looks_like_transport_loss(&message);
            if pending.complete || handoff {
                update_running(token, &pending, UpdateStage::Resuming);
            } else {
                fail_pending(token, pending, message);
            }
        }
    }
    None
}

fn finish_desktop_preparation(
    token: u64,
    pending: PendingUpdate,
    result: Option<&Value>,
) -> Option<String> {
    let fail = |message: &str| {
        fail_pending(token, pending.clone(), message.to_owned());
        None
    };
    let Some(result) = result.filter(|value| value["method"] == "desktop-app") else {
        return fail("The desktop app did not confirm update preparation.");
    };
    let Some(target) = result["targetVersion"]
        .as_str()
        .filter(|version| parse_semver(version).is_some())
    else {
        return fail("The desktop app did not report a valid version.");
    };
    let expected_track = pending.channel.map_or_else(
        || release_channel_of(&pending.from_version),
        UpdateChannel::release_channel,
    );
    if release_channel_of(target) != expected_track
        || pending.channel.is_some() && compare_semver(target, &pending.target_version).is_lt()
    {
        return fail("The desktop app prepared a version outside the reviewed release track.");
    }
    let track_only = pending.channel.is_some() && pending.target_version == pending.from_version;
    let commit_token = match result.get("desktopUpdateToken") {
        Some(_) if track_only => {
            return fail("The desktop app requested an install during a track-only change.");
        }
        Some(value) => {
            let Some(request_id) = value.as_str().filter(|value| !value.trim().is_empty()) else {
                return fail("The desktop app returned an invalid install token.");
            };
            Some(request_id.to_owned())
        }
        None if pending.channel.is_some() && target == pending.from_version => None,
        None => return fail("The desktop app did not return an install token."),
    };

    let mut entries = registry().entries.lock().ok()?;
    let entry = entries.get_mut(&pending.environment_id)?;
    if entry.update_token != Some(token) {
        return None;
    }
    let denial = if !entry.connected || !entry.maintain {
        Some("Your session on this environment cannot install the update.".to_owned())
    } else if pending.channel.is_some() {
        entry.descriptor.managed.denial(Some(target))
    } else {
        entry.descriptor.client_update_denial(target)
    };
    if let Some(denial) = denial {
        drop(entries);
        return fail(&denial);
    }
    if commit_token.is_some() {
        entry.desktop_handoff = Some(DesktopHandoff::Committing);
        entry.update_from_ready_at = entry.ready_at.clone();
        entry.update = UpdateState::Running {
            stage: UpdateStage::Installing,
            from_version: pending.from_version,
            target_version: target.to_owned(),
        };
    } else {
        entry.update_token = None;
        entry.update = UpdateState::Idle;
    }
    changed();
    commit_token
}

pub(crate) fn on_desktop_commit_failure(token: u64, message: String) {
    if let Ok(mut entries) = registry().entries.lock()
        && let Some(entry) = entries
            .values_mut()
            .find(|entry| entry.update_token == Some(token) && entry.desktop_handoff.is_some())
        && let UpdateState::Running {
            stage,
            from_version,
            target_version,
        } = &entry.update
    {
        entry.update = UpdateState::Failed {
            stage: *stage,
            from_version: from_version.clone(),
            target_version: target_version.clone(),
            message,
        };
        entry.update_token = None;
        entry.desktop_handoff = None;
        changed();
    }
}

fn machine_handoff(environment_id: &str) -> bool {
    get(environment_id)
        .and_then(|machine| machine.descriptor.self_update)
        .is_some_and(SelfUpdateCapability::survives_handoff)
}

fn update_running(token: u64, pending: &PendingUpdate, stage: UpdateStage) {
    let active = registry().entries.lock().is_ok_and(|entries| {
        entries
            .get(&pending.environment_id)
            .is_some_and(|entry| entry.update_token == Some(token))
    });
    if !active {
        return;
    }
    set_update(
        &pending.environment_id,
        UpdateState::Running {
            stage,
            from_version: pending.from_version.clone(),
            target_version: pending.target_version.clone(),
        },
    );
    changed();
}

fn remember_update_id(token: u64, environment_id: &str, value: &Value) {
    let Some(id) = value.get("updateId").and_then(Value::as_str) else {
        return;
    };
    if let Ok(mut entries) = registry().entries.lock()
        && let Some(entry) = entries.get_mut(environment_id)
        && entry.update_token == Some(token)
    {
        entry.update_id = Some(id.to_owned());
    }
}

pub fn on_lifecycle_event(environment_id: &str, event: &Value) {
    if event.get("type").and_then(Value::as_str) != Some("ready") {
        return;
    }
    let Some(payload) = event.get("payload") else {
        return;
    };
    let Some(at) = payload.get("at").and_then(Value::as_str) else {
        return;
    };
    let version = payload
        .pointer("/environment/serverVersion")
        .and_then(Value::as_str);
    let outcome = payload.get("updateOutcome");
    let settled = registry().entries.lock().ok().and_then(|mut entries| {
        let entry = entries
            .entry(environment_id.to_owned())
            .or_insert_with(|| Machine::new(environment_id.to_owned(), environment_id.to_owned()));
        entry.ready_at = Some(at.to_owned());
        let UpdateState::Running {
            stage,
            from_version,
            target_version,
        } = &entry.update
        else {
            return None;
        };
        let matching = outcome.filter(|outcome| {
            entry
                .update_id
                .as_deref()
                .is_some_and(|id| outcome.get("id").and_then(Value::as_str) == Some(id))
        });
        let resumed = entry
            .update_from_ready_at
            .as_deref()
            .is_some_and(|baseline| baseline != at);
        let reached_target = version == Some(target_version.as_str());
        if let Some(handoff) = entry.desktop_handoff {
            if handoff != DesktopHandoff::AwaitingReady
                || entry.update_from_ready_at.as_deref() == Some(at)
            {
                return None;
            }
            entry.update = if reached_target {
                UpdateState::Idle
            } else {
                UpdateState::Failed {
                    stage: *stage,
                    from_version: version.unwrap_or(from_version).to_owned(),
                    target_version: target_version.clone(),
                    message: "The desktop app restarted without reaching the prepared version."
                        .to_owned(),
                }
            };
            entry.desktop_handoff = None;
            return entry.update_token.take();
        }
        let status = matching
            .and_then(|outcome| outcome.get("status"))
            .and_then(Value::as_str);
        let committed = matching.is_some_and(|outcome| {
            status == Some("committed")
                && outcome.get("targetVersion").and_then(Value::as_str)
                    == Some(target_version.as_str())
                && reached_target
        });
        let reached_legacy_target =
            entry.update_id.is_none() && *stage == UpdateStage::Resuming && reached_target;
        if matching.is_none() && !resumed && !reached_legacy_target {
            return None;
        }
        entry.update = if committed || reached_legacy_target {
            UpdateState::Idle
        } else {
            UpdateState::Failed {
                stage: UpdateStage::Resuming,
                from_version: version.unwrap_or(from_version).to_owned(),
                target_version: target_version.clone(),
                message: if status == Some("rolled-back") {
                    "The service launcher rolled back the update.".to_owned()
                } else {
                    "The server resumed without committing the requested version.".to_owned()
                },
            }
        };
        entry.update_id = None;
        entry.update_token.take()
    });
    if let Some(token) = settled {
        if let Ok(mut updates) = registry().pending_updates.lock() {
            updates.remove(&token);
        }
        changed();
    }
}

pub fn on_transport_loss(environment_id: &str, reason: &str) {
    let releases: Vec<_> = registry()
        .release_tokens
        .lock()
        .map(|requests| {
            requests
                .iter()
                .filter_map(|(&token, request)| {
                    (request.environment_id == environment_id).then_some(token)
                })
                .collect()
        })
        .unwrap_or_default();
    for token in releases {
        finish_release(token, Err(reason.to_owned()));
    }
    if let Ok(mut entries) = registry().entries.lock()
        && let Some(entry) = entries.get_mut(environment_id)
        && entry.desktop_handoff.is_some()
    {
        entry.desktop_handoff = Some(DesktopHandoff::AwaitingReady);
        if let UpdateState::Running { stage, .. } = &mut entry.update {
            *stage = UpdateStage::Resuming;
        }
        changed();
        return;
    }
    if let Some(token) = get(environment_id).and_then(|machine| machine.update_token) {
        let _ = on_call(token, CallEvent::Failed(reason.to_owned()));
    }
}

pub fn on_update_timeout(token: u64) {
    if let Ok(mut entries) = registry().entries.lock()
        && let Some(entry) = entries
            .values_mut()
            .find(|entry| entry.update_token == Some(token))
        && let UpdateState::Running {
            stage,
            from_version,
            target_version,
        } = &entry.update
    {
        entry.update = UpdateState::Failed {
            stage: *stage,
            from_version: from_version.clone(),
            target_version: target_version.clone(),
            message: "The server did not confirm the update before the wait ended.".to_owned(),
        };
        entry.update_token = None;
        entry.update_id = None;
        entry.desktop_handoff = None;
        changed();
    }
    if let Ok(mut updates) = registry().pending_updates.lock() {
        updates.remove(&token);
    }
}

fn looks_like_transport_loss(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    [
        "socket",
        "websocket",
        "connection",
        "closed",
        "close",
        "eof",
        "reset",
        "broken pipe",
        "network",
        "transport",
        "channel",
        "interrupted",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionMismatch {
    pub client_version: String,
    pub server_version: String,
}

fn version_core(version: &str) -> &str {
    version
        .find(['-', '+'])
        .map_or(version, |index| &version[..index])
}

/// `resolveVersionMismatch`: only a server behind the client is a mismatch.
pub fn resolve_version_mismatch(
    server_version: Option<&str>,
    client_version: &str,
) -> Option<VersionMismatch> {
    let server_version = server_version?.trim();
    let client_version = client_version.trim();
    if server_version.is_empty() || client_version.is_empty() {
        return None;
    }
    let server_core = version_core(server_version);
    let client_core = version_core(client_version);
    let compare_nightly = parse_semver(server_version).is_some_and(|parsed| {
        parsed
            .prerelease
            .first()
            .is_some_and(|part| part == "nightly")
    }) && parse_semver(client_version).is_some_and(|parsed| {
        parsed
            .prerelease
            .first()
            .is_some_and(|part| part == "nightly")
    });
    let server_is_behind = match (parse_semver(server_core), parse_semver(client_core)) {
        (Some(_), Some(_)) => {
            let (left, right) = if compare_nightly {
                (server_version, client_version)
            } else {
                (server_core, client_core)
            };
            compare_semver(left, right) == Ordering::Less
        }
        _ => server_version != client_version,
    };
    server_is_behind.then(|| VersionMismatch {
        client_version: client_version.to_owned(),
        server_version: server_version.to_owned(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Semver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<String>,
}

fn parse_semver(value: &str) -> Option<Semver> {
    let value = value.trim();
    let value = value.split('+').next().unwrap_or(value);
    let value = value.strip_prefix('v').unwrap_or(value);
    let mut parts = value.splitn(2, '-');
    let main = parts.next().unwrap_or_default();
    let prerelease = parts
        .next()
        .map(|rest| {
            rest.split('.')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut segments: Vec<&str> = main
        .split('.')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    while segments.len() < 3 {
        segments.push("0");
    }
    if segments.len() != 3 {
        return None;
    }
    let number = |segment: &str| {
        segment
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| segment.parse::<u64>().ok())
            .flatten()
    };
    Some(Semver {
        major: number(segments[0])?,
        minor: number(segments[1])?,
        patch: number(segments[2])?,
        prerelease,
    })
}

fn compare_identifier(left: &str, right: &str) -> Ordering {
    let numeric = |value: &str| {
        value
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| value.parse::<u64>().ok())
            .flatten()
    };
    match (numeric(left), numeric(right)) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => left.cmp(right),
    }
}

/// `compareSemverVersions`, with the same lexical fallback for unparseable versions.
pub fn compare_semver(left: &str, right: &str) -> Ordering {
    let (Some(left), Some(right)) = (parse_semver(left), parse_semver(right)) else {
        return left.cmp(right);
    };
    match left
        .major
        .cmp(&right.major)
        .then(left.minor.cmp(&right.minor))
        .then(left.patch.cmp(&right.patch))
    {
        Ordering::Equal => {}
        other => return other,
    }
    match (left.prerelease.is_empty(), right.prerelease.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for index in 0..left.prerelease.len().max(right.prerelease.len()) {
        match (left.prerelease.get(index), right.prerelease.get(index)) {
            (Some(left), Some(right)) => match compare_identifier(left, right) {
                Ordering::Equal => {}
                other => return other,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
    Ordering::Equal
}

fn release_channel_of(version: &str) -> ReleaseChannel {
    let Some((_, prerelease)) = version.split_once('-') else {
        return ReleaseChannel::Stable;
    };
    let prerelease = prerelease.split('+').next().unwrap_or(prerelease);
    let mut parts = prerelease.split('.');
    let channel = parts.next().unwrap_or_default();
    let date = parts.next().unwrap_or_default();
    let build = parts.next().unwrap_or_default();
    let matches = date.len() == 8
        && date.bytes().all(|byte| byte.is_ascii_digit())
        && !build.is_empty()
        && build.bytes().all(|byte| byte.is_ascii_digit())
        && parts.next().is_none();
    match channel {
        "nightly" if matches => ReleaseChannel::Nightly,
        "preview" if matches => ReleaseChannel::Preview,
        _ => ReleaseChannel::Stable,
    }
}

fn desktop_channel_of(version: &str) -> ReleaseChannel {
    match release_channel_of(version) {
        ReleaseChannel::Nightly => ReleaseChannel::Nightly,
        _ => ReleaseChannel::Stable,
    }
}

pub fn crosses_release_track(from_version: &str, to_version: &str) -> bool {
    let from = release_channel_of(from_version);
    let to = release_channel_of(to_version);
    from != to && from != ReleaseChannel::Preview && to != ReleaseChannel::Preview
}

fn is_on_track(version: &str, channel: UpdateChannel) -> bool {
    parse_semver(version).is_some()
        && release_channel_of(version) != ReleaseChannel::Preview
        && desktop_channel_of(version) == channel.release_channel()
}

pub(crate) fn awaits_track_switch(machine: &Machine, channel: UpdateChannel) -> bool {
    machine.connected
        && machine.maintain
        && machine
            .descriptor
            .server_version
            .as_deref()
            .is_some_and(|version| {
                parse_semver(version).is_some() && !is_on_track(version, channel)
            })
        && track_switch_move(&machine.descriptor, false).is_ok()
}

fn track_switch_move(
    descriptor: &Descriptor,
    same_track: bool,
) -> Result<SelfUpdateCapability, String> {
    if release_channel_of(descriptor.server_version.as_deref().unwrap_or_default())
        == ReleaseChannel::Preview
    {
        return Err("runs a preview build".to_owned());
    }
    let Some(self_update) = descriptor.self_update else {
        return Err("needs a manual update".to_owned());
    };
    if self_update != SelfUpdateCapability::DesktopManaged {
        return Ok(self_update);
    }
    if !descriptor.desktop_app_update || !descriptor.desktop_app_channel_switch {
        return Err("change the update track on that machine".to_owned());
    }
    if !same_track && descriptor.platform_os.as_deref() == Some("darwin") {
        return Err("switch the Mac app on that Mac".to_owned());
    }
    Ok(self_update)
}

fn migration_block(
    from_version: &str,
    release: &NpmRelease,
    current_migration: Option<i64>,
    channel: UpdateChannel,
) -> Option<String> {
    if desktop_channel_of(from_version) == channel.release_channel() {
        return None;
    }
    let from = UpdateChannel::Latest.label_for(desktop_channel_of(from_version));
    let to = channel.label();
    let Some(current_migration) = current_migration else {
        return Some(format!(
            "its server predates database checks; update it on {from} first"
        ));
    };
    let Some(target_migration) = release.database_migration else {
        return Some(format!(
            "{} predates database checks; wait for a newer {to} release",
            release.version
        ));
    };
    (current_migration > target_migration).then(|| {
        format!(
            "its database has changes {} does not support yet; stay on {from} until {to} has them",
            release.version
        )
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedUpdate {
    pub environment_id: String,
    pub label: String,
    pub from_version: String,
    pub target_version: String,
    pub channel: Option<UpdateChannel>,
    pub target_database_migration: Option<i64>,
    pub allow_track_crossing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewRow {
    pub environment_id: String,
    pub label: String,
    pub target_version: Option<String>,
    pub note: String,
    pub skipped: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdatePlan {
    pub rows: Vec<ReviewRow>,
    pub updates: Vec<PlannedUpdate>,
}

impl UpdatePlan {
    fn push(&mut self, machine: &Machine, target: Option<PlannedUpdate>, note: String) {
        self.rows.push(ReviewRow {
            environment_id: machine.id.clone(),
            label: machine.label.clone(),
            target_version: target.as_ref().map(|target| target.target_version.clone()),
            note,
            skipped: target.is_none(),
        });
        self.updates.extend(target);
    }
}

/// Regular update-all planning to one target version, as `collectServerUpdateTargets` does.
pub fn plan_updates(machines: &[Machine], target_version: &str) -> UpdatePlan {
    let mut plan = UpdatePlan::default();
    for machine in machines {
        let Some(server_version) = machine.descriptor.server_version.as_deref() else {
            continue;
        };
        if resolve_version_mismatch(Some(server_version), target_version).is_none() {
            continue;
        }
        if !machine.connected {
            plan.push(machine, None, "not connected".to_owned());
            continue;
        }
        if !machine.maintain {
            plan.push(machine, None, "no permission".to_owned());
            continue;
        }
        if machine.update.is_running() {
            plan.push(machine, None, "already updating".to_owned());
            continue;
        }
        if let Some(denial) = machine.descriptor.client_update_denial(target_version) {
            plan.push(machine, None, denial);
            continue;
        }
        if machine.descriptor.self_update.is_none() {
            plan.push(machine, None, "needs a manual update".to_owned());
            continue;
        }
        if !machine.descriptor.supports_client_update() {
            plan.push(machine, None, "update T3 Code on that machine".to_owned());
            continue;
        }
        let server_channel = release_channel_of(server_version);
        let target_channel = release_channel_of(target_version);
        if server_channel != target_channel {
            plan.push(
                machine,
                None,
                format!(
                    "on the {} channel",
                    UpdateChannel::Latest.label_for(server_channel)
                ),
            );
            continue;
        }
        plan.push(
            machine,
            Some(PlannedUpdate {
                environment_id: machine.id.clone(),
                label: machine.label.clone(),
                from_version: server_version.to_owned(),
                target_version: target_version.to_owned(),
                channel: None,
                target_database_migration: None,
                allow_track_crossing: false,
            }),
            format!("update to {target_version}"),
        );
    }
    plan
}

/// Track-switch planning for the About Review action, as `collectChannelSwitchTargets` does.
pub fn plan_track_switch(
    machines: &[Machine],
    release: &NpmRelease,
    channel: UpdateChannel,
) -> UpdatePlan {
    let mut plan = UpdatePlan::default();
    for machine in machines {
        let Some(server_version) = machine.descriptor.server_version.as_deref() else {
            plan.push(machine, None, "still loading".to_owned());
            continue;
        };
        if !is_on_track(&release.version, channel) {
            plan.push(
                machine,
                None,
                "the registry release is on a different track".to_owned(),
            );
            continue;
        }
        if !machine.connected {
            plan.push(machine, None, "not connected".to_owned());
            continue;
        }
        if !machine.maintain {
            plan.push(machine, None, "no permission".to_owned());
            continue;
        }
        if machine.update.is_running() {
            plan.push(machine, None, "already updating".to_owned());
            continue;
        }
        if let Some(denial) = machine.descriptor.managed.denial(Some(&release.version)) {
            plan.push(machine, None, denial);
            continue;
        }
        let same_track = is_on_track(server_version, channel);
        let self_update = match track_switch_move(&machine.descriptor, same_track) {
            Ok(self_update) => self_update,
            Err(reason) => {
                plan.push(machine, None, reason);
                continue;
            }
        };
        let desktop = self_update == SelfUpdateCapability::DesktopManaged;
        let track_only = same_track
            && resolve_version_mismatch(Some(server_version), &release.version).is_none();
        if track_only && !desktop {
            plan.push(machine, None, format!("already on {}", channel.label()));
            continue;
        }
        if let Some(reason) = migration_block(
            server_version,
            release,
            machine.descriptor.database_migration,
            channel,
        ) {
            plan.push(machine, None, reason);
            continue;
        }
        if self_update == SelfUpdateCapability::BootService
            && compare_semver(&release.version, server_version) != Ordering::Greater
        {
            plan.push(
                machine,
                None,
                format!(
                    "run `t3 update --channel {} --allow-downgrade` there",
                    if channel == UpdateChannel::Nightly {
                        "nightly"
                    } else {
                        "stable"
                    }
                ),
            );
            continue;
        }
        let target_version = if track_only {
            server_version
        } else {
            &release.version
        };
        let note = if track_only {
            format!("save the {} track", channel.label())
        } else if desktop {
            format!(
                "update the desktop app to {target_version} or newer on {}",
                channel.label()
            )
        } else {
            format!("switch to {target_version}")
        };
        plan.push(
            machine,
            Some(PlannedUpdate {
                environment_id: machine.id.clone(),
                label: machine.label.clone(),
                from_version: server_version.to_owned(),
                target_version: target_version.to_owned(),
                channel: desktop.then_some(channel),
                target_database_migration: release.database_migration,
                allow_track_crossing: true,
            }),
            note,
        );
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, version: &str) -> Machine {
        let mut machine = Machine::new(id.to_owned(), id.to_owned());
        machine.connected = true;
        machine.maintain = true;
        machine.descriptor.server_version = Some(version.to_owned());
        machine.descriptor.self_update = Some(SelfUpdateCapability::BootService);
        machine.descriptor.self_update_progress = true;
        machine.descriptor.database_migration = Some(4);
        machine
    }

    #[test]
    fn version_mismatch_only_reports_a_server_behind_the_client() {
        assert!(resolve_version_mismatch(Some("1.2.3"), "1.2.4").is_some());
        assert!(resolve_version_mismatch(Some("1.2.4"), "1.2.3").is_none());
        assert!(
            resolve_version_mismatch(Some("1.2.3-nightly.20261201.1"), "1.2.3-nightly.20261201.2")
                .is_some()
        );
        assert!(
            resolve_version_mismatch(Some("1.2.3-nightly.20261201.2"), "1.2.3-nightly.20261201.1")
                .is_none()
        );
        assert!(resolve_version_mismatch(Some("1.2.3-nightly.20261201.1"), "1.2.4").is_some());
        assert!(resolve_version_mismatch(None, "1.2.3").is_none());
    }

    #[test]
    fn release_channels_match_the_web_patterns() {
        assert_eq!(release_channel_of("1.2.3"), ReleaseChannel::Stable);
        assert_eq!(
            release_channel_of("1.2.3-nightly.20261201.2"),
            ReleaseChannel::Nightly
        );
        assert_eq!(
            release_channel_of("1.2.3-preview.20261201.2"),
            ReleaseChannel::Preview
        );
        assert_eq!(
            release_channel_of("1.2.3-nightly.20261201"),
            ReleaseChannel::Stable
        );
        assert!(crosses_release_track("1.2.3", "1.2.3-nightly.20261201.2"));
        assert!(!crosses_release_track("1.2.3-preview.20261201.2", "1.2.3"));
    }

    #[test]
    fn descriptor_reads_capabilities_and_managed_update_limits() {
        let policy: crate::providers::ManagedPolicy = serde_json::from_value(json!({
            "organization": "Acme",
            "limits": {"updates": {"mode": "off", "allowNightly": false}}
        }))
        .unwrap();
        let descriptor = Descriptor::decode(
            &json!({
                "environment": {
                    "serverVersion": "1.0.0",
                    "databaseMigration": 7,
                    "capabilities": {
                        "serverSelfUpdate": "boot-service",
                        "serverSelfUpdateProgress": true,
                        "npmReleaseLookup": true
                    }
                }
            }),
            Some(&policy),
        );
        assert_eq!(descriptor.server_version.as_deref(), Some("1.0.0"));
        assert_eq!(descriptor.database_migration, Some(7));
        assert_eq!(
            descriptor.self_update,
            Some(SelfUpdateCapability::BootService)
        );
        assert!(descriptor.self_update_progress);
        assert!(descriptor.npm_release_lookup);
        assert!(descriptor.managed.off);
        assert!(descriptor.managed.nightly_denied);
        assert_eq!(descriptor.managed.organization.as_deref(), Some("Acme"));
    }

    #[test]
    fn update_plan_skips_manual_managed_and_cross_track_machines() {
        let mut manual = machine("manual", "1.0.0");
        manual.descriptor.self_update = None;
        let mut managed = machine("managed", "1.0.0");
        managed.descriptor.managed = ManagedUpdates {
            organization: Some("Acme".into()),
            off: true,
            nightly_denied: false,
        };
        let mut read_only = machine("read-only", "1.0.0");
        read_only.maintain = false;
        let nightly = machine("nightly", "1.0.0-nightly.20261201.1");
        let eligible = machine("eligible", "1.0.0");
        let current = machine("current", "2.0.0");
        let plan = plan_updates(
            &[manual, managed, read_only, nightly, eligible, current],
            "1.1.0",
        );
        assert_eq!(
            plan.updates
                .iter()
                .map(|update| update.environment_id.as_str())
                .collect::<Vec<_>>(),
            ["eligible"]
        );
        assert!(
            plan.rows
                .iter()
                .any(|row| row.environment_id == "manual" && row.note == "needs a manual update")
        );
        assert!(
            plan.rows
                .iter()
                .any(|row| row.environment_id == "managed" && row.note.contains("Acme"))
        );
        assert!(
            plan.rows
                .iter()
                .any(|row| row.environment_id == "read-only" && row.note == "no permission")
        );
        assert!(
            plan.rows
                .iter()
                .any(|row| row.environment_id == "nightly" && row.note.contains("Nightly"))
        );
        assert!(!plan.rows.iter().any(|row| row.environment_id == "current"));
    }

    #[test]
    fn desktop_managed_client_updates_require_the_advertised_desktop_control() {
        let mut descriptor = Descriptor {
            self_update: Some(SelfUpdateCapability::DesktopManaged),
            ..Default::default()
        };
        assert!(!descriptor.supports_client_update());
        assert!(!descriptor.can_self_update());

        descriptor.desktop_app_update = true;
        assert!(descriptor.supports_client_update());
        assert!(!descriptor.can_self_update());

        descriptor.managed = ManagedUpdates {
            organization: Some("Acme".into()),
            off: true,
            nightly_denied: false,
        };
        assert_eq!(
            descriptor.client_update_denial("1.1.0").as_deref(),
            Some("Acme manages T3 Code updates.")
        );

        // The desktop app chooses its own release, so the client target's track is not policy.
        descriptor.managed = ManagedUpdates {
            organization: Some("Acme".into()),
            off: false,
            nightly_denied: true,
        };
        assert!(
            descriptor
                .client_update_denial("1.1.0-nightly.20261201.1")
                .is_none()
        );
        let mut boot = descriptor.clone();
        boot.self_update = Some(SelfUpdateCapability::BootService);
        assert!(
            boot.client_update_denial("1.1.0-nightly.20261201.1")
                .is_some()
        );
    }

    #[test]
    fn update_plan_includes_desktop_managed_hosts_with_the_desktop_control() {
        let mut desktop = machine("desktop", "1.0.0");
        desktop.descriptor.self_update = Some(SelfUpdateCapability::DesktopManaged);
        desktop.descriptor.desktop_app_update = true;
        let mut old_desktop = machine("old-desktop", "1.0.0");
        old_desktop.descriptor.self_update = Some(SelfUpdateCapability::DesktopManaged);
        let eligible = machine("eligible", "1.0.0");
        let plan = plan_updates(&[desktop, old_desktop, eligible], "1.1.0");
        assert_eq!(
            plan.updates
                .iter()
                .map(|update| update.environment_id.as_str())
                .collect::<Vec<_>>(),
            ["desktop", "eligible"]
        );
        assert!(plan.rows.iter().any(|row| {
            row.environment_id == "old-desktop" && row.note == "update T3 Code on that machine"
        }));
    }

    #[test]
    fn track_switch_checks_database_migrations_and_desktop_limits() {
        let release = NpmRelease {
            version: "2.0.0-nightly.20261202.1".into(),
            database_migration: Some(5),
        };
        let mut old_db = machine("old-db", "1.0.0");
        old_db.descriptor.database_migration = Some(6);
        let mut old_server = machine("old-server", "1.0.0");
        old_server.descriptor.database_migration = None;
        let mut mac = machine("mac", "1.0.0");
        mac.descriptor.self_update = Some(SelfUpdateCapability::DesktopManaged);
        mac.descriptor.desktop_app_update = true;
        mac.descriptor.desktop_app_channel_switch = true;
        mac.descriptor.platform_os = Some("darwin".into());
        let mut desktop = machine("desktop", "1.0.0");
        desktop.descriptor.self_update = Some(SelfUpdateCapability::DesktopManaged);
        desktop.descriptor.desktop_app_update = true;
        desktop.descriptor.desktop_app_channel_switch = true;
        desktop.descriptor.platform_os = Some("linux".into());
        let eligible = machine("eligible", "1.0.0");
        let plan = plan_track_switch(
            &[old_db, old_server, mac, desktop, eligible],
            &release,
            UpdateChannel::Nightly,
        );
        let targets = plan
            .updates
            .iter()
            .map(|update| update.environment_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(targets, ["desktop", "eligible"]);
        assert!(
            plan.updates
                .iter()
                .any(|update| update.environment_id == "desktop"
                    && update.channel == Some(UpdateChannel::Nightly))
        );
        assert!(plan.rows.iter().any(|row| {
            row.environment_id == "old-db" && row.note.contains("does not support yet")
        }));
        assert!(plan.rows.iter().any(|row| {
            row.environment_id == "old-server" && row.note.contains("predates database checks")
        }));
        assert!(
            plan.rows
                .iter()
                .any(|row| row.environment_id == "mac"
                    && row.note == "switch the Mac app on that Mac")
        );
    }

    #[test]
    fn desktop_track_only_and_managed_lock_do_not_issue_install_tokens() {
        let id = "desktop-track-only";
        let version = "2.0.0";
        let mut descriptor = Descriptor {
            server_version: Some(version.to_owned()),
            database_migration: Some(4),
            self_update: Some(SelfUpdateCapability::DesktopManaged),
            desktop_app_update: true,
            desktop_app_channel_switch: true,
            managed: ManagedUpdates {
                nightly_denied: true,
                ..Default::default()
            },
            ..Default::default()
        };
        upsert_descriptor(id, "Desktop", true, descriptor.clone());
        set_maintain(id, true);
        let (sender, calls) = async_channel::unbounded();
        let release = NpmRelease {
            version: version.to_owned(),
            database_migration: Some(4),
        };
        let plan = plan_track_switch(&[get(id).unwrap()], &release, UpdateChannel::Latest);
        assert_eq!(plan.rows[0].note, "save the Stable track");
        assert_eq!(plan.updates[0].channel, Some(UpdateChannel::Latest));
        upsert_descriptor(
            id,
            "Desktop",
            true,
            Descriptor {
                server_version: Some("1.9.0".to_owned()),
                ..descriptor.clone()
            },
        );
        assert!(start_reviewed_update(&plan.updates[0], sender.clone()).is_err());
        assert!(calls.is_empty());
        upsert_descriptor(id, "Desktop", true, descriptor.clone());
        let request = || UpdateRequest {
            environment_id: id.to_owned(),
            target_version: version.to_owned(),
            channel: Some(UpdateChannel::Latest),
            target_database_migration: Some(4),
            allow_track_crossing: true,
        };
        start_reviewed_update(&plan.updates[0], sender.clone()).unwrap();
        let Action::Call { token, payload, .. } = calls.try_recv().unwrap() else {
            panic!("expected a stable track request");
        };
        assert_eq!(payload["channel"], "latest");
        assert!(
            on_call(
                token,
                CallEvent::Done(json!({
                    "method": "desktop-app", "targetVersion": version,
                }))
            )
            .is_none()
        );
        assert_eq!(get(id).unwrap().update, UpdateState::Idle);

        descriptor.managed.off = true;
        upsert_descriptor(id, "Desktop", true, descriptor);
        assert!(
            start_update(request(), sender)
                .unwrap_err()
                .contains("manages T3 Code updates")
        );
        assert!(calls.is_empty());
        remove(id);
    }

    #[test]
    fn desktop_handoff_requires_a_valid_result_and_surfaces_install_refusal() {
        let id = "desktop-install-refusal";
        let version = "1.1.0";
        let descriptor = Descriptor {
            server_version: Some("1.0.0".to_owned()),
            self_update: Some(SelfUpdateCapability::DesktopManaged),
            desktop_app_update: true,
            ..Default::default()
        };
        upsert_descriptor(id, "Desktop", true, descriptor);
        set_maintain(id, true);
        let (sender, calls) = async_channel::unbounded();
        let request = || UpdateRequest {
            environment_id: id.to_owned(),
            target_version: version.to_owned(),
            channel: None,
            target_database_migration: None,
            allow_track_crossing: false,
        };
        let prepare = || {
            start_update(request(), sender.clone()).unwrap();
            let Action::Call { token, .. } = calls.try_recv().unwrap() else {
                panic!("expected an update request");
            };
            token
        };
        let token = prepare();
        assert!(
            on_call(
                token,
                CallEvent::Done(json!({
                    "method": "desktop-app", "targetVersion": version,
                }))
            )
            .is_none()
        );
        assert!(
            matches!(get(id).unwrap().update, UpdateState::Failed { message, .. }
            if message.contains("did not return an install token"))
        );
        let prepared = || {
            CallEvent::Done(json!({
                "method": "desktop-app", "targetVersion": version, "desktopUpdateToken": "prepared"
            }))
        };
        let token = prepare();
        set_maintain(id, false);
        assert!(on_call(token, prepared()).is_none());
        assert!(
            matches!(get(id).unwrap().update, UpdateState::Failed { message, .. }
            if message.contains("session on this environment cannot install"))
        );
        set_maintain(id, true);
        let token = prepare();
        assert_eq!(on_call(token, prepared()).as_deref(), Some("prepared"));
        on_desktop_commit_failure(token, "Could not reach the desktop app.".to_owned());
        assert!(matches!(get(id).unwrap().update,
            UpdateState::Failed { stage: UpdateStage::Installing, message, .. }
            if message == "Could not reach the desktop app."));
        remove(id);
    }

    #[test]
    fn progress_events_are_scoped_to_their_environment_and_preserve_the_other() {
        upsert_descriptor("scope-a", "A", true, machine("scope-a", "1.0.0").descriptor);
        upsert_descriptor("scope-b", "B", true, machine("scope-b", "1.0.0").descriptor);
        set_maintain("scope-a", true);
        let (sender, calls) = async_channel::unbounded();
        start_update(
            UpdateRequest {
                environment_id: "scope-a".into(),
                target_version: "1.1.0".into(),
                channel: None,
                target_database_migration: None,
                allow_track_crossing: false,
            },
            sender,
        )
        .unwrap();
        let action = calls.try_recv().unwrap();
        let Action::Call { token, call, .. } = action else {
            panic!("expected a call");
        };
        assert_eq!(call, Call::UpdateServerWithProgress);
        on_call(
            token,
            CallEvent::Progress(json!({"type": "progress", "stage": "installing"})),
        );
        assert!(matches!(
            get("scope-a").unwrap().update,
            UpdateState::Running {
                stage: UpdateStage::Installing,
                ..
            }
        ));
        assert_eq!(get("scope-b").unwrap().update, UpdateState::Idle);
        on_call(
            token,
            CallEvent::Failed("Server update failed: disk full".into()),
        );
        assert!(matches!(
            get("scope-a").unwrap().update,
            UpdateState::Failed { .. }
        ));
        assert_eq!(get("scope-b").unwrap().update, UpdateState::Idle);
    }

    #[test]
    fn handoff_after_progress_keeps_waiting_for_the_new_server_version() {
        upsert_descriptor(
            "handoff-a",
            "A",
            true,
            machine("handoff-a", "1.0.0").descriptor,
        );
        set_maintain("handoff-a", true);
        let (sender, calls) = async_channel::unbounded();
        start_update(
            UpdateRequest {
                environment_id: "handoff-a".into(),
                target_version: "1.1.0".into(),
                channel: None,
                target_database_migration: None,
                allow_track_crossing: false,
            },
            sender,
        )
        .unwrap();
        let Action::Call { token, .. } = calls.try_recv().unwrap() else {
            panic!("expected a call");
        };
        on_call(
            token,
            CallEvent::Progress(json!({"type": "progress", "stage": "downloading"})),
        );
        on_call(token, CallEvent::Failed("websocket closed".into()));
        assert!(matches!(
            get("handoff-a").unwrap().update,
            UpdateState::Running {
                stage: UpdateStage::Resuming,
                ..
            }
        ));
        upsert_descriptor(
            "handoff-a",
            "A",
            true,
            machine("handoff-a", "1.1.0").descriptor,
        );
        assert_eq!(get("handoff-a").unwrap().update, UpdateState::Idle);
    }

    #[test]
    fn release_lookup_decodes_the_npm_release() {
        let (sender, calls) = async_channel::unbounded();
        lookup_release("release-a", "test-nightly", sender);
        assert_eq!(release("test-nightly"), Some(ReleaseLookup::Loading));
        let Action::Call {
            token,
            call,
            payload,
            ..
        } = calls.try_recv().unwrap()
        else {
            panic!("expected a call");
        };
        assert_eq!(call, Call::GetNpmRelease);
        assert_eq!(payload, json!({"spec": "test-nightly"}));
        on_call(
            token,
            CallEvent::Done(json!({"version": "2.0.0-nightly.20261202.1", "databaseMigration": 5})),
        );
        assert_eq!(
            release("test-nightly"),
            Some(ReleaseLookup::Found(Some(NpmRelease {
                version: "2.0.0-nightly.20261202.1".into(),
                database_migration: Some(5),
            })))
        );
    }

    #[test]
    fn launcher_rollback_is_reported_for_the_accepted_update() {
        let id = "test-launcher-rollback";
        upsert_descriptor(id, "Machine", true, machine(id, "1.0.0").descriptor);
        set_maintain(id, true);
        on_lifecycle_event(
            id,
            &json!({"type": "ready", "payload": {
                "at": "2026-01-01T00:00:00Z",
                "environment": {"serverVersion": "1.0.0"}
            }}),
        );
        let (sender, calls) = async_channel::unbounded();
        start_update(
            UpdateRequest {
                environment_id: id.into(),
                target_version: "1.1.0".into(),
                channel: None,
                target_database_migration: None,
                allow_track_crossing: false,
            },
            sender,
        )
        .unwrap();
        let Action::Call { token, .. } = calls.try_recv().unwrap() else {
            panic!("expected update call")
        };
        on_call(
            token,
            CallEvent::Progress(json!({"type": "complete", "result": {
                "targetVersion": "1.1.0", "method": "boot-service", "updateId": "requested-update"
            }})),
        );
        on_call(token, CallEvent::Done(Value::Null));
        upsert_descriptor(id, "Machine", true, machine(id, "1.1.0").descriptor);
        assert!(get(id).unwrap().update.is_running());
        on_lifecycle_event(
            id,
            &json!({"type": "ready", "payload": {
                "at": "2026-01-01T00:01:00Z",
                "environment": {"serverVersion": "1.0.0"},
                "updateOutcome": {"id": "requested-update", "targetVersion": "1.1.0", "status": "rolled-back"}
            }}),
        );
        assert!(matches!(get(id).unwrap().update,
            UpdateState::Failed { stage: UpdateStage::Resuming, message, .. } if message.contains("rolled back")));
        remove(id);
    }
}
