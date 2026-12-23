//! Speech that an environment makes, which it serves over HTTP instead of the socket.
use super::thread_calls::{Answer, Failure};
use crate::compose;
use serde_json::{Value, json};
use std::time::Duration;

/// Answers what the environment said, or the path of a downloaded sound when `save` is asked.
/// A refusal carries the environment's own reason as its message.
pub(super) async fn call(base: String, token: String, request: Value) -> Answer {
    let seconds = request["seconds"].as_u64().unwrap_or(20);
    let answer = tokio::time::timeout(Duration::from_secs(seconds), send(&base, &token, &request));
    answer
        .await
        .unwrap_or(None)
        .unwrap_or_else(|| Err(Failure::default()))
}

async fn send(base: &str, token: &str, request: &Value) -> Option<Answer> {
    let url = format!("{base}{}", request["path"].as_str()?);
    let client = crate::auth::http_client();
    let save = request["save"] == true;
    let call = if request["body"].is_null() {
        client.get(url)
    } else {
        client.post(url).json(&request["body"])
    };
    // The address of a sound already carries the only key it needs.
    let call = if save { call } else { call.bearer_auth(token) };
    let response = call.send().await.ok()?;
    if response.status().is_success() {
        if !save {
            return Some(Ok(response.json().await.ok()?));
        }
        let sound = response.bytes().await.ok()?;
        let name = format!("read-aloud-{}.mp3", compose::new_id().ok()?);
        let path = std::env::temp_dir().join(name);
        tokio::fs::write(&path, &sound).await.ok()?;
        return Some(Ok(json!(path.to_str()?)));
    }
    let refused: Value = response.json().await.unwrap_or_default();
    let tag = refused["_tag"].as_str();
    // What broke inside the environment has words for the user in its detail, never in its reason.
    let broke = tag == Some("EnvironmentInternalError");
    let message = refused[if broke { "detail" } else { "reason" }].as_str();
    Some(Err(Failure {
        tag: tag.map(str::to_owned),
        message: message.unwrap_or_default().trim().to_owned(),
        ..Failure::default()
    }))
}
