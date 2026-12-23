//! Native GPUI app updates from a signed release feed.
//!
//! The feed is a signed envelope, not a trusted URL: its payload names the release assets and
//! their SHA-256. The packaged app pins the public key, so a compromised release host cannot
//! replace an update without the release signing key. Unsigned or misdirected feeds fail closed.

use crate::server_maintenance::UpdateChannel;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
#[cfg(test)]
use p256::ecdsa::SigningKey;
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tokio::sync::{mpsc, watch};

pub const PRODUCT: &str = "t3-code-gpui";
pub const UPDATE_CONFIG_FILE: &str = "gpui-update.json";
const SIGNING_CONTEXT: &[u8] = b"T3 Code GPUI update feed\n";
const MAX_FEED_BYTES: usize = 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;

pub fn current_version() -> &'static str {
    env!("T3CODE_GPUI_VERSION")
}

pub fn channel_of(version: &str) -> UpdateChannel {
    let core = version.split('+').next().unwrap_or(version);
    let Some((prefix, suffix)) = core.split_once('-') else {
        return UpdateChannel::Latest;
    };
    let mut parts = suffix.split('.');
    let channel = parts.next().unwrap_or_default();
    let date = parts.next().unwrap_or_default();
    let build = parts.next().unwrap_or_default();
    let release_shape = !prefix.is_empty()
        && date.len() == 8
        && date.bytes().all(|byte| byte.is_ascii_digit())
        && !build.is_empty()
        && build.bytes().all(|byte| byte.is_ascii_digit())
        && parts.next().is_none();
    match channel {
        "nightly" if release_shape => UpdateChannel::Nightly,
        _ => UpdateChannel::Latest,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Disabled,
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Downloaded,
    Installing,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateAction {
    Check,
    Download,
    Install,
}

impl UpdateAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Check => "Check for Updates",
            Self::Download => "Download",
            Self::Install => "Install",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub enabled: bool,
    pub status: UpdateStatus,
    pub channel: UpdateChannel,
    pub current_version: String,
    pub available_version: Option<String>,
    pub downloaded_version: Option<String>,
    pub download_percent: Option<u8>,
    pub message: Option<String>,
    pub error_context: Option<UpdateAction>,
    pub channel_blocked_by_policy: bool,
    pub restart_required: bool,
}

impl State {
    fn new(channel: UpdateChannel) -> Self {
        Self {
            enabled: true,
            status: UpdateStatus::Idle,
            channel,
            current_version: current_version().to_owned(),
            available_version: None,
            downloaded_version: None,
            download_percent: None,
            message: None,
            error_context: None,
            channel_blocked_by_policy: false,
            restart_required: false,
        }
    }

    pub fn action(&self) -> Option<UpdateAction> {
        if !self.enabled || self.restart_required {
            return None;
        }
        match self.status {
            UpdateStatus::Available => Some(UpdateAction::Download),
            UpdateStatus::Downloaded => Some(UpdateAction::Install),
            UpdateStatus::Error if self.downloaded_version.is_some() => Some(UpdateAction::Install),
            UpdateStatus::Error if self.available_version.is_some() => Some(UpdateAction::Download),
            UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::Error => {
                Some(UpdateAction::Check)
            }
            UpdateStatus::Disabled
            | UpdateStatus::Checking
            | UpdateStatus::Downloading
            | UpdateStatus::Installing => None,
        }
    }

    pub fn button_label(&self) -> String {
        if self.restart_required {
            return "Restarting…".to_owned();
        }
        match self.status {
            UpdateStatus::Checking => "Checking…".to_owned(),
            UpdateStatus::Downloading => match self.download_percent {
                Some(percent) => format!("Downloading… {percent}%"),
                None => "Downloading…".to_owned(),
            },
            UpdateStatus::Installing => "Installing…".to_owned(),
            UpdateStatus::UpToDate => "Up to Date".to_owned(),
            _ => self
                .action()
                .map(UpdateAction::label)
                .unwrap_or("Check for Updates")
                .to_owned(),
        }
    }

    pub fn button_disabled(&self) -> bool {
        self.action().is_none()
    }

    pub fn disabled_reason(&self) -> Option<&str> {
        (!self.enabled)
            .then_some(self.message.as_deref())
            .flatten()
            .or_else(|| {
                (self.status == UpdateStatus::Disabled)
                    .then_some(self.message.as_deref())
                    .flatten()
            })
    }

    pub fn offered_version(&self) -> Option<&str> {
        self.downloaded_version
            .as_deref()
            .or(self.available_version.as_deref())
    }

    fn start_check(&mut self) {
        self.status = UpdateStatus::Checking;
        self.message = None;
        self.error_context = None;
        self.download_percent = None;
    }

    fn fail(&mut self, action: UpdateAction, message: String) {
        self.status = UpdateStatus::Error;
        self.message = Some(message);
        self.error_context = Some(action);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdatePolicy {
    pub organization: Option<String>,
    pub off: bool,
    pub nightly_denied: bool,
}

impl UpdatePolicy {
    pub fn from_managed(policy: Option<&crate::providers::ManagedPolicy>) -> Self {
        let Some(policy) = policy else {
            return Self::default();
        };
        Self {
            organization: Some(policy.organization.clone()),
            off: policy.updates_off(),
            nightly_denied: policy.nightly_updates_denied(),
        }
    }

    fn denial(&self, channel: UpdateChannel) -> Option<String> {
        let organization = self.organization.as_deref().unwrap_or("Your organization");
        if self.off {
            return Some(format!("{organization} manages T3 Code updates."));
        }
        if channel == UpdateChannel::Nightly && self.nightly_denied {
            return Some(format!(
                "{organization} manages T3 Code updates. Only stable releases can be installed."
            ));
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateConfig {
    pub public_key: Vec<u8>,
    pub stable_feed: Option<String>,
    pub nightly_feed: Option<String>,
}

impl UpdateConfig {
    pub fn parse(text: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Document {
            schema: u32,
            product: Option<String>,
            #[serde(rename = "publicKey")]
            public_key: String,
            feeds: Feeds,
        }
        #[derive(Deserialize)]
        struct Feeds {
            stable: Option<String>,
            nightly: Option<String>,
        }

        let document: Document = serde_json::from_str(text)
            .map_err(|_| "The update configuration is not valid JSON.".to_owned())?;
        if document.schema != 1 {
            return Err("The update configuration uses an unsupported version.".to_owned());
        }
        if document
            .product
            .as_deref()
            .is_some_and(|product| product != PRODUCT)
        {
            return Err("The update configuration belongs to another product.".to_owned());
        }
        let public_key = B64
            .decode(document.public_key.trim())
            .map_err(|_| "The update public key is invalid.".to_owned())?;
        VerifyingKey::from_sec1_bytes(&public_key)
            .map_err(|_| "The update public key is invalid.".to_owned())?;
        let stable_feed = document
            .feeds
            .stable
            .map(|url| trusted_feed_url(&url))
            .transpose()?;
        let nightly_feed = document
            .feeds
            .nightly
            .map(|url| trusted_feed_url(&url))
            .transpose()?;
        if stable_feed.is_none() && nightly_feed.is_none() {
            return Err("The update configuration has no update feed.".to_owned());
        }
        Ok(Self {
            public_key,
            stable_feed,
            nightly_feed,
        })
    }

    pub fn feed_url(&self, channel: UpdateChannel) -> Option<&str> {
        match channel {
            UpdateChannel::Latest => self.stable_feed.as_deref(),
            UpdateChannel::Nightly => self.nightly_feed.as_deref(),
        }
    }

    pub fn load() -> Option<Self> {
        let path = bundled_config_path()?;
        let text = std::fs::read_to_string(path).ok()?;
        Self::parse(&text).ok()
    }
}

fn trusted_feed_url(value: &str) -> Result<String, String> {
    let url = url::Url::parse(value).map_err(|_| "The update feed URL is invalid.".to_owned())?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return Err("The update feed must use HTTPS.".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("The update feed URL must not contain credentials or a fragment.".to_owned());
    }
    Ok(url.to_string())
}

fn bundled_config_path() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?.canonicalize().ok()?;
    let contents = executable.parent()?.parent()?;
    if contents.file_name()? != "Contents" {
        return None;
    }
    let config = contents.join("Resources").join(UPDATE_CONFIG_FILE);
    config.is_file().then_some(config)
}

pub fn packaged_bundle_path() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?.canonicalize().ok()?;
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    if macos.file_name()? != "MacOS" || contents.file_name()? != "Contents" {
        return None;
    }
    Some(contents.parent()?.to_path_buf())
}

fn platform_disabled_reason() -> Option<&'static str> {
    if !cfg!(target_os = "macos") {
        return Some("Automatic updates for GPUI are only available in the macOS app.");
    }
    if !cfg!(target_arch = "aarch64") {
        return Some("Automatic updates require the Apple Silicon GPUI app.");
    }
    None
}

fn disabled_env_reason() -> Option<String> {
    std::env::var("T3CODE_DISABLE_AUTO_UPDATE")
        .ok()
        .filter(|value| !value.trim().is_empty() && value != "0")
        .map(|_| {
            "Automatic updates are disabled by the T3CODE_DISABLE_AUTO_UPDATE setting.".to_owned()
        })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub platform: String,
    pub arch: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(rename = "t3Version")]
    pub t3_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleasePayload {
    pub schema: u32,
    pub product: String,
    pub channel: String,
    pub version: String,
    #[serde(rename = "releaseDate")]
    pub release_date: String,
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedRelease {
    pub channel: UpdateChannel,
    pub version: String,
    pub release_date: String,
    pub asset: ReleaseAsset,
}

#[derive(Deserialize)]
struct Envelope {
    algorithm: Option<String>,
    payload: String,
    signature: String,
}

pub fn verify_release_envelope(
    bytes: &[u8],
    public_key: &[u8],
    expected_channel: UpdateChannel,
) -> Result<VerifiedRelease, String> {
    let envelope: Envelope = serde_json::from_slice(bytes)
        .map_err(|_| "The update feed is not valid JSON.".to_owned())?;
    if envelope
        .algorithm
        .as_deref()
        .is_some_and(|algorithm| algorithm != "ES256")
    {
        return Err("The update feed uses an unsupported signature algorithm.".to_owned());
    }
    let payload_bytes = B64
        .decode(envelope.payload.trim())
        .map_err(|_| "The update feed payload is invalid.".to_owned())?;
    let signature = B64
        .decode(envelope.signature.trim())
        .map_err(|_| "The update feed signature is invalid.".to_owned())?;
    let signature = Signature::from_slice(&signature)
        .map_err(|_| "The update feed signature is invalid.".to_owned())?;
    let verifying_key = VerifyingKey::from_sec1_bytes(public_key)
        .map_err(|_| "The update public key is invalid.".to_owned())?;
    let mut signed = Vec::with_capacity(SIGNING_CONTEXT.len() + payload_bytes.len());
    signed.extend_from_slice(SIGNING_CONTEXT);
    signed.extend_from_slice(&payload_bytes);
    verifying_key
        .verify(&signed, &signature)
        .map_err(|_| "The update feed signature did not verify.".to_owned())?;

    let payload: ReleasePayload = serde_json::from_slice(&payload_bytes)
        .map_err(|_| "The signed update payload is not valid JSON.".to_owned())?;
    validate_payload(payload, expected_channel)
}

fn validate_payload(
    payload: ReleasePayload,
    expected_channel: UpdateChannel,
) -> Result<VerifiedRelease, String> {
    if payload.schema != 1 || payload.product != PRODUCT {
        return Err("The update feed is for a different product.".to_owned());
    }
    let channel = match payload.channel.as_str() {
        "latest" | "stable" => UpdateChannel::Latest,
        "nightly" => UpdateChannel::Nightly,
        _ => return Err("The update feed uses an unknown update track.".to_owned()),
    };
    if channel != expected_channel {
        return Err("The update feed is for a different update track.".to_owned());
    }
    if !valid_version(&payload.version) || channel_of(&payload.version) != channel {
        return Err("The update feed version does not match its update track.".to_owned());
    }
    if payload.release_date.trim().is_empty() {
        return Err("The update feed has no release date.".to_owned());
    }
    let asset = payload
        .assets
        .iter()
        .find(|asset| asset.platform == "macos" && asset.arch == "arm64")
        .cloned()
        .ok_or_else(|| "The update feed has no Apple Silicon macOS build.".to_owned())?;
    let asset_url = url::Url::parse(&asset.url)
        .map_err(|_| "The update download URL is invalid.".to_owned())?;
    if asset_url.scheme() != "https" || asset_url.host_str().is_none() {
        return Err("The update download must use HTTPS.".to_owned());
    }
    if !asset_url.username().is_empty() || asset_url.password().is_some() {
        return Err("The update download URL must not contain credentials.".to_owned());
    }
    if asset.size == 0 || asset.size > MAX_ASSET_BYTES {
        return Err("The update download has an invalid size.".to_owned());
    }
    if asset.sha256.len() != 64 || !asset.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("The update download checksum is invalid.".to_owned());
    }
    if !valid_version(&asset.t3_version) || asset.t3_version != payload.version {
        return Err("The update's t3 version does not match the release.".to_owned());
    }
    Ok(VerifiedRelease {
        channel,
        version: payload.version,
        release_date: payload.release_date,
        asset,
    })
}

fn valid_version(version: &str) -> bool {
    let Some((core, suffix)) = version.split_once('-') else {
        return valid_core(version);
    };
    !suffix.is_empty()
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        && valid_core(core)
}

fn valid_core(core: &str) -> bool {
    let mut parts = core.split('.');
    let numbers = [
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    ];
    parts.next().is_none()
        && numbers
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

pub fn compare_versions(left: &str, right: &str) -> Ordering {
    let parse = |version: &str| {
        let core = version.split('+').next().unwrap_or(version);
        let (core, prerelease) = core
            .split_once('-')
            .map_or((core, None), |(core, pre)| (core, Some(pre)));
        let numbers = core
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>();
        (numbers, prerelease.map(str::to_owned))
    };
    let (left_numbers, left_pre) = parse(left);
    let (right_numbers, right_pre) = parse(right);
    for index in 0..left_numbers.len().max(right_numbers.len()) {
        match left_numbers
            .get(index)
            .copied()
            .unwrap_or(0)
            .cmp(&right_numbers.get(index).copied().unwrap_or(0))
        {
            Ordering::Equal => {}
            other => return other,
        }
    }
    match (left_pre, right_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left), Some(right)) => {
            for (left, right) in left.split('.').zip(right.split('.')) {
                let ordering = match (left.parse::<u64>(), right.parse::<u64>()) {
                    (Ok(left), Ok(right)) => left.cmp(&right),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => left.cmp(right),
                };
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            left.split('.').count().cmp(&right.split('.').count())
        }
    }
}

fn saved_channel() -> UpdateChannel {
    let Some(path) = crate::settings::DeviceSettings::path() else {
        return channel_of(current_version());
    };
    let Some(document) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return channel_of(current_version());
    };
    let configured = crate::settings::fields(&document)
        .and_then(|fields| fields.get("updateChannel"))
        .and_then(Value::as_str);
    match configured {
        Some("nightly") => UpdateChannel::Nightly,
        Some("latest") => UpdateChannel::Latest,
        _ => channel_of(current_version()),
    }
}

fn persist_channel(channel: UpdateChannel) {
    let Some(path) = crate::settings::DeviceSettings::path() else {
        return;
    };
    let existing = std::fs::read_to_string(&path).ok();
    let _ = std::fs::write(
        path,
        crate::settings::update_device_key(
            existing.as_deref(),
            "updateChannel",
            Value::String(channel.spec().to_owned()),
        ),
    );
}

struct Runtime {
    commands: mpsc::UnboundedSender<Command>,
    state: watch::Sender<State>,
    feeds: (bool, bool),
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static FALLBACK_STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn fallback_state() -> &'static Mutex<State> {
    FALLBACK_STATE.get_or_init(|| Mutex::new(State::new(saved_channel())))
}

pub fn snapshot() -> State {
    if let Some(runtime) = RUNTIME.get() {
        return runtime.state.borrow().clone();
    }
    fallback_state()
        .lock()
        .map(|state| state.clone())
        .unwrap_or_else(|_| State::new(channel_of(current_version())))
}

pub fn subscribe() -> watch::Receiver<State> {
    if let Some(runtime) = RUNTIME.get() {
        return runtime.state.subscribe();
    }
    let (sender, receiver) = watch::channel(snapshot());
    drop(sender);
    receiver
}

#[derive(Clone, Debug)]
enum Command {
    Check {
        channel: UpdateChannel,
    },
    Download {
        channel: UpdateChannel,
        version: String,
    },
    Install {
        channel: UpdateChannel,
        version: String,
    },
    SwitchTrack {
        channel: UpdateChannel,
    },
    SetChannel(UpdateChannel),
    SetPolicy(Option<crate::providers::ManagedPolicy>),
}

pub fn start(runtime: &tokio::runtime::Handle) {
    if RUNTIME.get().is_some() {
        return;
    }
    let channel = saved_channel();
    let config = UpdateConfig::load();
    let feeds = (
        config
            .as_ref()
            .is_some_and(|config| config.stable_feed.is_some()),
        config
            .as_ref()
            .is_some_and(|config| config.nightly_feed.is_some()),
    );
    let state = initial_state(channel, config.is_some(), &UpdatePolicy::default());
    let (commands, receiver) = mpsc::unbounded_channel();
    let (state_sender, _) = watch::channel(state);
    if RUNTIME
        .set(Runtime {
            commands,
            state: state_sender.clone(),
            feeds,
        })
        .is_err()
    {
        return;
    }
    let worker = Worker {
        config,
        policy: UpdatePolicy::default(),
        state: state_sender,
        release: None,
        download: None,
    };
    runtime.spawn(worker.run(receiver));
}

fn initial_state(channel: UpdateChannel, has_config: bool, policy: &UpdatePolicy) -> State {
    let mut state = State::new(channel);
    let base_reason = platform_disabled_reason()
        .map(str::to_owned)
        .or_else(disabled_env_reason)
        .or_else(|| {
            (!has_config).then(|| {
                "Automatic updates are not available because no update feed is configured."
                    .to_owned()
            })
        });
    if let Some(reason) = base_reason {
        state.enabled = false;
        state.status = UpdateStatus::Disabled;
        state.message = Some(reason);
    }
    apply_policy(&mut state, policy);
    state
}

fn apply_policy(state: &mut State, policy: &UpdatePolicy) {
    state.channel_blocked_by_policy = false;
    if policy.off {
        state.enabled = false;
        state.status = UpdateStatus::Disabled;
        state.message = policy.denial(state.channel);
        return;
    }
    if state.channel == UpdateChannel::Nightly && policy.nightly_denied {
        state.enabled = false;
        state.status = UpdateStatus::Disabled;
        state.channel_blocked_by_policy = true;
        state.message = policy.denial(state.channel);
    }
}

fn refresh_policy(state: &mut State, policy: &UpdatePolicy, has_config: bool) {
    let previous = state.clone();
    *state = initial_state(previous.channel, has_config, policy);
    if previous.enabled || (previous.channel_blocked_by_policy && !policy.off) {
        state.status = previous.status;
        state.message = previous.message;
        state.available_version = previous.available_version;
        state.downloaded_version = previous.downloaded_version;
        state.download_percent = previous.download_percent;
        state.error_context = previous.error_context;
    }
    apply_policy(state, policy);
    if state.enabled
        && state.status == UpdateStatus::Disabled
        && has_config
        && platform_disabled_reason().is_none()
        && disabled_env_reason().is_none()
    {
        state.status = UpdateStatus::Idle;
    }
}

pub fn check(channel: UpdateChannel) -> Result<(), String> {
    send(Command::Check { channel })
}

pub fn download(channel: UpdateChannel, version: &str) -> Result<(), String> {
    send(Command::Download {
        channel,
        version: version.to_owned(),
    })
}

pub fn install(channel: UpdateChannel, version: &str) -> Result<(), String> {
    send(Command::Install {
        channel,
        version: version.to_owned(),
    })
}

pub fn switch_track(channel: UpdateChannel) -> Result<(), String> {
    send(Command::SwitchTrack { channel })
}

pub fn set_channel(channel: UpdateChannel) {
    if let Some(runtime) = RUNTIME.get() {
        let _ = runtime.commands.send(Command::SetChannel(channel));
    } else if let Ok(mut state) = fallback_state().lock() {
        state.channel = channel;
    }
}

/// `None` before the native runtime starts, such as in a unit test.
pub fn feed_available(channel: UpdateChannel) -> Option<bool> {
    let runtime = RUNTIME.get()?;
    Some(match channel {
        UpdateChannel::Latest => runtime.feeds.0,
        UpdateChannel::Nightly => runtime.feeds.1,
    })
}

pub fn set_policy(policy: Option<crate::providers::ManagedPolicy>) {
    if let Some(runtime) = RUNTIME.get() {
        let _ = runtime.commands.send(Command::SetPolicy(policy));
    }
}

fn send(command: Command) -> Result<(), String> {
    let Some(runtime) = RUNTIME.get() else {
        return Err("Automatic updates are not running in this build.".to_owned());
    };
    runtime
        .commands
        .send(command)
        .map_err(|_| "The updater is unavailable.".to_owned())
}

struct DownloadedUpdate {
    release: VerifiedRelease,
    archive: PathBuf,
}

struct Worker {
    config: Option<UpdateConfig>,
    policy: UpdatePolicy,
    state: watch::Sender<State>,
    release: Option<VerifiedRelease>,
    download: Option<DownloadedUpdate>,
}

impl Worker {
    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        while let Some(command) = commands.recv().await {
            if self.state.borrow().restart_required {
                break;
            }
            match command {
                Command::SetChannel(channel) => {
                    if self.policy.denial(channel).is_some() {
                        continue;
                    }
                    persist_channel(channel);
                    let mut state = self.state.borrow().clone();
                    state.channel = channel;
                    state.available_version = None;
                    state.downloaded_version = None;
                    state.download_percent = None;
                    state.status = UpdateStatus::Idle;
                    state.message = None;
                    self.release = None;
                    self.download = None;
                    refresh_policy(&mut state, &self.policy, self.config.is_some());
                    self.publish(state);
                }
                Command::SetPolicy(policy) => {
                    self.policy = UpdatePolicy::from_managed(policy.as_ref());
                    let mut state = self.state.borrow().clone();
                    refresh_policy(&mut state, &self.policy, self.config.is_some());
                    self.publish(state);
                }
                Command::Check { channel } => {
                    if self.state.borrow().action().is_none()
                        && matches!(
                            self.state.borrow().status,
                            UpdateStatus::Checking
                                | UpdateStatus::Downloading
                                | UpdateStatus::Installing
                        )
                    {
                        continue;
                    }
                    let mut state = self.state.borrow().clone();
                    if !state.enabled {
                        self.publish(state);
                        continue;
                    }
                    state.channel = channel;
                    state.start_check();
                    self.publish(state.clone());
                    match self.check(channel, false).await {
                        Ok(release) => {
                            state.status = if release.as_ref().is_some_and(|release| {
                                compare_versions(&release.version, current_version())
                                    == Ordering::Greater
                            }) {
                                UpdateStatus::Available
                            } else {
                                UpdateStatus::UpToDate
                            };
                            state.available_version =
                                release.as_ref().map(|release| release.version.clone());
                            state.message = None;
                            self.release = release;
                        }
                        Err(message) => state.fail(UpdateAction::Check, message),
                    }
                    self.publish(state);
                }
                Command::Download { channel, version } => {
                    let Some(release) = self
                        .release
                        .clone()
                        .filter(|release| release.channel == channel && release.version == version)
                    else {
                        continue;
                    };
                    let mut state = self.state.borrow().clone();
                    if !state.enabled {
                        self.publish(state);
                        continue;
                    }
                    state.status = UpdateStatus::Downloading;
                    state.download_percent = Some(0);
                    state.message = None;
                    state.error_context = None;
                    self.publish(state.clone());
                    match download_release(&release).await {
                        Ok(path) => {
                            state.status = UpdateStatus::Downloaded;
                            state.downloaded_version = Some(release.version.clone());
                            state.download_percent = Some(100);
                            state.message = None;
                            self.download = Some(DownloadedUpdate {
                                release,
                                archive: path,
                            });
                        }
                        Err(message) => state.fail(UpdateAction::Download, message),
                    }
                    self.publish(state);
                }
                Command::Install { channel, version } => {
                    let Some(download) = self.download.as_ref().filter(|download| {
                        download.release.channel == channel && download.release.version == version
                    }) else {
                        continue;
                    };
                    let mut state = self.state.borrow().clone();
                    if !state.enabled {
                        self.publish(state);
                        continue;
                    }
                    state.status = UpdateStatus::Installing;
                    state.message = Some(format!("Installing {}…", download.release.version));
                    self.publish(state.clone());
                    match install_release(download).await {
                        Ok(()) => {
                            state.message = Some(format!(
                                "Installed {}. Restart T3 Code to use it.",
                                download.release.version
                            ));
                            state.status = UpdateStatus::Downloaded;
                            state.restart_required = true;
                        }
                        Err(message) => state.fail(UpdateAction::Install, message),
                    }
                    self.publish(state);
                }
                Command::SwitchTrack { channel } => {
                    let mut state = self.state.borrow().clone();
                    if !state.enabled {
                        self.publish(state);
                        continue;
                    }
                    state.channel = channel;
                    state.start_check();
                    self.publish(state.clone());
                    let release = match self.check(channel, true).await {
                        Ok(Some(release)) => release,
                        Ok(None) => {
                            state.fail(
                                UpdateAction::Check,
                                format!("No {} release is available.", channel.label()),
                            );
                            self.publish(state);
                            continue;
                        }
                        Err(message) => {
                            state.fail(UpdateAction::Check, message);
                            self.publish(state);
                            continue;
                        }
                    };
                    state.available_version = Some(release.version.clone());
                    state.status = UpdateStatus::Downloading;
                    state.download_percent = Some(0);
                    self.publish(state.clone());
                    let archive = match download_release(&release).await {
                        Ok(archive) => archive,
                        Err(message) => {
                            // Retry uses the regular Download command, which needs the verified release.
                            self.release = Some(release);
                            state.fail(UpdateAction::Download, message);
                            self.publish(state);
                            continue;
                        }
                    };
                    state.downloaded_version = Some(release.version.clone());
                    state.download_percent = Some(100);
                    state.status = UpdateStatus::Installing;
                    state.message = Some(format!("Installing {}…", release.version));
                    self.publish(state.clone());
                    let downloaded = DownloadedUpdate { release, archive };
                    match install_release(&downloaded).await {
                        Ok(()) => {
                            state.message = Some(format!(
                                "Installed {}. Restart T3 Code to use it.",
                                downloaded.release.version
                            ));
                            state.status = UpdateStatus::Downloaded;
                            state.restart_required = true;
                        }
                        Err(message) => state.fail(UpdateAction::Install, message),
                    }
                    self.download = Some(downloaded);
                    self.publish(state);
                }
            }
        }
    }

    async fn check(
        &mut self,
        channel: UpdateChannel,
        allow_downgrade: bool,
    ) -> Result<Option<VerifiedRelease>, String> {
        if let Some(reason) = self
            .policy
            .denial(channel)
            .or_else(|| platform_disabled_reason().map(str::to_owned))
            .or_else(disabled_env_reason)
        {
            return Err(reason);
        }
        let config = self.config.as_ref().ok_or_else(|| {
            "Automatic updates are not available because no update feed is configured.".to_owned()
        })?;
        let feed = config.feed_url(channel).ok_or_else(|| {
            format!(
                "Automatic updates are not available because no {} update feed is configured.",
                channel.label()
            )
        })?;
        let bytes = fetch(feed, MAX_FEED_BYTES).await?;
        let release = verify_release_envelope(&bytes, &config.public_key, channel)?;
        if allow_downgrade
            || compare_versions(&release.version, current_version()) == Ordering::Greater
        {
            Ok(Some(release))
        } else {
            Ok(None)
        }
    }

    fn publish(&self, state: State) {
        self.state.send_replace(state);
    }
}

async fn fetch(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.url().scheme() == "https" {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| "The updater could not start a network request.".to_owned())?;
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "The update server could not be reached.".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "The update server returned HTTP {}.",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err("The update response is too large.".to_owned());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "The update download was interrupted.".to_owned())?
    {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err("The update response is too large.".to_owned());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn download_release(release: &VerifiedRelease) -> Result<PathBuf, String> {
    let bytes = fetch(&release.asset.url, MAX_ASSET_BYTES as usize).await?;
    if bytes.len() as u64 != release.asset.size {
        return Err("The update download size did not match the signed release.".to_owned());
    }
    let digest = hex::encode(Sha256::digest(&bytes));
    if !digest.eq_ignore_ascii_case(&release.asset.sha256) {
        return Err("The update download checksum did not match the signed release.".to_owned());
    }
    let directory = std::env::temp_dir().join(format!(
        "t3-gpui-update-{}-{:016x}",
        release.version,
        getrandom::u64().map_err(|_| "Could not create an update staging folder.".to_owned())?
    ));
    std::fs::create_dir(&directory)
        .map_err(|_| "Could not create an update staging folder.".to_owned())?;
    let path = directory.join("update.zip");
    std::fs::write(&path, bytes).map_err(|_| "Could not save the downloaded update.".to_owned())?;
    Ok(path)
}

async fn install_release(download: &DownloadedUpdate) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = download;
        return Err("Automatic updates are only available in the macOS app.".to_owned());
    }
    #[cfg(target_os = "macos")]
    {
        let bundle = packaged_bundle_path()
            .ok_or_else(|| "Updates can only be installed in the packaged app.".to_owned())?;
        let directory = download
            .archive
            .parent()
            .ok_or_else(|| "The downloaded update is missing its staging folder.".to_owned())?;
        let nonce =
            getrandom::u64().map_err(|_| "Could not prepare the downloaded update.".to_owned())?;
        let staging = directory.join(format!("expanded-{nonce:016x}"));
        std::fs::create_dir(&staging)
            .map_err(|_| "Could not prepare the downloaded update.".to_owned())?;
        let result = (|| {
            run(
                "/usr/bin/ditto",
                &["-x", "-k", path_arg(&download.archive), path_arg(&staging)],
                "Could not expand the downloaded update.",
            )?;
            let app = single_app(&staging)?;
            verify_app(&app, &download.release)?;
            let mut relauncher = schedule_relauncher(&bundle)
                .map_err(|_| "Could not prepare to relaunch T3 Code.".to_owned())?;
            let result = replace_app(&app, &bundle);
            if result.is_err() {
                let _ = relauncher.kill();
                let _ = relauncher.wait();
            }
            result
        })();
        let _ = std::fs::remove_dir_all(&staging);
        result
    }
}

#[cfg(target_os = "macos")]
fn schedule_relauncher(app: &Path) -> std::io::Result<std::process::Child> {
    use std::process::{Command, Stdio};
    Command::new("/bin/sh")
        .arg("-c")
        .arg("while kill -0 \"$1\" 2>/dev/null; do sleep 0.1; done; /usr/bin/open -n \"$2\"")
        .arg("t3-gpui-relaunch")
        .arg(std::process::id().to_string())
        .arg(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

#[cfg(not(target_os = "macos"))]
fn schedule_relauncher(_app: &Path) -> std::io::Result<std::process::Child> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "relaunch is only supported on macOS",
    ))
}

#[cfg(target_os = "macos")]
fn path_arg(path: &Path) -> &str {
    path.to_str().unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn run(program: &str, args: &[&str], message: &str) -> Result<(), String> {
    let status = std::process::Command::new(program)
        .args(args)
        .status()
        .map_err(|_| message.to_owned())?;
    if status.success() {
        Ok(())
    } else {
        Err(message.to_owned())
    }
}

#[cfg(target_os = "macos")]
fn single_app(staging: &Path) -> Result<PathBuf, String> {
    let mut apps = std::fs::read_dir(staging)
        .map_err(|_| "Could not inspect the downloaded update.".to_owned())?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "app"));
    let app = apps
        .next()
        .ok_or_else(|| "The downloaded update contains no app.".to_owned())?;
    if apps.next().is_some() {
        return Err("The downloaded update contains more than one app.".to_owned());
    }
    Ok(app)
}

#[cfg(target_os = "macos")]
fn verify_app(app: &Path, release: &VerifiedRelease) -> Result<(), String> {
    run(
        "/usr/bin/codesign",
        &["--verify", "--deep", "--strict", path_arg(app)],
        "The downloaded app's code signature did not verify.",
    )?;
    let plist = app.join("Contents/Info.plist");
    let value = |key: &str| -> Result<String, String> {
        let output = std::process::Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", &format!("Print :{key}"), path_arg(&plist)])
            .output()
            .map_err(|_| "Could not read the downloaded app.".to_owned())?;
        if !output.status.success() {
            return Err("The downloaded app is missing required version information.".to_owned());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    if value("CFBundleIdentifier")? != "com.t3tools.t3code.gpui" {
        return Err("The downloaded app is not T3 Code GPUI.".to_owned());
    }
    if value("CFBundleShortVersionString")? != release.version {
        return Err("The downloaded app version does not match the signed release.".to_owned());
    }
    let cli = app.join("Contents/Resources/cli/t3");
    run(
        "/usr/bin/codesign",
        &["--verify", "--strict", path_arg(&cli)],
        "The downloaded app's t3 command signature did not verify.",
    )?;
    let output = std::process::Command::new(&cli)
        .arg("--version")
        .output()
        .map_err(|_| "The downloaded app's t3 command could not run.".to_owned())?;
    if !output.status.success()
        || String::from_utf8_lossy(&output.stdout).trim() != release.asset.t3_version
    {
        return Err(
            "The downloaded app's t3 version does not match the signed release.".to_owned(),
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn replace_app(new_app: &Path, installed: &Path) -> Result<(), String> {
    replace_app_with(new_app, installed, |new_app, installed| {
        run(
            "/usr/bin/ditto",
            &[path_arg(new_app), path_arg(installed)],
            "The replacement app could not be installed.",
        )
    })
}

#[cfg(target_os = "macos")]
fn replace_app_with(
    new_app: &Path,
    installed: &Path,
    install: impl FnOnce(&Path, &Path) -> Result<(), String>,
) -> Result<(), String> {
    let parent = installed
        .parent()
        .ok_or_else(|| "The installed app has no parent folder.".to_owned())?;
    let backup = parent.join(format!(
        ".t3-gpui-backup-{:016x}",
        getrandom::u64().map_err(|_| "Could not prepare the app replacement.".to_owned())?
    ));
    std::fs::rename(installed, &backup)
        .map_err(|_| "T3 Code could not replace the running app.".to_owned())?;
    if let Err(error) = install(new_app, installed) {
        let remove_partial = match std::fs::symlink_metadata(installed) {
            Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(installed),
            Ok(_) => std::fs::remove_file(installed),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(cleanup_error) = remove_partial {
            return Err(format!(
                "{error} The incomplete app could not be removed: {cleanup_error}"
            ));
        }
        std::fs::rename(&backup, installed).map_err(|restore_error| {
            format!("{error} The previous app could not be restored: {restore_error}")
        })?;
        return Err(error);
    }
    let _ = std::fs::remove_dir_all(&backup);
    Ok(())
}

#[cfg(test)]
pub(crate) fn signed_envelope(payload: &ReleasePayload, key: &SigningKey) -> Vec<u8> {
    use p256::ecdsa::signature::Signer;
    let payload_bytes = serde_json::to_vec(payload).unwrap();
    let mut signed = Vec::new();
    signed.extend_from_slice(SIGNING_CONTEXT);
    signed.extend_from_slice(&payload_bytes);
    let signature: Signature = key.sign(&signed);
    serde_json::to_vec(&serde_json::json!({
        "algorithm": "ES256",
        "payload": B64.encode(payload_bytes),
        "signature": B64.encode(signature.to_bytes()),
    }))
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::SigningKey;

    fn fixture_key(byte: u8) -> SigningKey {
        SigningKey::from_slice(&[byte; 32]).unwrap()
    }

    fn public_key(key: &SigningKey) -> Vec<u8> {
        key.verifying_key().to_sec1_point(false).as_bytes().to_vec()
    }

    fn payload(channel: &str, version: &str) -> ReleasePayload {
        ReleasePayload {
            schema: 1,
            product: PRODUCT.to_owned(),
            channel: channel.to_owned(),
            version: version.to_owned(),
            release_date: "2026-12-15T00:00:00Z".to_owned(),
            assets: vec![ReleaseAsset {
                platform: "macos".to_owned(),
                arch: "arm64".to_owned(),
                url: "https://updates.example.test/T3-Code-GPUI.zip".to_owned(),
                sha256: "a".repeat(64),
                size: 123,
                t3_version: version.to_owned(),
            }],
        }
    }

    #[test]
    fn signed_feed_verifies_and_rejects_tampering() {
        let key = fixture_key(7);
        let public = public_key(&key);
        let signed = signed_envelope(&payload("latest", "2026.1215.0"), &key);
        let release = verify_release_envelope(&signed, &public, UpdateChannel::Latest).unwrap();
        assert_eq!(release.version, "2026.1215.0");
        assert_eq!(release.asset.t3_version, "2026.1215.0");

        let mut envelope: Value = serde_json::from_slice(&signed).unwrap();
        envelope["payload"] = Value::String(B64.encode(b"{\"version\":\"9.9.9\"}"));
        assert!(
            verify_release_envelope(
                &serde_json::to_vec(&envelope).unwrap(),
                &public,
                UpdateChannel::Latest
            )
            .is_err()
        );
        let other_key = fixture_key(8);
        assert!(
            verify_release_envelope(&signed, &public_key(&other_key), UpdateChannel::Latest)
                .is_err()
        );
        assert!(verify_release_envelope(&signed, &public, UpdateChannel::Nightly).is_err());
    }

    #[test]
    fn committed_fixture_signature_verifies() {
        let public = B64
            .decode(include_str!("../tests/fixtures/gpui-update-public-key.txt").trim())
            .unwrap();
        let release = verify_release_envelope(
            include_bytes!("../tests/fixtures/gpui-update-stable-verified.json"),
            &public,
            UpdateChannel::Latest,
        )
        .unwrap();
        assert_eq!(release.version, "2026.1215.0");
        assert_eq!(release.asset.t3_version, "2026.1215.0");
    }

    #[test]
    fn config_requires_https_and_a_pinned_key() {
        let key = fixture_key(3);
        let config = format!(
            r#"{{"schema":1,"product":"{PRODUCT}","publicKey":"{}","feeds":{{"stable":"https://updates.example.test/stable.json"}}}}"#,
            B64.encode(public_key(&key))
        );
        let parsed = UpdateConfig::parse(&config).unwrap();
        assert_eq!(
            parsed.feed_url(UpdateChannel::Latest).unwrap(),
            "https://updates.example.test/stable.json"
        );
        assert!(UpdateConfig::parse(&config.replace("https://", "http://")).is_err());
        assert!(UpdateConfig::parse(&config.replace("stable.json", "stable.json\"}")).is_err());
    }

    #[tokio::test]
    async fn update_states_choose_the_visible_action() {
        let mut state = State::new(UpdateChannel::Latest);
        assert_eq!(state.action(), Some(UpdateAction::Check));
        assert_eq!(state.button_label(), "Check for Updates");
        state.status = UpdateStatus::Available;
        state.available_version = Some("2026.1215.1".to_owned());
        assert_eq!(state.button_label(), "Download");
        state.status = UpdateStatus::Downloaded;
        state.downloaded_version = Some("2026.1215.1".to_owned());
        assert_eq!(state.button_label(), "Install");
        state.status = UpdateStatus::Downloading;
        state.download_percent = Some(42);
        assert_eq!(state.button_label(), "Downloading… 42%");
        assert!(state.button_disabled());

        // A policy notification can arrive before About consumes the relaunch request.
        state.status = UpdateStatus::Downloaded;
        state.restart_required = true;
        let (sender, receiver) = watch::channel(state);
        let worker = Worker {
            config: None,
            policy: UpdatePolicy::default(),
            state: sender,
            release: None,
            download: None,
        };
        let (commands, queue) = mpsc::unbounded_channel();
        commands.send(Command::SetPolicy(None)).unwrap();
        drop(commands);
        worker.run(queue).await;
        let state = receiver.borrow();
        assert!(state.restart_required);
        assert!(state.button_disabled());
        assert_eq!(state.button_label(), "Restarting…");
    }

    #[test]
    fn nightly_policy_lock_blocks_only_nightly() {
        let policy = UpdatePolicy {
            organization: Some("Acme".to_owned()),
            off: false,
            nightly_denied: true,
        };
        let mut stable = initial_state(UpdateChannel::Latest, true, &policy);
        let nightly = initial_state(UpdateChannel::Nightly, true, &policy);
        assert!(stable.enabled);
        assert!(!nightly.enabled);
        assert!(nightly.channel_blocked_by_policy);
        assert!(nightly.message.unwrap().contains("Only stable releases"));
        stable.status = UpdateStatus::Available;
        stable.available_version = Some("2026.1215.1".to_owned());
        refresh_policy(&mut stable, &policy, true);
        assert_eq!(stable.status, UpdateStatus::Available);
        assert_eq!(stable.available_version.as_deref(), Some("2026.1215.1"));
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[tokio::test]
    async fn failed_track_switch_download_can_retry_the_signed_release() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let feed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let assets = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let channel = UpdateChannel::Nightly;
        let version = "2026.1215.0-nightly.20261215.1".to_owned();
        let key = fixture_key(3);
        let mut release = payload("nightly", &version);
        release.assets[0].url = format!("https://{}/app.zip", assets.local_addr().unwrap());
        let body = signed_envelope(&release, &key);
        let (state, observed) = watch::channel(State::new(UpdateChannel::Latest));
        let worker = Worker {
            config: Some(UpdateConfig {
                public_key: public_key(&key),
                stable_feed: None,
                nightly_feed: Some(format!("http://{}/feed", feed.local_addr().unwrap())),
            }),
            policy: UpdatePolicy::default(),
            state,
            release: None,
            download: None,
        };
        let server = tokio::spawn(async move {
            let (socket, _) = feed.accept().await.unwrap();
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            while socket.read_line(&mut line).await.unwrap() > 0 && line != "\r\n" {
                line.clear();
            }
            let header = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            socket.get_mut().write_all(header.as_bytes()).await.unwrap();
            socket.get_mut().write_all(&body).await.unwrap();
        });
        let (attempt, mut attempts) = mpsc::unbounded_channel();
        let unavailable = tokio::spawn(async move {
            // Reject each connection before the asset request can complete.
            while let Ok((socket, _)) = assets.accept().await {
                attempt.send(()).unwrap();
                drop(socket);
            }
        });
        let (sender, commands) = mpsc::unbounded_channel();
        sender.send(Command::SwitchTrack { channel }).unwrap();
        sender
            .send(Command::Download {
                channel,
                version: version.clone(),
            })
            .unwrap();
        drop(sender);
        worker.run(commands).await;
        unavailable.abort();
        let state = observed.borrow();
        assert_eq!(state.channel, channel);
        assert_eq!(state.action(), Some(UpdateAction::Download));
        assert_eq!(state.offered_version(), Some(version.as_str()));
        assert_eq!(attempts.try_recv(), Ok(()));
        assert_eq!(attempts.try_recv(), Ok(()));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn streaming_download_stops_at_the_limit_without_content_length() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = BufReader::new(socket);
            // Closing with unread request bytes can reset the connection before the response arrives.
            let mut header = Vec::new();
            loop {
                assert_ne!(socket.read_until(b'\n', &mut header).await.unwrap(), 0);
                if header == b"\r\n" {
                    break;
                }
                header.clear();
            }
            socket
                .get_mut()
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n1\r\n!\r\n0\r\n\r\n",
                )
                .await
                .unwrap();
        });

        let error = fetch(&format!("http://{address}/feed"), 4)
            .await
            .unwrap_err();
        server.await.unwrap();
        assert_eq!(error, "The update response is too large.");
    }

    #[cfg(target_os = "macos")]
    fn app_replacement_fixture(label: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "t3-gpui-{label}-{:016x}",
            getrandom::u64().unwrap()
        ));
        let installed = root.join("T3 Code.app");
        let new_app = root.join("new.app");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&installed).unwrap();
        std::fs::create_dir(&new_app).unwrap();
        std::fs::write(installed.join("version"), "old").unwrap();
        (root, installed, new_app)
    }

    #[cfg(target_os = "macos")]
    fn backup_count(root: &Path) -> usize {
        std::fs::read_dir(root)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".t3-gpui-backup-")
            })
            .count()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_app_replacement_removes_partial_output_and_restores_previous_app() {
        let (root, installed, new_app) = app_replacement_fixture("failed-install");
        let result = replace_app_with(&new_app, &installed, |_, destination| {
            std::fs::create_dir(destination).unwrap();
            std::fs::write(destination.join("partial"), "partial").unwrap();
            Err("The replacement app could not be installed.".to_owned())
        });

        assert_eq!(
            result.unwrap_err(),
            "The replacement app could not be installed."
        );
        assert_eq!(
            std::fs::read_to_string(installed.join("version")).unwrap(),
            "old"
        );
        assert!(!installed.join("partial").exists());
        assert_eq!(backup_count(&root), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn successful_app_replacement_keeps_new_app_and_removes_backup() {
        let (root, installed, new_app) = app_replacement_fixture("successful-install");
        replace_app_with(&new_app, &installed, |_, destination| {
            std::fs::create_dir(destination).unwrap();
            std::fs::write(destination.join("version"), "new").unwrap();
            Ok(())
        })
        .unwrap();

        assert_eq!(
            std::fs::read_to_string(installed.join("version")).unwrap(),
            "new"
        );
        assert_eq!(backup_count(&root), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn version_order_covers_calver_and_prereleases() {
        assert_eq!(
            compare_versions("2026.1215.1", "2026.1215.0"),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions("1.0.0", "1.0.0-nightly.20261215.1"),
            Ordering::Greater
        );
        assert_eq!(
            channel_of("1.0.0-nightly.20261215.1"),
            UpdateChannel::Nightly
        );
        assert_eq!(channel_of("2026.1215.0"), UpdateChannel::Latest);
    }
}
