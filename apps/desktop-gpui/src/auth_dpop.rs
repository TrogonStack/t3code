//! The environment side of T3 Connect: trading the relay's one-time bootstrap credential for a
//! DPoP-bound access token, and the DPoP-bound WebSocket ticket. Mirrors
//! `exchangeRemoteDpopAccessToken` and `resolveRemoteDpopWebSocketConnectionUrl` in
//! `packages/client-runtime/src/authorization/remote.ts`.

use std::sync::Arc;

use serde::Deserialize;

use crate::auth::{AuthError, now_ms};
use crate::dpop::{DpopKey, normalize_htu, random_jti};

const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:access_token";
const BOOTSTRAP_TOKEN_TYPE: &str = "urn:t3:params:oauth:token-type:environment-bootstrap";

/// A DPoP-bound environment session: the key that signs every request and the token it binds.
#[derive(Clone)]
pub struct DpopSession {
    pub key: Arc<DpopKey>,
    pub access_token: String,
    /// The socket base the relay named; `None` derives it from the HTTP base.
    pub ws_base: Option<String>,
    /// `relay` or `direct`, as the server records it.
    pub connection_method: &'static str,
}

impl std::fmt::Debug for DpopSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DpopSession")
            .field("access_token", &"<redacted>")
            .field("ws_base", &self.ws_base)
            .field("connection_method", &self.connection_method)
            .finish()
    }
}

/// A freshly exchanged token. It lives an hour; a rejected one is replaced by a new exchange.
pub struct DpopToken {
    pub access_token: String,
    pub expires_in_secs: Option<u64>,
}

#[derive(Deserialize)]
struct TokenResult {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct TicketResult {
    ticket: String,
}

pub(crate) fn proof(
    key: &DpopKey,
    method: &str,
    url: &str,
    access_token: Option<&str>,
) -> Result<String, AuthError> {
    let jti = random_jti().map_err(AuthError::Failed)?;
    key.proof(method, url, access_token, now_ms() / 1_000, &jti)
        .map_err(AuthError::Failed)
}

/// `POST /oauth/token` with a proof for that URL and no access token yet.
pub async fn exchange_dpop_token(
    client: &reqwest::Client,
    http_base: &str,
    key: &DpopKey,
    bootstrap_credential: &str,
) -> Result<DpopToken, AuthError> {
    let url = format!("{}/oauth/token", http_base.trim_end_matches('/'));
    let response = client
        .post(&url)
        .header("dpop", proof(key, "POST", &url, None)?)
        .form(&[
            ("grant_type", GRANT_TYPE),
            ("subject_token", bootstrap_credential),
            ("subject_token_type", BOOTSTRAP_TOKEN_TYPE),
            ("requested_token_type", ACCESS_TOKEN_TYPE),
            ("client_label", "T3 Code Desktop (GPUI)"),
            ("client_device_type", "desktop"),
        ])
        .send()
        .await?;
    let status = response.status();
    if status.is_client_error() {
        return Err(AuthError::Rejected(status.as_u16()));
    }
    let result: TokenResult = response.error_for_status()?.json().await?;
    Ok(DpopToken {
        access_token: result.access_token,
        expires_in_secs: result.expires_in,
    })
}

/// Renews a direct-paired session with the same device key (`accessTokenRenewal`).
pub async fn renew_dpop_token(
    client: &reqwest::Client,
    http_base: &str,
    key: &DpopKey,
    access_token: &str,
) -> Result<DpopToken, AuthError> {
    let url = format!("{}/oauth/token", http_base.trim_end_matches('/'));
    let response = client
        .post(&url)
        .header("dpop", proof(key, "POST", &url, None)?)
        .form(&[
            ("grant_type", GRANT_TYPE),
            ("subject_token", access_token),
            ("subject_token_type", ACCESS_TOKEN_TYPE),
            ("requested_token_type", ACCESS_TOKEN_TYPE),
            ("client_label", "T3 Code Desktop (GPUI)"),
            ("client_device_type", "desktop"),
        ])
        .send()
        .await?;
    let status = response.status();
    if status.is_client_error() {
        return Err(AuthError::Rejected(status.as_u16()));
    }
    let result: TokenResult = response.error_for_status()?.json().await?;
    Ok(DpopToken {
        access_token: result.access_token,
        expires_in_secs: result.expires_in,
    })
}

fn get_request(
    client: &reqwest::Client,
    http_base: &str,
    session: &DpopSession,
    path: &str,
) -> Result<reqwest::RequestBuilder, AuthError> {
    let url = format!("{}{path}", http_base.trim_end_matches('/'));
    Ok(client
        .get(&url)
        .header("authorization", format!("DPoP {}", session.access_token))
        .header(
            "dpop",
            proof(&session.key, "GET", &url, Some(&session.access_token))?,
        ))
}

/// An authenticated GET on the environment. The proof names the exact URL and
/// binds the access token, as the WebSocket ticket and relay requests do.
pub async fn get(
    client: &reqwest::Client,
    http_base: &str,
    session: &DpopSession,
    path: &str,
) -> Result<reqwest::Response, AuthError> {
    Ok(get_request(client, http_base, session, path)?
        .send()
        .await?)
}

fn post_request(
    client: &reqwest::Client,
    http_base: &str,
    session: &DpopSession,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<reqwest::RequestBuilder, AuthError> {
    let url = format!("{}{path}", http_base.trim_end_matches('/'));
    let request = client
        .post(&url)
        .header("authorization", format!("DPoP {}", session.access_token))
        .header(
            "dpop",
            proof(&session.key, "POST", &url, Some(&session.access_token))?,
        );
    Ok(match body {
        Some(body) => request.json(body),
        None => request,
    })
}

/// An authenticated POST on the environment, with a proof for this exact URL.
pub async fn post(
    client: &reqwest::Client,
    http_base: &str,
    session: &DpopSession,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<reqwest::Response, AuthError> {
    Ok(post_request(client, http_base, session, path, body)?
        .send()
        .await?)
}

/// A binary POST with the proof for this exact URL.
pub async fn post_bytes(
    client: &reqwest::Client,
    http_base: &str,
    session: &DpopSession,
    path: &str,
    body: Vec<u8>,
) -> Result<reqwest::Response, AuthError> {
    let url = format!("{}{path}", http_base.trim_end_matches('/'));
    let request = client
        .post(&url)
        .header("authorization", format!("DPoP {}", session.access_token))
        .header(
            "dpop",
            proof(&session.key, "POST", &url, Some(&session.access_token))?,
        )
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .body(body);
    Ok(request.send().await?)
}

/// An RPC ticket bound to the key. A server without the `/:use` route answers 404 and gets the
/// bare path, which needs its own proof because the proof names the path it signs.
pub async fn issue_dpop_ws_ticket(
    client: &reqwest::Client,
    http_base: &str,
    key: &DpopKey,
    access_token: &str,
) -> Result<String, AuthError> {
    issue_dpop_ws_ticket_for(client, http_base, key, access_token, "rpc").await
}

/// A ticket for one WebSocket use (`rpc` or `media`), bound to the key.
pub async fn issue_dpop_ws_ticket_for(
    client: &reqwest::Client,
    http_base: &str,
    key: &DpopKey,
    access_token: &str,
    use_name: &'static str,
) -> Result<String, AuthError> {
    let base = http_base.trim_end_matches('/');
    let mint = |path: String| async move {
        let url = format!("{base}{path}");
        client
            .post(&url)
            .header("authorization", format!("DPoP {access_token}"))
            .header("dpop", proof(key, "POST", &url, Some(access_token))?)
            .send()
            .await
            .map_err(AuthError::from)
    };
    let mut response = mint(format!("/api/auth/websocket-ticket/{use_name}")).await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        response = mint("/api/auth/websocket-ticket".to_owned()).await?;
    }
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(AuthError::Rejected(status.as_u16()));
    }
    let result: TicketResult = response.error_for_status()?.json().await?;
    Ok(result.ticket)
}

/// The proof that rides in the `dpop` query parameter of the upgrade (a socket cannot set
/// headers). It names the socket URL as the HTTP request the server sees, and its `ath` is the
/// ticket.
pub fn upgrade_proof(
    key: &DpopKey,
    ws_url: &reqwest::Url,
    ticket: &str,
) -> Result<String, AuthError> {
    let scheme = if ws_url.scheme() == "wss" {
        "https"
    } else {
        "http"
    };
    let host = ws_url.host_str().unwrap_or_default();
    let authority = match ws_url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    let target = format!("{scheme}://{authority}{}", ws_url.path());
    let htu = normalize_htu(&target)
        .ok_or_else(|| AuthError::Failed("DPoP URL is invalid.".to_owned()))?;
    proof(key, "GET", &htu, Some(ticket))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;

    fn payload(proof: &str) -> serde_json::Value {
        serde_json::from_slice(&B64.decode(proof.split('.').nth(1).unwrap()).unwrap()).unwrap()
    }

    #[test]
    fn the_upgrade_proof_names_the_https_socket_url_and_binds_the_ticket() {
        let key = DpopKey::generate().unwrap();
        let url = reqwest::Url::parse("wss://env.example:8443/ws?wsTicket=t&x=1").unwrap();
        let claims = payload(&upgrade_proof(&key, &url, "ticket-1").unwrap());
        assert_eq!(claims["htm"], "GET");
        assert_eq!(claims["htu"], "https://env.example:8443/ws");
        assert_eq!(
            claims["ath"],
            B64.encode(<sha2::Sha256 as sha2::Digest>::digest(b"ticket-1"))
        );
    }

    #[test]
    fn a_plain_socket_maps_to_http() {
        let key = DpopKey::generate().unwrap();
        let url = reqwest::Url::parse("ws://127.0.0.1:3773/ws").unwrap();
        let claims = payload(&upgrade_proof(&key, &url, "t").unwrap());
        assert_eq!(claims["htu"], "http://127.0.0.1:3773/ws");
    }

    #[test]
    fn a_session_never_debugs_its_token() {
        let session = DpopSession {
            key: Arc::new(DpopKey::generate().unwrap()),
            access_token: "SECRET".into(),
            ws_base: None,
            connection_method: "relay",
        };
        assert!(!format!("{session:?}").contains("SECRET"));
    }

    #[test]
    fn session_get_signs_the_exact_url_without_exposing_the_token() {
        let session = DpopSession {
            key: Arc::new(DpopKey::generate().unwrap()),
            access_token: "SECRET".into(),
            ws_base: None,
            connection_method: "relay",
        };
        let client = reqwest::Client::new();
        let request = get_request(
            &client,
            "https://env.example/",
            &session,
            "/api/auth/session",
        )
        .unwrap()
        .build()
        .unwrap();
        assert_eq!(
            request.url().as_str(),
            "https://env.example/api/auth/session"
        );
        assert_eq!(
            request.headers()["authorization"],
            "DPoP SECRET",
            "the request uses the DPoP scheme"
        );
        let proof = request.headers()["dpop"].to_str().unwrap();
        assert!(!proof.contains("SECRET"));
        let claims = payload(proof);
        assert_eq!(claims["htm"], "GET");
        assert_eq!(claims["htu"], "https://env.example/api/auth/session");
        assert_eq!(
            claims["ath"],
            B64.encode(<sha2::Sha256 as sha2::Digest>::digest(b"SECRET"))
        );
    }

    #[test]
    fn device_approval_post_binds_the_environment_token_and_endpoint() {
        let session = DpopSession {
            key: Arc::new(DpopKey::generate().unwrap()),
            access_token: "fixture-token".into(),
            ws_base: None,
            connection_method: "relay",
        };
        let mutation = crate::settings_access::AccessMutation::ApproveConnectDevice {
            pairing_link_id: "link-1".to_owned(),
        };
        let request = post_request(
            &reqwest::Client::new(),
            "https://env.example/",
            &session,
            mutation.path(),
            mutation.payload().as_ref(),
        )
        .unwrap()
        .build()
        .unwrap();
        assert_eq!(request.method(), reqwest::Method::POST);
        assert_eq!(
            request.url().as_str(),
            "https://env.example/api/auth/connect-devices/approve"
        );
        let proof = request.headers()["dpop"].to_str().unwrap();
        let claims = payload(proof);
        assert_eq!(claims["htm"], "POST");
        assert_eq!(claims["htu"], request.url().as_str());
        assert_eq!(
            claims["ath"],
            B64.encode(<sha2::Sha256 as sha2::Digest>::digest(b"fixture-token"))
        );
    }
}
