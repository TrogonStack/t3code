//! The managed T3 Connect relay client, mirroring
//! `packages/client-runtime/src/relay/managedRelay.ts` and the endpoints in
//! `packages/contracts/src/relay.ts`.
//!
//! A Clerk session JWT is exchanged (RFC 8693) for a DPoP-bound relay access token, which then
//! authorizes `connect` and `status` calls. Tokens are cached per scope set and dropped five
//! seconds before they expire; a token the relay rejects is dropped and fetched once more.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;

use crate::dpop::{DpopKey, random_jti};

pub const DEFAULT_RELAY_URL: &str = "https://relay.t3.codes";
/// The public client id the web and desktop clients use.
pub const CLIENT_ID: &str = "t3-web";
pub const CONNECT_SCOPE: &str = "environment:connect";
#[cfg(test)]
pub const STATUS_SCOPE: &str = "environment:status";

const EXPIRY_GUARD_MS: u64 = 5_000;
const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const SUBJECT_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:jwt";
const ACCESS_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:access_token";

#[derive(Debug)]
pub enum RelayError {
    /// The relay refused the credential (401); a retry needs a fresh one.
    Rejected(u16),
    Failed(String),
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected(status) => write!(f, "the relay refused the credential ({status})"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagedEndpoint {
    pub http_base_url: String,
    pub ws_base_url: String,
    #[serde(default)]
    pub provider_kind: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelayEnvironment {
    pub environment_id: String,
    pub label: String,
    pub endpoint: ManagedEndpoint,
}

impl RelayEnvironment {
    pub fn is_managed_tunnel(&self) -> bool {
        self.endpoint.provider_kind.as_deref() == Some("cloudflare_tunnel")
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct T3ChatLink {
    pub email: String,
    pub plan: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct T3ChatLinkResponse {
    pub available: bool,
    pub link: Option<T3ChatLink>,
    #[serde(default)]
    pub max_tunnels_override: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelUpgrade {
    Link,
    Pro,
    Premier,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelUsage {
    pub used: u32,
    pub limit: u32,
    pub upgrade: Option<TunnelUpgrade>,
}

pub fn used_tunnels(environments: &[RelayEnvironment]) -> u32 {
    environments
        .iter()
        .filter(|environment| environment.is_managed_tunnel())
        .count() as u32
}

/// `managedTunnelCap` from `managedRelayState.ts`.
pub fn tunnel_usage(used: u32, t3chat: &T3ChatLinkResponse) -> TunnelUsage {
    const DEFAULT: u32 = 3;
    const PRO: u32 = 10;
    const PREMIER: u32 = 100;
    if let Some(limit) = t3chat.max_tunnels_override {
        return TunnelUsage {
            used,
            limit,
            upgrade: None,
        };
    }
    if !t3chat.available {
        return TunnelUsage {
            used,
            limit: DEFAULT,
            upgrade: None,
        };
    }
    let (limit, upgrade) = match t3chat.link.as_ref().map(|link| link.plan.as_str()) {
        Some("premier") => (PREMIER, None),
        Some("pro") => (PRO, Some(TunnelUpgrade::Premier)),
        Some("free") => (DEFAULT, Some(TunnelUpgrade::Pro)),
        None => (DEFAULT, Some(TunnelUpgrade::Link)),
        _ => (DEFAULT, None),
    };
    TunnelUsage {
        used,
        limit,
        upgrade,
    }
}

#[derive(Deserialize)]
struct ListResponse {
    environments: Vec<RelayEnvironment>,
}

/// The one-time bootstrap credential for an environment, bound to our key thumbprint.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectGrant {
    pub environment_id: String,
    pub endpoint: ManagedEndpoint,
    pub credential: String,
    pub expires_at: String,
}

impl std::fmt::Debug for ConnectGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectGrant")
            .field("environment_id", &self.environment_id)
            .field("endpoint", &self.endpoint)
            .field("credential", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
    scope: String,
}

#[derive(Clone)]
struct CachedToken {
    access_token: String,
    scopes: Vec<String>,
    thumbprint: String,
    expires_at_ms: u64,
}

/// `matchesCachedToken`: same key, covers every scope, and not about to expire.
fn usable(token: &CachedToken, thumbprint: &str, scopes: &[&str], now_ms: u64) -> bool {
    token.thumbprint == thumbprint
        && token.expires_at_ms > now_ms + EXPIRY_GUARD_MS
        && scopes
            .iter()
            .all(|scope| token.scopes.iter().any(|have| have == scope))
}

fn scope_set_equals(granted: &str, requested: &[&str]) -> bool {
    let mut have: Vec<&str> = granted.split_whitespace().collect();
    let mut want: Vec<&str> = requested.to_vec();
    have.sort_unstable();
    have.dedup();
    want.sort_unstable();
    want.dedup();
    have == want
}

/// The form body of the RFC 8693 exchange.
fn exchange_form(
    clerk_token: &str,
    relay_url: &str,
    scopes: &[&str],
) -> Vec<(&'static str, String)> {
    vec![
        ("grant_type", GRANT_TYPE.to_owned()),
        ("subject_token", clerk_token.to_owned()),
        ("subject_token_type", SUBJECT_TOKEN_TYPE.to_owned()),
        ("requested_token_type", ACCESS_TOKEN_TYPE.to_owned()),
        ("resource", relay_url.to_owned()),
        ("scope", scopes.join(" ")),
        ("client_id", CLIENT_ID.to_owned()),
    ]
}

/// The body `connectEnvironment` sends: the deprecated `clientKeyThumbprint` alias, as web does.
fn connect_body(device_id: Option<&str>, thumbprint: &str) -> serde_json::Value {
    let mut body = serde_json::json!({ "clientKeyThumbprint": thumbprint });
    if let Some(device_id) = device_id.filter(|id| !id.is_empty()) {
        body["deviceId"] = serde_json::json!(device_id);
    }
    body
}

pub struct RelayClient {
    http: reqwest::Client,
    relay_url: String,
    key: Arc<DpopKey>,
    tokens: Mutex<Vec<CachedToken>>,
}

impl RelayClient {
    pub fn new(relay_url: &str, key: Arc<DpopKey>) -> Self {
        Self {
            http: reqwest::Client::new(),
            relay_url: relay_url.trim_end_matches('/').to_owned(),
            key,
            tokens: Mutex::new(Vec::new()),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.relay_url)
    }

    fn proof(
        &self,
        method: &str,
        url: &str,
        access_token: Option<&str>,
    ) -> Result<String, RelayError> {
        let now = crate::auth::now_ms() / 1_000;
        let jti = random_jti().map_err(RelayError::Failed)?;
        self.key
            .proof(method, url, access_token, now, &jti)
            .map_err(RelayError::Failed)
    }

    fn cached(&self, scopes: &[&str]) -> Option<CachedToken> {
        let thumbprint = self.key.thumbprint();
        let now = crate::auth::now_ms();
        self.tokens
            .lock()
            .ok()?
            .iter()
            .find(|token| usable(token, &thumbprint, scopes, now))
            .cloned()
    }

    fn forget(&self, access_token: &str) {
        if let Ok(mut tokens) = self.tokens.lock() {
            tokens.retain(|token| token.access_token != access_token);
        }
    }

    async fn access_token(
        &self,
        clerk_token: &str,
        scopes: &[&str],
    ) -> Result<CachedToken, RelayError> {
        if let Some(token) = self.cached(scopes) {
            return Ok(token);
        }
        let url = self.url("/v1/client/dpop-token");
        let proof = self.proof("POST", &url, None)?;
        let response = self
            .http
            .post(&url)
            .header("dpop", proof)
            .form(&exchange_form(clerk_token, &self.relay_url, scopes))
            .send()
            .await
            .map_err(|error| RelayError::Failed(format!("relay token exchange failed: {error}")))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(RelayError::Rejected(status.as_u16()));
        }
        if !status.is_success() {
            return Err(RelayError::Failed(format!(
                "relay token exchange returned {status}"
            )));
        }
        let body: TokenResponse = response.json().await.map_err(|error| {
            RelayError::Failed(format!("relay token response unreadable: {error}"))
        })?;
        if !scope_set_equals(&body.scope, scopes) {
            return Err(RelayError::Failed(
                "Relay granted unexpected DPoP access token scopes.".to_owned(),
            ));
        }
        let token = CachedToken {
            access_token: body.access_token,
            scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
            thumbprint: self.key.thumbprint(),
            expires_at_ms: crate::auth::now_ms() + body.expires_in * 1_000,
        };
        if let Ok(mut tokens) = self.tokens.lock() {
            tokens.push(token.clone());
        }
        Ok(token)
    }

    /// Run a DPoP-authorized request, refreshing a rejected cached token exactly once.
    async fn dpop_request(
        &self,
        clerk_token: &str,
        scopes: &[&str],
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<reqwest::Response, RelayError> {
        let url = self.url(path);
        for attempt in 0..2 {
            let token = self.access_token(clerk_token, scopes).await?;
            let proof = self.proof(method, &url, Some(&token.access_token))?;
            let builder = match method {
                "GET" => self.http.get(&url),
                _ => self.http.post(&url),
            };
            let mut builder = builder
                .header("authorization", format!("DPoP {}", token.access_token))
                .header("dpop", proof);
            if let Some(body) = &body {
                builder = builder.json(body);
            }
            let response = builder
                .send()
                .await
                .map_err(|error| RelayError::Failed(format!("relay request failed: {error}")))?;
            if response.status() == reqwest::StatusCode::UNAUTHORIZED {
                self.forget(&token.access_token);
                if attempt == 0 {
                    continue;
                }
                return Err(RelayError::Rejected(401));
            }
            return Ok(response);
        }
        Err(RelayError::Rejected(401))
    }

    /// `GET /v1/environments` with the Clerk token as a bearer.
    pub async fn list_environments(
        &self,
        clerk_token: &str,
    ) -> Result<Vec<RelayEnvironment>, RelayError> {
        let response = self
            .http
            .get(self.url("/v1/environments"))
            .bearer_auth(clerk_token)
            .send()
            .await
            .map_err(|error| RelayError::Failed(format!("relay list failed: {error}")))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(RelayError::Rejected(status.as_u16()));
        }
        if !status.is_success() {
            return Err(RelayError::Failed(format!("relay list returned {status}")));
        }
        let body: ListResponse = response
            .json()
            .await
            .map_err(|error| RelayError::Failed(format!("relay list unreadable: {error}")))?;
        Ok(body.environments)
    }

    /// `GET /v1/client/t3chat-link` with the signed-in user's bearer token.
    pub async fn t3_chat_link(&self, clerk_token: &str) -> Result<T3ChatLinkResponse, RelayError> {
        let response = self
            .http
            .get(self.url("/v1/client/t3chat-link"))
            .bearer_auth(clerk_token)
            .send()
            .await
            .map_err(|error| RelayError::Failed(format!("t3 chat link request failed: {error}")))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(RelayError::Rejected(status.as_u16()));
        }
        if !status.is_success() {
            return Err(RelayError::Failed(format!(
                "t3 chat link request returned {status}"
            )));
        }
        response.json().await.map_err(|error| {
            RelayError::Failed(format!("t3 chat link response unreadable: {error}"))
        })
    }

    /// Mint a one-time bootstrap credential for an environment.
    pub async fn connect_environment(
        &self,
        clerk_token: &str,
        environment_id: &str,
        device_id: Option<&str>,
    ) -> Result<ConnectGrant, RelayError> {
        let body = connect_body(device_id, &self.key.thumbprint());
        let response = self
            .dpop_request(
                clerk_token,
                &[CONNECT_SCOPE],
                "POST",
                &format!("/v1/environments/{environment_id}/connect"),
                Some(body),
            )
            .await?;
        let status = response.status();
        if !status.is_success() {
            return Err(RelayError::Failed(format!(
                "relay connect returned {status}"
            )));
        }
        response
            .json()
            .await
            .map_err(|error| RelayError::Failed(format!("relay connect unreadable: {error}")))
    }

    /// `POST /v1/client/environment-link-challenges` with the Clerk session as a bearer.
    pub async fn create_environment_link_challenge(
        &self,
        clerk_token: &str,
        managed_tunnels_enabled: bool,
    ) -> Result<String, RelayError> {
        let value = self
            .post_bearer_json(
                "/v1/client/environment-link-challenges",
                clerk_token,
                &environment_link_flags(managed_tunnels_enabled),
            )
            .await?;
        value
            .get("challenge")
            .and_then(serde_json::Value::as_str)
            .filter(|challenge| !challenge.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| RelayError::Failed("relay challenge response unreadable".to_owned()))
    }

    /// `POST /v1/client/environment-links`. The credential stays in the return value.
    pub async fn link_environment(
        &self,
        clerk_token: &str,
        proof: &str,
        managed_tunnels_enabled: bool,
    ) -> Result<EnvironmentLink, RelayError> {
        let mut body = environment_link_flags(managed_tunnels_enabled);
        body["proof"] = serde_json::Value::String(proof.to_owned());
        let value = self
            .post_bearer_json("/v1/client/environment-links", clerk_token, &body)
            .await?;
        EnvironmentLink::from_value(&value)
    }

    pub fn relay_url(&self) -> &str {
        &self.relay_url
    }

    pub async fn unlink_environment(
        &self,
        clerk_token: &str,
        environment_id: &str,
    ) -> Result<(), RelayError> {
        let invalid = || RelayError::Failed("The relay address is invalid.".to_owned());
        let mut url = reqwest::Url::parse(&self.url("/v1/client/environment-links"))
            .map_err(|_| invalid())?;
        url.path_segments_mut()
            .map_err(|_| invalid())?
            .push(environment_id);
        let request = self.http.delete(url).bearer_auth(clerk_token).send();
        let response = tokio::time::timeout(Duration::from_secs(60), request)
            .await
            .map_err(|_| RelayError::Failed("Relay unlink timed out.".to_owned()))?
            .map_err(|_| RelayError::Failed("Could not contact the relay.".to_owned()))?;
        if !response.status().is_success() {
            return Err(RelayError::Rejected(response.status().as_u16()));
        }
        Ok(())
    }

    async fn post_bearer_json(
        &self,
        path: &str,
        clerk_token: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, RelayError> {
        let url = self.url(path);
        tokio::time::timeout(Duration::from_secs(60), async {
            let response = self
                .http
                .post(&url)
                .bearer_auth(clerk_token)
                .json(body)
                .send()
                .await
                .map_err(|_| RelayError::Failed("Could not contact the relay.".to_owned()))?;
            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                return Err(RelayError::Rejected(status.as_u16()));
            }
            let value = response
                .json::<serde_json::Value>()
                .await
                .unwrap_or(serde_json::Value::Null);
            if !status.is_success() {
                return Err(relay_refusal("T3 Connect", status.as_u16(), &value));
            }
            Ok(value)
        })
        .await
        .map_err(|_| RelayError::Failed("relay request timed out".to_owned()))?
    }
}

/// The relay's link result. `Debug` is intentionally absent: it carries the environment credential.
pub struct EnvironmentLink {
    pub environment_id: String,
    pub provider_kind: String,
    pub cloud_user_id: String,
    pub relay_issuer: String,
    pub environment_credential: String,
    pub cloud_mint_public_key: String,
    pub endpoint_runtime: serde_json::Value,
}

impl EnvironmentLink {
    fn from_value(value: &serde_json::Value) -> Result<Self, RelayError> {
        let field = |name: &str| {
            value
                .get(name)
                .and_then(serde_json::Value::as_str)
                .filter(|field| !field.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| RelayError::Failed("relay link response unreadable".to_owned()))
        };
        let provider_kind = value
            .get("endpoint")
            .and_then(|endpoint| endpoint.get("providerKind"))
            .and_then(serde_json::Value::as_str)
            .filter(|kind| !kind.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| RelayError::Failed("relay link response unreadable".to_owned()))?;
        Ok(Self {
            environment_id: field("environmentId")?,
            provider_kind,
            cloud_user_id: field("cloudUserId")?,
            relay_issuer: field("relayIssuer")?,
            environment_credential: field("environmentCredential")?,
            cloud_mint_public_key: field("cloudMintPublicKey")?,
            endpoint_runtime: value
                .get("endpointRuntime")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        })
    }
}

fn environment_link_flags(managed_tunnels_enabled: bool) -> serde_json::Value {
    serde_json::json!({
        "notificationsEnabled": true,
        "liveActivitiesEnabled": true,
        "managedTunnelsEnabled": managed_tunnels_enabled,
    })
}

/// A refusal the UI can show. Credential and proof fields stay out of the sentence.
fn relay_refusal(action: &str, status: u16, body: &serde_json::Value) -> RelayError {
    if let Some(max) = body.get("maxTunnels").and_then(serde_json::Value::as_u64) {
        return RelayError::Failed(format!(
            "This account is at its T3 Connect tunnel limit ({max})."
        ));
    }
    let detail = match body.get("reason").and_then(serde_json::Value::as_str) {
        Some("challenge_invalid") => "The link challenge expired or was refused",
        Some("not_authorized") => "The account is not authorized to link this environment",
        _ => "The relay refused the request",
    };
    RelayError::Failed(format!(
        "{action} request failed (HTTP {status}). {detail}."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(scopes: &[&str], expires_at_ms: u64) -> CachedToken {
        CachedToken {
            access_token: "a".into(),
            scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
            thumbprint: "tp".into(),
            expires_at_ms,
        }
    }

    #[test]
    fn a_cached_token_needs_key_scope_and_five_seconds_of_life() {
        let t = token(&[CONNECT_SCOPE, STATUS_SCOPE], 100_000);
        assert!(usable(&t, "tp", &[CONNECT_SCOPE], 10_000));
        assert!(usable(&t, "tp", &[CONNECT_SCOPE, STATUS_SCOPE], 10_000));
        assert!(!usable(&t, "other", &[CONNECT_SCOPE], 10_000));
        assert!(!usable(&t, "tp", &["mobile:registration"], 10_000));
        assert!(!usable(&t, "tp", &[CONNECT_SCOPE], 95_000));
        assert!(usable(&t, "tp", &[CONNECT_SCOPE], 94_999));
    }

    #[test]
    fn granted_scopes_must_equal_requested_ignoring_order() {
        assert!(scope_set_equals("a b", &["b", "a"]));
        assert!(!scope_set_equals("a b", &["a"]));
        assert!(!scope_set_equals("a", &["a", "b"]));
    }

    #[test]
    fn the_exchange_form_names_the_relay_as_the_resource() {
        let form = exchange_form("jwt", "https://relay.t3.codes", &[CONNECT_SCOPE]);
        let get = |key: &str| {
            form.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("grant_type"), Some(GRANT_TYPE));
        assert_eq!(get("resource"), Some("https://relay.t3.codes"));
        assert_eq!(get("scope"), Some("environment:connect"));
        assert_eq!(get("client_id"), Some("t3-web"));
        assert_eq!(get("subject_token"), Some("jwt"));
    }

    #[test]
    fn the_connect_body_binds_the_thumbprint_and_optional_device() {
        assert_eq!(
            connect_body(None, "tp"),
            serde_json::json!({ "clientKeyThumbprint": "tp" })
        );
        assert_eq!(
            connect_body(Some("dev"), "tp"),
            serde_json::json!({ "clientKeyThumbprint": "tp", "deviceId": "dev" })
        );
        assert_eq!(
            connect_body(Some(""), "tp"),
            serde_json::json!({ "clientKeyThumbprint": "tp" })
        );
    }

    #[test]
    fn responses_parse_and_never_debug_the_credential() {
        let grant: ConnectGrant = serde_json::from_str(
            r#"{"environmentId":"e","endpoint":{"httpBaseUrl":"https://h","wsBaseUrl":"wss://h","providerKind":"x"},"credential":"SECRET","expiresAt":"t"}"#,
        )
        .unwrap();
        assert!(!format!("{grant:?}").contains("SECRET"));
        let list: ListResponse = serde_json::from_str(
            r#"{"environments":[{"environmentId":"e","label":"L","endpoint":{"httpBaseUrl":"https://h","wsBaseUrl":"wss://h","providerKind":"x"},"linkedAt":"t"}]}"#,
        )
        .unwrap();
        assert_eq!(list.environments[0].label, "L");
    }

    #[test]
    fn a_link_refusal_names_the_reason_and_leaves_credentials_out() {
        let body = serde_json::json!({
            "environmentCredential": "cred-marker",
            "proof": "proof-marker",
            "reason": "challenge_invalid",
            "traceId": "trace-1",
        });
        let RelayError::Failed(message) = relay_refusal("T3 Connect", 400, &body) else {
            panic!("expected a failed relay error");
        };
        assert!(message.contains("challenge expired or was refused"));
        assert!(!message.contains("trace-1"));
        assert!(!message.contains("cred-marker"));
        assert!(!message.contains("proof-marker"));
        assert_eq!(
            environment_link_flags(false)["managedTunnelsEnabled"],
            false
        );
        assert_eq!(environment_link_flags(true)["managedTunnelsEnabled"], true);
    }

    fn environment(provider_kind: &str) -> RelayEnvironment {
        RelayEnvironment {
            environment_id: "env".to_owned(),
            label: "Env".to_owned(),
            endpoint: ManagedEndpoint {
                http_base_url: "https://env.example".to_owned(),
                ws_base_url: "wss://env.example".to_owned(),
                provider_kind: Some(provider_kind.to_owned()),
            },
        }
    }

    #[test]
    fn tunnel_usage_matches_the_web_cap_rules() {
        let response = |available, plan: Option<&str>, max_tunnels_override| T3ChatLinkResponse {
            available,
            link: plan.map(|plan| T3ChatLink {
                email: "test-account".to_owned(),
                plan: plan.to_owned(),
            }),
            max_tunnels_override,
        };
        assert_eq!(
            tunnel_usage(2, &response(true, Some("free"), None)),
            TunnelUsage {
                used: 2,
                limit: 3,
                upgrade: Some(TunnelUpgrade::Pro),
            }
        );
        assert_eq!(
            tunnel_usage(4, &response(true, Some("pro"), None)),
            TunnelUsage {
                used: 4,
                limit: 10,
                upgrade: Some(TunnelUpgrade::Premier),
            }
        );
        assert_eq!(
            tunnel_usage(1, &response(true, Some("premier"), None)),
            TunnelUsage {
                used: 1,
                limit: 100,
                upgrade: None,
            }
        );
        assert_eq!(
            tunnel_usage(2, &response(true, None, None)),
            TunnelUsage {
                used: 2,
                limit: 3,
                upgrade: Some(TunnelUpgrade::Link),
            }
        );
        assert_eq!(
            tunnel_usage(2, &response(true, Some("pro"), Some(7))),
            TunnelUsage {
                used: 2,
                limit: 7,
                upgrade: None,
            }
        );
        assert_eq!(
            tunnel_usage(2, &response(false, None, None)),
            TunnelUsage {
                used: 2,
                limit: 3,
                upgrade: None,
            }
        );
    }

    #[test]
    fn used_tunnels_counts_only_cloudflare_tunnel_endpoints() {
        let environments = vec![environment("cloudflare_tunnel"), environment("manual")];
        assert_eq!(used_tunnels(&environments), 1);
    }

    async fn serve_json(body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = socket.read(&mut chunk).await.expect("read");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.expect("head");
            socket.write_all(body.as_bytes()).await.expect("body");
        });
        format!("http://{address}")
    }

    #[tokio::test]
    async fn t3_chat_link_and_environment_calls_use_the_relay_contract() {
        let url =
            serve_json(r#"{"available":true,"link":{"email":"test-account","plan":"pro"}}"#).await;
        let client = RelayClient::new(&url, Arc::new(DpopKey::generate().expect("key")));
        let link = client.t3_chat_link("token").await.expect("t3 chat link");
        assert_eq!(link.link.map(|link| link.plan), Some("pro".to_owned()));

        let url = serve_json(
            r#"{"environments":[{"environmentId":"env","label":"Env","endpoint":{"httpBaseUrl":"https://env.example","wsBaseUrl":"wss://env.example","providerKind":"cloudflare_tunnel"},"linkedAt":"t"}]}"#,
        )
        .await;
        let client = RelayClient::new(&url, Arc::new(DpopKey::generate().expect("key")));
        let environments = client
            .list_environments("token")
            .await
            .expect("environments");
        assert_eq!(used_tunnels(&environments), 1);
    }
}
