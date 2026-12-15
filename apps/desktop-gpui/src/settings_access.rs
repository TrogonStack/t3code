//! Settings > Sharing & access: the environment whose access is shown, its session permissions,
//! authorized clients, and the scoped access-management requests
//! (`ConnectionsSettings.tsx`, `useAccessEnvironment`, `SessionPermissions`,
//! `AuthorizedClientsSettings`).

mod connect;
mod endpoints;
mod network;
mod tailscale_status;
pub(crate) use endpoints::is_loopback_url;

pub(crate) use connect::*;
pub use endpoints::*;
pub use network::*;
pub use tailscale_status::*;

use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings::{SearchItem, Section};
use crate::settings_labs::{Environment, ScopeData};
use crate::settings_links::PeerLinkAccess;
use crate::usage::parse_timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// Sharing & access call tokens live below Diagnostics.
pub const TOKEN_BASE: u64 = 1 << 37;
pub const TOKEN_LIMIT: u64 = crate::settings_diagnostics::TOKEN_BASE;

pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

pub fn next_token() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "Sharing & access token range exhausted");
    token
}

pub const PRIMARY_ENVIRONMENT: &str = "primary";

/// The Sharing & access rows that have native controls (`settingsSearch.ts`).
pub const ACCESS_ITEMS: &[SearchItem] = &[
    SearchItem {
        id: "network-access",
        title: "Network access",
        section: Section::Access,
        terms: "expose backend remote pairing local machine interfaces host restart",
        desktop_only: true,
    },
    SearchItem {
        id: "tailscale-https",
        title: "Tailscale HTTPS",
        section: Section::Access,
        terms: "serve magicdns endpoint remote secure network",
        desktop_only: true,
    },
    SearchItem {
        id: "t3-connect",
        title: "T3 Connect",
        section: Section::Access,
        terms: "managed tunnel cloud other devices remote tunnels limit t3 chat",
        desktop_only: true,
    },
    SearchItem {
        id: "hold-webhooks-while-offline",
        title: "Hold webhooks while offline",
        section: Section::Access,
        terms: "webhook automations offline queue mailbox t3 connect",
        desktop_only: false,
    },
    SearchItem {
        id: "publish-agent-activity",
        title: "Publish agent activity",
        section: Section::Access,
        terms: "mobile push notifications live activities cloud tunnel",
        desktop_only: false,
    },
];

/// `useAccessEnvironment`: the primary, a requested environment, and every enabled one.
pub fn candidates(
    data: &ScopeData,
    requested: Option<&str>,
    enabled: impl Fn(&str) -> bool,
) -> Vec<Environment> {
    data.environments
        .iter()
        .filter(|environment| {
            environment.id == PRIMARY_ENVIRONMENT
                || requested == Some(environment.id.as_str())
                || enabled(&environment.id)
        })
        .cloned()
        .collect()
}

/// `resolveAccessEnvironmentId`: an explicit choice while listed, else the primary, else a
/// connected environment, else the first one.
pub fn resolve_environment(candidates: &[Environment], selected: Option<&str>) -> Option<String> {
    fn listed<'a>(candidates: &[Environment], id: Option<&'a str>) -> Option<&'a str> {
        let id = id?;
        candidates
            .iter()
            .any(|environment| environment.id == id)
            .then_some(id)
    }
    listed(candidates, selected)
        .or_else(|| listed(candidates, Some(PRIMARY_ENVIRONMENT)))
        .or_else(|| {
            candidates
                .iter()
                .find(|environment| environment.connected)
                .map(|environment| environment.id.as_str())
        })
        .or_else(|| {
            candidates
                .first()
                .map(|environment| environment.id.as_str())
        })
        .map(str::to_owned)
}

/// `AUTH_SCOPE_OPTIONS` from packages/shared/src/authScopeOptions.ts.
pub const SCOPE_OPTIONS: &[(&str, &str)] = &[
    ("orchestration:read", "View environment"),
    ("orchestration:operate", "Operate tasks"),
    ("settings:write", "Change environment settings"),
    ("providers:manage", "Manage providers"),
    ("environment:maintain", "Maintain environment"),
    ("preview:operate", "Control previews"),
    ("diagnostics:read", "View diagnostics and usage"),
    ("terminal:read", "View terminals"),
    ("terminal:operate", "Use terminals"),
    ("source-control:write", "Change source control"),
    ("filesystem:read", "Read files"),
    ("filesystem:write", "Write files"),
    ("access:read", "View access"),
    ("access:write", "Manage access"),
    ("relay:read", "View relay"),
    ("relay:write", "Manage relay"),
    ("relay:configure", "Configure relay (admin)"),
];

/// `AuthStandardClientScopes` from packages/contracts/src/auth.ts.
pub const STANDARD_CLIENT_SCOPES: &[&str] = &[
    "orchestration:read",
    "orchestration:operate",
    "settings:write",
    "providers:manage",
    "environment:maintain",
    "preview:operate",
    "diagnostics:read",
    "terminal:read",
    "terminal:operate",
    "source-control:write",
    "filesystem:read",
    "filesystem:write",
    "relay:read",
    "access:read",
    "access:write",
    "relay:write",
];

/// The Read only preset in `AuthorizedClientsSettings.tsx`.
pub const READ_ONLY_SCOPES: &[&str] = &[
    "orchestration:read",
    "filesystem:read",
    "diagnostics:read",
    "terminal:read",
];

pub fn scope_description(scope: &str) -> &'static str {
    match scope {
        "orchestration:read" => "Read threads, status, checkpoints, and configuration.",
        "orchestration:operate" => "Start, update, and stop tasks.",
        "settings:write" => "Edit environment preferences and keybindings.",
        "providers:manage" => {
            "Configure, install, sign in to, and update providers and usage sources."
        }
        "environment:maintain" => "Update the server and control environment processes.",
        "preview:operate" => "Open browser previews and host browser automation.",
        "diagnostics:read" => "Read process diagnostics, resource history, and usage totals.",
        "terminal:read" => "Read existing terminal output and status.",
        "terminal:operate" => "Create terminals and send input to running shells.",
        "source-control:write" => {
            "Commit, push, manage branches and repositories, and change pull requests."
        }
        "filesystem:read" => "Browse host files, search workspaces, and inspect local changes.",
        "filesystem:write" => "Edit workspace files and save plans to disk.",
        "access:read" => "Inspect pairing links and authorized clients.",
        "access:write" => "Issue and revoke credentials for other clients.",
        "relay:read" => "Inspect managed relay connectivity.",
        "relay:write" => "Update relay preferences or unlink T3 Connect.",
        "relay:configure" => {
            "Set up or replace T3 Connect, including its trusted pairing credential issuer."
        }
        _ => "",
    }
}

pub fn preset_scopes(preset: &[&str], permission: &PermissionState) -> Vec<String> {
    preset
        .iter()
        .filter(|scope| permission.grants_named(scope))
        .map(|scope| (*scope).to_owned())
        .collect()
}

/// `togglePairingScopeSelection`: terminal:operate always keeps terminal:read.
pub fn toggle_scope(current: &[String], scope: &str, checked: bool) -> Vec<String> {
    let without = |scopes: &[String]| {
        scopes
            .iter()
            .filter(|candidate| candidate.as_str() != scope)
            .cloned()
            .collect::<Vec<_>>()
    };
    if !checked {
        let mut next = without(current);
        if scope == "terminal:read" {
            next.retain(|candidate| candidate != "terminal:operate");
        }
        return next;
    }
    let mut next = without(current);
    next.push(scope.to_owned());
    if scope == "terminal:operate" && !next.iter().any(|candidate| candidate == "terminal:read") {
        next.push("terminal:read".to_owned());
    }
    next
}

/// One mutation of the environment's auth-access HTTP API. Each payload matches
/// `EnvironmentAuthHttpApi` in packages/contracts/src/environmentHttp.ts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessMutation {
    CreatePairing {
        label: Option<String>,
        scopes: Vec<String>,
    },
    /// `{ label: "App sign-in", access }` for one MCP app's OAuth approval.
    CreateMcpApproval {
        access: PeerLinkAccess,
    },
    RevokePairingLink {
        id: String,
    },
    ApproveConnectDevice {
        pairing_link_id: String,
    },
    RevokeConnectDevice {
        proof_key_thumbprint: String,
    },
    RevokeClient {
        session_id: String,
    },
    RevokeOtherClients,
}

impl AccessMutation {
    pub fn path(&self) -> &'static str {
        match self {
            Self::CreatePairing { .. } => "/api/auth/pairing-token",
            Self::CreateMcpApproval { .. } => "/api/auth/pairing-token",
            Self::RevokePairingLink { .. } => "/api/auth/pairing-links/revoke",
            Self::ApproveConnectDevice { .. } => "/api/auth/connect-devices/approve",
            Self::RevokeConnectDevice { .. } => "/api/auth/connect-devices/revoke",
            Self::RevokeClient { .. } => "/api/auth/clients/revoke",
            Self::RevokeOtherClients => "/api/auth/clients/revoke-others",
        }
    }

    /// The HTTP payload, or none for the endpoint that declares no payload.
    pub fn payload(&self) -> Option<Value> {
        match self {
            Self::CreatePairing { label, scopes } => {
                let mut payload = json!({ "scopes": scopes });
                if let Some(label) = label {
                    payload["label"] = json!(label);
                }
                Some(payload)
            }
            Self::CreateMcpApproval { access } => {
                Some(crate::settings_mcp::approval_payload(*access))
            }
            Self::RevokePairingLink { id } => Some(json!({ "id": id })),
            Self::ApproveConnectDevice { pairing_link_id } => {
                Some(json!({ "pairingLinkId": pairing_link_id }))
            }
            Self::RevokeConnectDevice {
                proof_key_thumbprint,
            } => Some(json!({ "proofKeyThumbprint": proof_key_thumbprint })),
            Self::RevokeClient { session_id } => Some(json!({ "sessionId": session_id })),
            Self::RevokeOtherClients => None,
        }
    }

    pub fn result(&self, value: Value) -> Result<AccessMutationResult, String> {
        let field = |name: &str| {
            value
                .get(name)
                .ok_or_else(|| "The environment's answer could not be read.".to_owned())
        };
        match self {
            Self::CreatePairing { .. } => {
                let credential: PairingCredential = serde_json::from_value(value)
                    .map_err(|_| "The pairing credential could not be read.".to_owned())?;
                Ok(AccessMutationResult::PairingCreated(credential))
            }
            Self::CreateMcpApproval { access } => {
                let credential: PairingCredential = serde_json::from_value(value)
                    .map_err(|_| "The pairing credential could not be read.".to_owned())?;
                if credential.access != Some(*access) {
                    return Err(
                        "The environment did not issue the requested MCP approval.".to_owned()
                    );
                }
                Ok(AccessMutationResult::McpApprovalCreated(credential))
            }
            Self::ApproveConnectDevice { .. } => {
                let approved = field("approved")?
                    .as_bool()
                    .ok_or_else(|| "The environment's answer could not be read.".to_owned())?;
                Ok(AccessMutationResult::DeviceApproved(approved))
            }
            Self::RevokePairingLink { .. }
            | Self::RevokeClient { .. }
            | Self::RevokeConnectDevice { .. } => {
                let revoked = field("revoked")?
                    .as_bool()
                    .ok_or_else(|| "The environment's answer could not be read.".to_owned())?;
                Ok(AccessMutationResult::Revoked(revoked))
            }
            Self::RevokeOtherClients => {
                let count = field("revokedCount")?
                    .as_u64()
                    .ok_or_else(|| "The environment's answer could not be read.".to_owned())?;
                Ok(AccessMutationResult::OtherClientsRevoked(count))
            }
        }
    }
}

/// A one-time pairing credential. `Debug` never exposes the redeemable code.
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PairingCredential {
    pub id: String,
    pub credential: String,
    #[serde(default)]
    pub label: Option<String>,
    pub expires_at: String,
    /// Set for a code that approves one app's sign-in at this level.
    #[serde(default)]
    pub access: Option<PeerLinkAccess>,
}

impl fmt::Debug for PairingCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PairingCredential")
            .field("id", &self.id)
            .field("credential", &"<redacted>")
            .field("label", &self.label)
            .field("expires_at", &self.expires_at)
            .field("access", &self.access)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessMutationResult {
    PairingCreated(PairingCredential),
    McpApprovalCreated(PairingCredential),
    DeviceApproved(bool),
    Revoked(bool),
    OtherClientsRevoked(u64),
}

/// The URL the web's `resolveDesktopPairingUrl` builds for an endpoint.
pub fn pairing_url(base: &str, credential: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(base).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_path("/pair");
    url.set_query(None);
    url.set_fragment(Some(&format!("token={credential}")));
    Some(url.to_string())
}

/// Loopback URLs would make another device dial itself, so they get code-only sharing.
pub fn shareable_pairing_url(base: &str, credential: &str) -> Option<String> {
    let url = reqwest::Url::parse(base).ok()?;
    if endpoints::is_loopback_url(&url) {
        return None;
    }
    pairing_url(base, credential)
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum AccessEvent {
    Snapshot { payload: AccessSnapshotWire },
    PairingLinkUpserted { payload: PairingLinkWire },
    PairingLinkRemoved { payload: IdPayload },
    ClientUpserted { payload: ClientSessionWire },
    ClientRemoved { payload: SessionIdPayload },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccessSnapshotWire {
    #[serde(default)]
    pairing_links: Vec<PairingLinkWire>,
    #[serde(default)]
    client_sessions: Vec<ClientSessionWire>,
    /// Absent on servers that predate T3 Connect device approval.
    #[serde(default)]
    connect_devices: Option<Vec<ConnectDeviceWire>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairingLinkWire {
    id: String,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    permissions: Option<Vec<String>>,
    #[serde(default)]
    label: Option<String>,
    created_at: String,
    expires_at: String,
    #[serde(default)]
    connect_device_request: Option<ConnectDeviceRequestWire>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectDeviceRequestWire {
    verification_code: String,
    #[serde(default)]
    client: Option<ClientMetadataWire>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectDeviceWire {
    proof_key_thumbprint: String,
    verification_code: String,
    #[serde(default)]
    client: Option<ClientMetadataWire>,
    approved_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientSessionWire {
    session_id: String,
    subject: String,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    permissions: Option<Vec<String>>,
    client: ClientMetadataWire,
    issued_at: String,
    expires_at: String,
    #[serde(default)]
    last_connected_at: Option<String>,
    #[serde(default)]
    connected: bool,
    #[serde(default)]
    current: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientMetadataWire {
    #[serde(default)]
    label: Option<String>,
    #[serde(default = "unknown_device")]
    device_type: String,
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    browser: Option<String>,
    #[serde(default)]
    ip_address: Option<String>,
}

fn unknown_device() -> String {
    "unknown".to_owned()
}

#[derive(Debug, Deserialize)]
struct IdPayload {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionIdPayload {
    session_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessSnapshot {
    pub pairing_links: Vec<PairingLink>,
    pub client_sessions: Vec<ClientSession>,
    /// `None` when the server does not support device approval.
    pub connect_devices: Option<Vec<ConnectDevice>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingLink {
    pub id: String,
    pub label: Option<String>,
    pub scopes: Vec<String>,
    pub created_at: String,
    pub expires_at: String,
    pub connect_device_request: Option<ConnectDeviceRequest>,
}

/// A T3 Connect device waiting for approval (`AuthConnectDeviceRequest`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectDeviceRequest {
    pub verification_code: String,
    pub client: Option<ClientMetadata>,
}

/// A trusted T3 Connect device (`AuthConnectDevice`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectDevice {
    pub proof_key_thumbprint: String,
    pub verification_code: String,
    pub client: Option<ClientMetadata>,
    pub approved_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientSession {
    pub session_id: String,
    pub subject: String,
    pub scopes: Vec<String>,
    pub client: ClientMetadata,
    pub issued_at: String,
    pub expires_at: String,
    pub last_connected_at: Option<String>,
    pub connected: bool,
    pub current: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientMetadata {
    pub label: Option<String>,
    pub device_type: String,
    pub os: Option<String>,
    pub browser: Option<String>,
    pub ip_address: Option<String>,
}

fn scope_names(scopes: &[String], permissions: &Option<Vec<String>>) -> Vec<String> {
    match permissions {
        Some(permissions) => permissions.clone(),
        None => scopes.to_vec(),
    }
}

impl PairingLink {
    fn from_wire(link: PairingLinkWire) -> Self {
        Self {
            id: link.id,
            label: link.label,
            scopes: scope_names(&link.scopes, &link.permissions),
            created_at: link.created_at,
            expires_at: link.expires_at,
            connect_device_request: link
                .connect_device_request
                .map(ConnectDeviceRequest::from_wire),
        }
    }
}

impl ConnectDeviceRequest {
    fn from_wire(request: ConnectDeviceRequestWire) -> Self {
        Self {
            verification_code: request.verification_code,
            client: request.client.map(ClientMetadata::from_wire),
        }
    }
}

impl ConnectDevice {
    fn from_wire(device: ConnectDeviceWire) -> Self {
        Self {
            proof_key_thumbprint: device.proof_key_thumbprint,
            verification_code: device.verification_code,
            client: device.client.map(ClientMetadata::from_wire),
            approved_at: device.approved_at,
        }
    }
}

impl ClientMetadata {
    fn from_wire(client: ClientMetadataWire) -> Self {
        Self {
            label: client.label,
            device_type: client.device_type,
            os: client.os,
            browser: client.browser,
            ip_address: client.ip_address,
        }
    }
}

impl ClientSession {
    fn from_wire(session: ClientSessionWire) -> Self {
        Self {
            session_id: session.session_id,
            subject: session.subject,
            scopes: scope_names(&session.scopes, &session.permissions),
            client: ClientMetadata::from_wire(session.client),
            issued_at: session.issued_at,
            expires_at: session.expires_at,
            last_connected_at: session.last_connected_at,
            connected: session.connected,
            current: session.current,
        }
    }
}

impl AccessSnapshot {
    fn from_wire(payload: AccessSnapshotWire) -> Self {
        let mut snapshot = Self {
            pairing_links: payload
                .pairing_links
                .into_iter()
                .map(PairingLink::from_wire)
                .collect(),
            client_sessions: payload
                .client_sessions
                .into_iter()
                .map(ClientSession::from_wire)
                .collect(),
            connect_devices: payload
                .connect_devices
                .map(|devices| devices.into_iter().map(ConnectDevice::from_wire).collect()),
        };
        snapshot.sort();
        snapshot
    }

    /// Applies one `AuthAccessStreamEvent` and returns the ID of a removed pairing link.
    pub fn apply_json(&mut self, value: Value) -> Result<Option<String>, String> {
        let event: AccessEvent = serde_json::from_value(value)
            .map_err(|_| "The access update could not be read.".to_owned())?;
        let mut removed_link = None;
        match event {
            AccessEvent::Snapshot { payload } => {
                *self = Self::from_wire(payload);
            }
            AccessEvent::PairingLinkUpserted { payload } => {
                let link = PairingLink::from_wire(payload);
                self.pairing_links.retain(|current| current.id != link.id);
                self.pairing_links.push(link);
            }
            AccessEvent::PairingLinkRemoved { payload } => {
                self.pairing_links.retain(|link| link.id != payload.id);
                removed_link = Some(payload.id);
            }
            AccessEvent::ClientUpserted { payload } => {
                let session = ClientSession::from_wire(payload);
                self.client_sessions
                    .retain(|current| current.session_id != session.session_id);
                self.client_sessions.push(session);
            }
            AccessEvent::ClientRemoved { payload } => {
                self.client_sessions
                    .retain(|session| session.session_id != payload.session_id);
            }
        }
        self.sort();
        Ok(removed_link)
    }

    fn sort(&mut self) {
        self.pairing_links.sort_by(|left, right| {
            timestamp_or_zero(&right.created_at).cmp(&timestamp_or_zero(&left.created_at))
        });
        self.client_sessions.sort_by(|left, right| {
            right
                .current
                .cmp(&left.current)
                .then_with(|| right.connected.cmp(&left.connected))
                .then_with(|| {
                    timestamp_or_zero(&right.issued_at).cmp(&timestamp_or_zero(&left.issued_at))
                })
        });
    }

    pub fn is_empty(&self) -> bool {
        self.pairing_links.is_empty() && self.client_sessions.is_empty()
    }

    /// `summarizeAuthorizedClients`.
    pub fn summary(&self) -> String {
        let clients = self.client_sessions.len();
        let mut parts = vec![format!(
            "{clients} {}",
            if clients == 1 { "client" } else { "clients" }
        )];
        if !self.pairing_links.is_empty() {
            let links = self.pairing_links.len();
            parts.push(format!(
                "{links} {}",
                if links == 1 {
                    "pairing link"
                } else {
                    "pairing links"
                }
            ));
        }
        parts.join(" · ")
    }
}

fn timestamp_or_zero(value: &str) -> i64 {
    parse_timestamp(value).unwrap_or(0)
}

pub fn scope_count_label(scopes: &[String]) -> String {
    format!(
        "{} {}",
        scopes.len(),
        if scopes.len() == 1 { "scope" } else { "scopes" }
    )
}

fn elapsed_duration(at_ms: i64, now_ms: i64) -> String {
    let diff = now_ms.saturating_sub(at_ms);
    if diff <= 0 {
        return "just now".to_owned();
    }
    let seconds = diff / 1000;
    if seconds < 5 {
        return "just now".to_owned();
    }
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h");
    }
    format!("{}d", hours / 24)
}

/// The row's connection age (`ConnectedClientListRow`'s status tooltip).
pub fn session_age_label(session: &ClientSession, now_ms: i64) -> String {
    let live = session.current || session.connected;
    let last_connected = session
        .last_connected_at
        .as_deref()
        .and_then(parse_timestamp);
    match (live, last_connected) {
        (true, Some(at)) => format!("Connected for {}", elapsed_duration(at, now_ms)),
        (true, None) => "Connected".to_owned(),
        (false, Some(at)) => {
            let elapsed = elapsed_duration(at, now_ms);
            if elapsed == "just now" {
                "Last connected just now".to_owned()
            } else {
                format!("Last connected {elapsed} ago")
            }
        }
        (false, None) => "Not connected yet".to_owned(),
    }
}

/// `formatExpiresInLabel`, reduced to the units a settings row needs.
pub fn expires_label(expires_at: &str, now_ms: i64) -> String {
    let Some(at) = parse_timestamp(expires_at) else {
        return String::new();
    };
    let remaining = at.saturating_sub(now_ms);
    if remaining <= 0 {
        return "Expired".to_owned();
    }
    let seconds = remaining / 1000;
    if seconds < 5 {
        return "Expires in a moment".to_owned();
    }
    if seconds < 60 {
        return format!("Expires in {seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("Expires in {minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("Expires in {hours}h");
    }
    format!("Expires in {}d", hours / 24)
}

pub fn client_primary_label(session: &ClientSession) -> String {
    session.client.label.clone().unwrap_or_else(|| {
        let combined = [
            session.client.os.as_deref(),
            session.client.browser.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        if combined.is_empty() {
            session.subject.clone()
        } else {
            combined
        }
    })
}

pub fn client_details(client: &ClientMetadata) -> Vec<String> {
    let device_type = (client.device_type != "unknown").then(|| {
        let mut chars = client.device_type.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
            .unwrap_or_default()
    });
    [
        device_type,
        client.os.clone(),
        client.browser.clone(),
        client.ip_address.clone(),
    ]
    .into_iter()
    .flatten()
    .filter(|value| !value.is_empty())
    .collect()
}

pub fn can_read(permission: &PermissionState, connected: bool) -> bool {
    connected && permission.grants(ScopeRequirement::AccessRead)
}

pub fn can_write(permission: &PermissionState, connected: bool) -> bool {
    connected && permission.grants(ScopeRequirement::AccessWrite)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::MachineKind;

    fn env(id: &str, connected: bool) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: false,
            permission: PermissionState::Unknown,
        }
    }

    #[test]
    fn candidates_include_primary_requested_and_enabled_environments() {
        let data = ScopeData {
            ready: true,
            environments: vec![env("primary", true), env("on", false), env("off", false)],
            projects: Vec::new(),
        };
        let enabled = |id: &str| id != "off";
        let listed = candidates(&data, Some("off"), enabled);
        assert_eq!(
            listed.iter().map(|env| env.id.as_str()).collect::<Vec<_>>(),
            ["primary", "on", "off"]
        );
        let listed = candidates(&data, None, enabled);
        assert_eq!(
            listed.iter().map(|env| env.id.as_str()).collect::<Vec<_>>(),
            ["primary", "on"]
        );
    }

    #[test]
    fn resolution_keeps_an_explicit_pick_then_primary_then_connected() {
        let offline = env("offline", false);
        let primary = env("primary", true);
        let linked = env("linked", true);
        assert_eq!(
            resolve_environment(&[offline.clone(), linked.clone()], Some("offline")),
            Some("offline".to_owned())
        );
        assert_eq!(
            resolve_environment(&[offline.clone(), primary.clone()], None),
            Some("primary".to_owned())
        );
        assert_eq!(
            resolve_environment(&[offline, linked], None),
            Some("linked".to_owned())
        );
    }

    #[test]
    fn scope_names_prefer_permissions_and_keep_unknown_values() {
        let event = serde_json::json!({
            "version": 1,
            "revision": 1,
            "type": "snapshot",
            "payload": {
                "pairingLinks": [],
                "clientSessions": [{
                    "sessionId": "s1",
                    "subject": "desktop",
                    "scopes": ["orchestration:read"],
                    "permissions": ["access:read", "future:permission"],
                    "method": "bearer-access-token",
                    "client": {"deviceType": "desktop"},
                    "issuedAt": "2026-01-01T00:00:00.000Z",
                    "expiresAt": "2026-01-02T00:00:00.000Z",
                    "lastConnectedAt": null,
                    "connected": true,
                    "current": true
                }]
            }
        });
        let mut snapshot = AccessSnapshot::default();
        snapshot.apply_json(event).expect("auth access snapshot");
        assert_eq!(
            snapshot.client_sessions[0].scopes,
            ["access:read", "future:permission"]
        );
        assert_eq!(
            scope_count_label(&snapshot.client_sessions[0].scopes),
            "2 scopes"
        );
    }

    #[test]
    fn decodes_connect_requests_and_trusted_devices() {
        let event = serde_json::json!({
            "version": 1,
            "revision": 2,
            "type": "snapshot",
            "payload": {
                "pairingLinks": [{
                    "id": "link-request",
                    "subject": "t3-connect",
                    "scopes": [],
                    "createdAt": "2026-01-01T00:00:00.000Z",
                    "expiresAt": "2026-01-02T00:00:00.000Z",
                    "connectDeviceRequest": {
                        "verificationCode": "ABCD-1234",
                        "client": {
                            "label": "Phone",
                            "deviceType": "mobile",
                            "os": "iOS",
                            "ipAddress": "100.64.0.1"
                        }
                    }
                }],
                "clientSessions": [],
                "connectDevices": [{
                    "proofKeyThumbprint": "thumb-1",
                    "verificationCode": "WXYZ-5678",
                    "client": {"label": "Laptop", "deviceType": "desktop", "os": "macOS"},
                    "approvedAt": "2026-01-01T00:00:00.000Z"
                }]
            }
        });
        let mut snapshot = AccessSnapshot::default();
        snapshot.apply_json(event).expect("auth access snapshot");
        let request = snapshot.pairing_links[0]
            .connect_device_request
            .as_ref()
            .expect("connect request");
        assert_eq!(request.verification_code, "ABCD-1234");
        assert_eq!(
            request.client.as_ref().unwrap().label.as_deref(),
            Some("Phone")
        );
        let devices = snapshot.connect_devices.as_ref().expect("connect devices");
        assert_eq!(devices[0].proof_key_thumbprint, "thumb-1");
        assert_eq!(devices[0].verification_code, "WXYZ-5678");
        assert_eq!(
            devices[0].client.as_ref().unwrap().os.as_deref(),
            Some("macOS")
        );

        let legacy = serde_json::json!({
            "version": 1,
            "revision": 1,
            "type": "snapshot",
            "payload": {"pairingLinks": [], "clientSessions": []}
        });
        let mut legacy_snapshot = AccessSnapshot::default();
        legacy_snapshot
            .apply_json(legacy)
            .expect("legacy auth access snapshot");
        assert!(legacy_snapshot.connect_devices.is_none());
    }

    #[test]
    fn age_and_expiry_read_in_row_sized_units() {
        let session = ClientSession {
            session_id: "s".into(),
            subject: "subject".into(),
            scopes: Vec::new(),
            client: ClientMetadata::default(),
            issued_at: "2026-01-01T00:00:00.000Z".into(),
            expires_at: "2026-01-01T01:00:00.000Z".into(),
            last_connected_at: Some("2026-01-01T00:00:00.000Z".into()),
            connected: true,
            current: true,
        };
        let now = parse_timestamp("2026-01-01T00:05:00.000Z").unwrap();
        assert_eq!(session_age_label(&session, now), "Connected for 5m");
        assert_eq!(expires_label(&session.expires_at, now), "Expires in 55m");
    }

    #[test]
    fn access_mutations_use_the_auth_http_contract_payloads() {
        let create = AccessMutation::CreatePairing {
            label: Some("Fixture iPad".to_owned()),
            scopes: vec!["orchestration:read".to_owned(), "terminal:read".to_owned()],
        };
        assert_eq!(create.path(), "/api/auth/pairing-token");
        assert_eq!(
            create.payload(),
            Some(json!({
                "label": "Fixture iPad",
                "scopes": ["orchestration:read", "terminal:read"],
            }))
        );

        let without_label = AccessMutation::CreatePairing {
            label: None,
            scopes: vec!["access:read".to_owned()],
        };
        assert_eq!(
            without_label.payload(),
            Some(json!({"scopes": ["access:read"]}))
        );

        let revoke_link = AccessMutation::RevokePairingLink {
            id: "link-1".into(),
        };
        assert_eq!(revoke_link.path(), "/api/auth/pairing-links/revoke");
        assert_eq!(revoke_link.payload(), Some(json!({"id": "link-1"})));

        let revoke_client = AccessMutation::RevokeClient {
            session_id: "session-1".into(),
        };
        assert_eq!(revoke_client.path(), "/api/auth/clients/revoke");
        assert_eq!(
            revoke_client.payload(),
            Some(json!({"sessionId": "session-1"}))
        );

        assert_eq!(
            AccessMutation::RevokeOtherClients.path(),
            "/api/auth/clients/revoke-others"
        );
        assert_eq!(AccessMutation::RevokeOtherClients.payload(), None);

        let mcp = AccessMutation::CreateMcpApproval {
            access: PeerLinkAccess::Auto,
        };
        assert_eq!(mcp.path(), "/api/auth/pairing-token");
        assert_eq!(
            mcp.payload(),
            Some(json!({"label": "App sign-in", "access": "auto"}))
        );
    }

    #[test]
    fn access_mutation_results_decode_and_redact_pairing_credentials() {
        let mutation = AccessMutation::CreatePairing {
            label: None,
            scopes: vec!["access:read".to_owned()],
        };
        let result = mutation
            .result(json!({
                "id": "fixture-link",
                "credential": "FIXTURE-CODE",
                "expiresAt": "2099-01-01T00:00:00.000Z"
            }))
            .expect("pairing result");
        let AccessMutationResult::PairingCreated(credential) = &result else {
            panic!("expected pairing credential");
        };
        assert_eq!(credential.credential, "FIXTURE-CODE");
        assert!(!format!("{result:?}").contains("FIXTURE-CODE"));

        assert_eq!(
            AccessMutation::RevokePairingLink { id: "l".into() }
                .result(json!({"revoked": true}))
                .expect("revoke result"),
            AccessMutationResult::Revoked(true)
        );
        assert_eq!(
            AccessMutation::RevokeOtherClients
                .result(json!({"revokedCount": 2}))
                .expect("revoke others result"),
            AccessMutationResult::OtherClientsRevoked(2)
        );

        let mcp = AccessMutation::CreateMcpApproval {
            access: PeerLinkAccess::ReadOnly,
        };
        let result = mcp
            .result(json!({
                "id": "mcp-fixture",
                "credential": "READ-FIXTURE-CODE",
                "expiresAt": "2099-01-01T00:00:00.000Z",
                "access": "read-only"
            }))
            .expect("MCP approval result");
        let AccessMutationResult::McpApprovalCreated(credential) = &result else {
            panic!("expected MCP approval credential");
        };
        assert_eq!(credential.credential, "READ-FIXTURE-CODE");
        assert!(!format!("{result:?}").contains("READ-FIXTURE-CODE"));
        assert!(
            mcp.result(json!({
                "id": "mcp-fixture",
                "credential": "AUTO-FIXTURE-CODE",
                "expiresAt": "2099-01-01T00:00:00.000Z",
                "access": "auto"
            }))
            .is_err()
        );
    }

    #[test]
    fn pairing_links_are_shareable_only_when_another_device_can_reach_them() {
        assert_eq!(
            pairing_url("https://fixture.example/base?x=1", "FIXTURE-CODE").as_deref(),
            Some("https://fixture.example/pair#token=FIXTURE-CODE")
        );
        assert_eq!(
            shareable_pairing_url("https://fixture.example", "FIXTURE-CODE").as_deref(),
            Some("https://fixture.example/pair#token=FIXTURE-CODE")
        );
        assert_eq!(
            shareable_pairing_url("http://127.0.0.1:3773", "FIXTURE-CODE"),
            None
        );
        assert_eq!(
            shareable_pairing_url("http://[::1]:3773", "FIXTURE-CODE"),
            None
        );
        assert_eq!(
            shareable_pairing_url("http://127.8.9.10:3773", "FIXTURE-CODE"),
            None
        );
        assert_eq!(
            shareable_pairing_url("http://localhost:3773", "FIXTURE-CODE"),
            None
        );
    }

    #[test]
    fn terminal_scope_selection_keeps_read_with_operate() {
        let both = vec!["terminal:read".to_owned(), "terminal:operate".to_owned()];
        assert!(toggle_scope(&both, "terminal:read", false).is_empty());
        assert_eq!(
            toggle_scope(&[], "terminal:operate", true),
            ["terminal:operate", "terminal:read"]
        );
        assert_eq!(
            toggle_scope(&both, "terminal:operate", false),
            ["terminal:read"]
        );
    }
}
