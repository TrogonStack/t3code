//! The HTTP half of an asset load: the signed URL `assets.createUrl` minted is fetched and the
//! bytes come back through `Status::Call`, as the web's `<img src>` fetches a favicon.

use crate::favicon::MAX_IMAGE_BYTES;
use crate::html_artifact::{Artifact, MAX_ARTIFACT_BYTES};
use crate::html_source::Source;
use crate::status::{CallEvent, Status, StatusSender, publish};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_SOURCE_BYTES: usize = 16 * 1024;

/// Fetches assets of one environment.
pub struct Fetcher {
    client: reqwest::Client,
    base: String,
}

impl Fetcher {
    pub fn new(base: &str) -> Self {
        Self {
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("the asset client configuration is static"),
            base: base.to_owned(),
        }
    }

    /// Answers on `token` with `{ "type", "data" }` (base64), or a failure.
    pub fn start(&self, token: u64, relative_url: &str, status: &StatusSender) {
        let client = self.client.clone();
        let url = resolve(&self.base, relative_url);
        let status = status.clone();
        tokio::spawn(async move {
            let event = match tokio::time::timeout(TIMEOUT, get(&client, url)).await {
                Ok(Ok(value)) => CallEvent::Done(value),
                Ok(Err(reason)) => CallEvent::Failed(reason),
                Err(_) => CallEvent::Failed("The asset timed out".to_owned()),
            };
            publish(&status, Status::Call { token, event });
        });
    }

    pub fn html_source(&self, relative_url: &str) -> impl Future<Output = Option<Source>> + use<> {
        let client = self.client.clone();
        let url = resolve_html_source(&self.base, relative_url);
        async move {
            tokio::time::timeout(TIMEOUT, read_html_source(&client, url?))
                .await
                .ok()
                .flatten()
        }
    }

    pub fn html_artifact(
        &self,
        relative_url: &str,
    ) -> impl Future<Output = Option<Artifact>> + use<> {
        let client = self.client.clone();
        let url = resolve_html_source(&self.base, relative_url);
        async move {
            tokio::time::timeout(TIMEOUT, read_html_artifact(&client, url?))
                .await
                .ok()
                .flatten()
        }
    }
}

fn resolve_html_source(base: &str, relative_url: &str) -> Option<reqwest::Url> {
    // Only the signed route may be fetched. URL resolution can normalize path traversal.
    if relative_url.len() > 4096 {
        return None;
    }
    let (ticket, name) = relative_url.strip_prefix("/api/assets/")?.split_once('/')?;
    let url = resolve(base, relative_url).ok()?;
    (!ticket.is_empty()
        && ticket
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        && !name.is_empty()
        && !name.contains(['/', '\\'])
        && url.path() == relative_url
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

async fn read_html_source(client: &reqwest::Client, url: reqwest::Url) -> Option<Source> {
    use reqwest::header::{CONTENT_RANGE, CONTENT_TYPE, RANGE};
    let mut response = client
        .get(url)
        .header(RANGE, format!("bytes=0-{MAX_SOURCE_BYTES}"))
        .send()
        .await
        .ok()?;
    match response.status() {
        reqwest::StatusCode::OK => {}
        reqwest::StatusCode::PARTIAL_CONTENT
            if response
                .headers()
                .get(CONTENT_RANGE)?
                .as_bytes()
                .starts_with(b"bytes 0-") => {}
        _ => return None,
    }
    let mime = response.headers().get(CONTENT_TYPE)?.to_str().ok()?;
    if !mime
        .split(';')
        .next()?
        .trim()
        .eq_ignore_ascii_case("text/html")
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        let remaining = MAX_SOURCE_BYTES - bytes.len();
        bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if chunk.len() > remaining {
            return Some(source(&bytes, true));
        }
    }
    Some(source(&bytes, false))
}

async fn read_html_artifact(client: &reqwest::Client, url: reqwest::Url) -> Option<Artifact> {
    use reqwest::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE};
    let response = client
        .get(url)
        .header(ACCEPT, "text/html")
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    if response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        .is_some_and(|length| length > MAX_ARTIFACT_BYTES)
    {
        return None;
    }
    let mime = response.headers().get(CONTENT_TYPE)?.to_str().ok()?;
    if !mime
        .split(';')
        .next()?
        .trim()
        .eq_ignore_ascii_case("text/html")
    {
        return None;
    }
    let mut bytes = Vec::new();
    let mut response = response;
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_ARTIFACT_BYTES.saturating_sub(bytes.len()) {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes)
        .ok()
        .map(|html| Artifact { html: html.into() })
}

fn source(bytes: &[u8], truncated: bool) -> Source {
    let text = String::from_utf8_lossy(bytes)
        .chars()
        .filter(|character| {
            matches!(character, '\n' | '\t')
                || (!character.is_control()
                    && !matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .collect();
    Source { text, truncated }
}

/// `resolveAssetUrl`: the relative URL against the HTTP base.
fn resolve(base: &str, relative_url: &str) -> Result<reqwest::Url, String> {
    let invalid = |_| "The asset URL is not valid".to_owned();
    let base = reqwest::Url::parse(base).map_err(invalid)?;
    let asset = base.join(relative_url).map_err(invalid)?;
    if asset.origin() != base.origin() {
        return Err("The asset URL belongs to another environment".to_owned());
    }
    Ok(asset)
}

async fn get(
    client: &reqwest::Client,
    url: Result<reqwest::Url, String>,
) -> Result<serde_json::Value, String> {
    let mut response = client
        .get(url?)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| "The asset could not be loaded".to_owned())?;
    let kind = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "The asset could not be loaded".to_owned())?
    {
        if chunk.len() > MAX_IMAGE_BYTES - bytes.len() {
            return Err("The asset is too large".to_owned());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(json!({ "type": kind, "data": STANDARD.encode(&bytes) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_urls_resolve_against_the_base() {
        let url = resolve("http://127.0.0.1:3773/", "/api/assets/x?token=1").unwrap();
        assert_eq!(url.as_str(), "http://127.0.0.1:3773/api/assets/x?token=1");
        assert!(resolve("not a url", "/x").is_err());
        assert!(resolve("http://127.0.0.1:3773/", "//other.invalid/api/assets/x").is_err());
    }

    #[test]
    fn html_source_only_resolves_a_relative_signed_asset() {
        let base = "https://linked.example.invalid/";
        assert!(resolve_html_source(base, "/api/assets/signed.id/page.html").is_some());
        for invalid in [
            "//other.invalid/api/assets/signed/page.html",
            "https://linked.example.invalid/api/assets/signed/page.html",
            "/api/assets/../session",
            "/api/assets/signed/%2e%2e",
            "/api/assets/signed/page.html?extra=1",
            "/api/assets/signed/sub/page.html",
            "/api/assets//page.html",
        ] {
            assert!(resolve_html_source(base, invalid).is_none(), "{invalid}");
        }
    }

    #[tokio::test]
    async fn html_source_bounds_the_response_and_requires_html() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for (status, content_type, extra, success) in [
            ("200 OK", "text/html; charset=utf-8", "", true),
            (
                "206 Partial Content",
                "text/html",
                "Content-Range: bytes 0-16384/22000\r\n",
                true,
            ),
            ("200 OK", "application/pdf", "", false),
            ("302 Found", "text/html", "Location: /unexpected\r\n", false),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let fetcher = Fetcher::new(&format!("http://{}", listener.local_addr().unwrap()));
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
                assert!(request.starts_with("get /api/assets/test/page.html http/1.1\r\n"));
                assert!(request.contains(&format!("\r\nrange: bytes=0-{MAX_SOURCE_BYTES}\r\n")));
                assert!(!request.contains("\r\nauthorization:"));
                assert!(!request.contains("\r\ncookie:"));
                let mut body = b"<script>noop()</script><img src='unloaded'>".to_vec();
                body.resize(MAX_SOURCE_BYTES + 1, b'a');
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\n{extra}Content-Length: {}\r\n\r\n",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
                let _ = socket.write_all(&body).await;
            });
            let source = fetcher.html_source("/api/assets/test/page.html").await;
            server.await.unwrap();
            if success {
                let source = source.unwrap();
                assert!(source.truncated);
                assert_eq!(source.text.len(), MAX_SOURCE_BYTES);
                assert!(
                    source
                        .text
                        .starts_with("<script>noop()</script><img src='unloaded'>")
                );
            } else {
                assert!(source.is_none());
            }
        }
    }

    #[tokio::test]
    async fn html_artifact_is_bounded_uncached_and_never_authenticated() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fetcher = Fetcher::new(&format!("http://{}", listener.local_addr().unwrap()));
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
            assert!(request.starts_with("get /api/assets/test/page.html http/1.1\r\n"));
            assert!(request.contains("\r\naccept: text/html\r\n"));
            assert!(!request.contains("\r\nrange:"));
            assert!(!request.contains("\r\nauthorization:"));
            assert!(!request.contains("\r\ncookie:"));
            let body = "<!doctype html><title>Artifact</title><script>window.ok = true</script>";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let artifact = fetcher
            .html_artifact("/api/assets/test/page.html")
            .await
            .unwrap();
        server.await.unwrap();
        assert!(artifact.html.contains("window.ok"));
    }

    #[tokio::test]
    async fn html_artifact_rejects_oversized_and_partial_responses() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for (status, extra) in [
            (
                "200 OK",
                format!("Content-Length: {}\r\n", MAX_ARTIFACT_BYTES + 1),
            ),
            (
                "206 Partial Content",
                "Content-Range: bytes 0-10/20\r\n".to_owned(),
            ),
            (
                "302 Found",
                "Location: /api/assets/test/page.html\r\n".to_owned(),
            ),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let fetcher = Fetcher::new(&format!("http://{}", listener.local_addr().unwrap()));
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                let response =
                    format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\n{extra}\r\n");
                socket.write_all(response.as_bytes()).await.unwrap();
            });
            assert!(
                fetcher
                    .html_artifact("/api/assets/test/page.html")
                    .await
                    .is_none()
            );
            server.await.unwrap();
        }
    }
}
