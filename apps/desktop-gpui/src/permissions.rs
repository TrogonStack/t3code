//! Effective permissions on one live environment connection.
//!
//! Mirrors `sessionGrantsScope` in packages/contracts/src/auth.ts. Unknown is
//! not denial: controls stay disabled until the environment's session answers.

use crate::auth::ConnectionAuth;
use crate::status::{Status, StatusSender, publish};
use serde::Deserialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const SESSION_PATH: &str = "/api/auth/session";
const SESSION_TIMEOUT: Duration = Duration::from_secs(6);
const RETRY_BASE: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(60);
static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// Identifies one socket lifetime so a late response from an old connection
/// cannot overwrite the permissions of its replacement.
pub fn next_connection_generation() -> u64 {
    NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed)
}

/// The scopes the GPUI surfaces preflight before sending their requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeRequirement {
    OrchestrationRead,
    OrchestrationOperate,
    TerminalOperate,
    DiagnosticsRead,
    EnvironmentMaintain,
    SettingsWrite,
    ProvidersManage,
    AccessRead,
    AccessWrite,
    RelayRead,
    RelayWrite,
    RelayConfigure,
}

impl ScopeRequirement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OrchestrationRead => "orchestration:read",
            Self::OrchestrationOperate => "orchestration:operate",
            Self::TerminalOperate => "terminal:operate",
            Self::DiagnosticsRead => "diagnostics:read",
            Self::EnvironmentMaintain => "environment:maintain",
            Self::SettingsWrite => "settings:write",
            Self::ProvidersManage => "providers:manage",
            Self::AccessRead => "access:read",
            Self::AccessWrite => "access:write",
            Self::RelayRead => "relay:read",
            Self::RelayWrite => "relay:write",
            Self::RelayConfigure => "relay:configure",
        }
    }
}

/// The pre-split parent scope old servers still present in `scopes`.
fn legacy_parent_name(scope: &str) -> Option<&'static str> {
    match scope {
        "settings:write"
        | "providers:manage"
        | "environment:maintain"
        | "preview:operate"
        | "source-control:write"
        | "filesystem:write" => Some("orchestration:operate"),
        "filesystem:read" | "diagnostics:read" => Some("orchestration:read"),
        "terminal:read" => Some("terminal:operate"),
        _ => None,
    }
}

/// The `AuthSessionState` fields that decide a grant. `permissions`, when
/// present, replaces the legacy `scopes` presentation entirely.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGrants {
    authenticated: bool,
    scopes: Vec<String>,
    permissions: Option<Vec<String>>,
    legacy_scope_fallback: bool,
}

impl SessionGrants {
    #[cfg(test)]
    pub fn from_permissions(permissions: Vec<String>) -> Self {
        Self {
            authenticated: true,
            scopes: Vec::new(),
            permissions: Some(permissions),
            legacy_scope_fallback: true,
        }
    }

    pub fn unauthenticated() -> Self {
        Self {
            authenticated: false,
            scopes: Vec::new(),
            permissions: None,
            legacy_scope_fallback: true,
        }
    }

    #[cfg(test)]
    pub fn allow(scope: ScopeRequirement) -> Self {
        Self::from_permissions(vec![scope.as_str().to_owned()])
    }

    #[cfg(test)]
    pub fn deny_all() -> Self {
        Self::from_permissions(Vec::new())
    }

    /// `sessionGrantsScope`: direct permissions win; old servers fall back to
    /// their parent scope unless they advertise `serverUpdateScope`.
    pub fn grants(&self, scope: ScopeRequirement) -> bool {
        self.grants_named(scope.as_str())
    }

    /// `sessionGrantsScope` for any scope in the auth contract, including the
    /// newer permissions the older `ScopeRequirement` enum does not name.
    pub fn grants_named(&self, wanted: &str) -> bool {
        if !self.authenticated {
            return false;
        }
        if let Some(permissions) = &self.permissions {
            return permissions.iter().any(|permission| permission == wanted);
        }
        if self.scopes.iter().any(|candidate| candidate == wanted) {
            return true;
        }
        if !self.legacy_scope_fallback {
            return false;
        }
        legacy_parent_name(wanted)
            .is_some_and(|parent| self.scopes.iter().any(|candidate| candidate == parent))
    }

    pub fn authenticated(&self) -> bool {
        self.authenticated
    }
}

/// `Unknown` is the web's pending session lookup. It must not render as a
/// denial; `Known` is the only state that can.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PermissionState {
    #[default]
    Unknown,
    Known(SessionGrants),
}

impl PermissionState {
    #[cfg(test)]
    pub fn granted(scope: ScopeRequirement) -> Self {
        Self::Known(SessionGrants::allow(scope))
    }

    #[cfg(test)]
    pub fn denied() -> Self {
        Self::Known(SessionGrants::deny_all())
    }

    pub fn grants(&self, scope: ScopeRequirement) -> bool {
        matches!(self, Self::Known(grants) if grants.grants(scope))
    }

    /// `None` while the session check is pending; a known denial is `Some(false)`.
    pub fn authenticated(&self) -> Option<bool> {
        match self {
            Self::Unknown => None,
            Self::Known(grants) => Some(grants.authenticated()),
        }
    }

    pub fn grants_named(&self, scope: &str) -> bool {
        matches!(self, Self::Known(grants) if grants.grants_named(scope))
    }

    #[cfg(test)]
    pub fn denied_scope(&self, scope: ScopeRequirement) -> bool {
        matches!(self, Self::Known(grants) if !grants.grants(scope))
    }
}

#[derive(Debug)]
enum FetchError {
    Unavailable,
    Rejected,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionResponse {
    authenticated: bool,
    #[serde(default)]
    scopes: Option<Vec<String>>,
    #[serde(default)]
    permissions: Option<Vec<String>>,
    #[serde(default)]
    auth: Option<AuthDescriptor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthDescriptor {
    #[serde(default)]
    server_update_scope: Option<String>,
}

impl SessionResponse {
    fn into_grants(self) -> SessionGrants {
        let legacy_scope_fallback = self
            .auth
            .and_then(|auth| auth.server_update_scope)
            .is_none();
        SessionGrants {
            authenticated: self.authenticated,
            scopes: self.scopes.unwrap_or_default(),
            permissions: self.permissions,
            legacy_scope_fallback,
        }
    }
}

/// One authenticated `GET /api/auth/session`. HTTP 401/403 are a known denial,
/// matching the web's `sessionDeniesScope`; transport and decode failures stay
/// unknown so they never masquerade as a permission decision.
async fn fetch(
    client: &reqwest::Client,
    http_base: &str,
    auth: &ConnectionAuth,
) -> Result<SessionGrants, FetchError> {
    tokio::time::timeout(SESSION_TIMEOUT, async {
        let response = auth
            .get(client, http_base, SESSION_PATH)
            .await
            .map_err(|_| FetchError::Unavailable)?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(FetchError::Rejected);
        }
        if !status.is_success() {
            return Err(FetchError::Unavailable);
        }
        let session = response
            .json::<SessionResponse>()
            .await
            .map_err(|_| FetchError::Unavailable)?;
        Ok(session.into_grants())
    })
    .await
    .map_err(|_| FetchError::Unavailable)?
}

/// Keeps this connection's scope state fresh. A rejected session is a known
/// denial; an unreachable or old server remains unknown and retries with
/// backoff until the connection ends.
pub async fn follow(
    client: &reqwest::Client,
    http_base: &str,
    auth: &ConnectionAuth,
    environment_id: &str,
    generation: u64,
    status: &StatusSender,
) {
    let mut delay = RETRY_BASE;
    loop {
        let state = match fetch(client, http_base, auth).await {
            Ok(grants) => PermissionState::Known(grants),
            Err(FetchError::Rejected) => PermissionState::Known(SessionGrants::unauthenticated()),
            Err(FetchError::Unavailable) => PermissionState::Unknown,
        };
        let known = matches!(state, PermissionState::Known(_));
        publish(
            status,
            Status::Permissions {
                environment_id: environment_id.to_owned(),
                generation,
                state,
            },
        );
        if known {
            return;
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(RETRY_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(value: serde_json::Value) -> SessionGrants {
        serde_json::from_value::<SessionResponse>(value)
            .expect("session response")
            .into_grants()
    }

    #[test]
    fn permissions_replace_scopes_even_when_empty() {
        let grants = session(serde_json::json!({
            "authenticated": true,
            "auth": {
                "policy": "loopback-browser",
                "bootstrapMethods": [],
                "sessionMethods": [],
                "sessionCookieName": "session"
            },
            "scopes": ["orchestration:operate"],
            "permissions": ["orchestration:read"]
        }));
        assert!(grants.grants(ScopeRequirement::OrchestrationRead));
        assert!(!grants.grants(ScopeRequirement::OrchestrationOperate));
        assert!(!grants.grants(ScopeRequirement::SettingsWrite));

        let empty = session(serde_json::json!({
            "authenticated": true,
            "auth": {},
            "scopes": ["orchestration:operate"],
            "permissions": ["future:permission"]
        }));
        assert!(!empty.grants(ScopeRequirement::OrchestrationOperate));
        assert!(!empty.grants(ScopeRequirement::SettingsWrite));
    }

    #[test]
    fn legacy_scopes_keep_the_parent_fallback_until_server_update_scope_exists() {
        let legacy = session(serde_json::json!({
            "authenticated": true,
            "auth": {},
            "scopes": ["orchestration:operate"]
        }));
        assert!(legacy.grants(ScopeRequirement::OrchestrationOperate));
        assert!(legacy.grants(ScopeRequirement::SettingsWrite));
        assert!(!legacy.grants(ScopeRequirement::OrchestrationRead));

        let split = session(serde_json::json!({
            "authenticated": true,
            "auth": {"serverUpdateScope": "environment:maintain"},
            "scopes": ["orchestration:operate"]
        }));
        assert!(split.grants(ScopeRequirement::OrchestrationOperate));
        assert!(!split.grants(ScopeRequirement::SettingsWrite));
    }

    #[test]
    fn diagnostics_read_uses_its_own_permission_and_legacy_read_parent() {
        let direct = session(serde_json::json!({
            "authenticated": true,
            "auth": {},
            "permissions": ["diagnostics:read"]
        }));
        assert!(direct.grants(ScopeRequirement::DiagnosticsRead));
        assert!(!direct.grants(ScopeRequirement::OrchestrationRead));

        let legacy = session(serde_json::json!({
            "authenticated": true,
            "auth": {},
            "scopes": ["orchestration:read"]
        }));
        assert!(legacy.grants(ScopeRequirement::DiagnosticsRead));
    }

    #[test]
    fn environment_maintain_uses_its_own_permission_and_legacy_operate_parent() {
        let direct = session(serde_json::json!({
            "authenticated": true,
            "auth": {},
            "permissions": ["environment:maintain"]
        }));
        assert!(direct.grants(ScopeRequirement::EnvironmentMaintain));
        assert!(!direct.grants(ScopeRequirement::OrchestrationOperate));

        let legacy = session(serde_json::json!({
            "authenticated": true,
            "auth": {},
            "scopes": ["orchestration:operate"]
        }));
        assert!(legacy.grants(ScopeRequirement::EnvironmentMaintain));
    }

    #[test]
    fn unknown_waits_without_denying_and_known_empty_denies() {
        let unknown = PermissionState::Unknown;
        assert!(!unknown.grants(ScopeRequirement::OrchestrationRead));
        assert!(!unknown.denied_scope(ScopeRequirement::OrchestrationRead));

        let denied = PermissionState::denied();
        assert!(!denied.grants(ScopeRequirement::OrchestrationRead));
        assert!(denied.denied_scope(ScopeRequirement::OrchestrationRead));

        let allowed = PermissionState::granted(ScopeRequirement::OrchestrationRead);
        assert!(allowed.grants(ScopeRequirement::OrchestrationRead));
        assert!(!allowed.denied_scope(ScopeRequirement::OrchestrationRead));
    }

    #[test]
    fn unauthenticated_and_malformed_sessions_do_not_grant() {
        let unauthenticated = session(serde_json::json!({
            "authenticated": false,
            "auth": {},
            "scopes": ["orchestration:operate"],
            "permissions": ["orchestration:operate"]
        }));
        assert!(!unauthenticated.grants(ScopeRequirement::OrchestrationOperate));
        assert!(
            serde_json::from_value::<SessionResponse>(serde_json::json!({
                "authenticated": true
            }))
            .is_ok()
        );
    }
}
