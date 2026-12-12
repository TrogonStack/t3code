//! Settings > Sharing & access: the environment whose access is shown, its session permissions,
//! and the read-only authorized-client list (`ConnectionsSettings.tsx`, `useAccessEnvironment`,
//! `SessionPermissions`, `AuthorizedClientsSettings`).

use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_labs::{Environment, ScopeData};
use crate::usage::parse_timestamp;
use serde::Deserialize;
use serde_json::Value;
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingLink {
    pub id: String,
    pub label: Option<String>,
    pub scopes: Vec<String>,
    pub created_at: String,
    pub expires_at: String,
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
        }
    }
}

impl ClientSession {
    fn from_wire(session: ClientSessionWire) -> Self {
        Self {
            session_id: session.session_id,
            subject: session.subject,
            scopes: scope_names(&session.scopes, &session.permissions),
            client: ClientMetadata {
                label: session.client.label,
                device_type: session.client.device_type,
                os: session.client.os,
                browser: session.client.browser,
                ip_address: session.client.ip_address,
            },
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
        };
        snapshot.sort();
        snapshot
    }

    /// Applies one `AuthAccessStreamEvent`, including the incremental upserts.
    pub fn apply_json(&mut self, value: Value) -> Result<(), String> {
        let event: AccessEvent = serde_json::from_value(value)
            .map_err(|_| "The access update could not be read.".to_owned())?;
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
        Ok(())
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
}
