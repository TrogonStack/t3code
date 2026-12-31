use super::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::{path::PathBuf, process::Stdio};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, ChildStdout, Command},
    time::timeout,
};

const SIGNAL_LIMIT: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);

fn receiver() -> Result<PathBuf, End> {
    let executable = std::env::current_exe().map_err(|_| End::Unavailable)?;
    let directory = executable.parent().ok_or(End::Unavailable)?;
    if directory.ends_with("Contents/MacOS") {
        return Ok(directory.join("t3-device-webrtc"));
    }
    #[cfg(debug_assertions)]
    return Ok(PathBuf::from(env!("OUT_DIR")).join("t3-device-webrtc"));
    #[cfg(not(debug_assertions))]
    Err(End::Unavailable)
}

async fn response(response: reqwest::Response) -> Result<Value, End> {
    match response.status().as_u16() {
        200..=299 => {}
        401 | 403 => return Err(End::Unauthorized),
        409 | 500..=599 => return Err(End::Disconnected),
        _ => return Err(End::Unavailable),
    }
    bounded_json(response).await
}

pub(super) async fn bounded_json(mut response: reqwest::Response) -> Result<Value, End> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| End::Disconnected)? {
        if data.len() + chunk.len() > SIGNAL_LIMIT {
            return Err(End::Unavailable);
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| End::Unavailable)
}

async fn settings(hub: Hub<'_>) -> Result<Value, End> {
    let api = hub
        .request(Method::GET, &["api"], &[("device", hub.device)])
        .await?
        .send()
        .await
        .map_err(|_| End::Disconnected)?;
    let api = response(api).await?;
    let config = if api["streamSettings"].is_null() {
        &api["stream"]
    } else {
        &api["streamSettings"]
    };
    Ok(config.clone())
}

async fn signal(hub: Hub<'_>, action: &str, body: Value) -> Result<reqwest::Response, End> {
    let request = if hub.vendor == "serve-sim" {
        hub.request(Method::POST, &["helper", hub.device, "webrtc", action], &[])
            .await?
    } else {
        hub.request(Method::POST, &["webrtc", action], &[("device", hub.device)])
            .await?
    };
    request
        .json(&body)
        .send()
        .await
        .map_err(|_| End::Disconnected)
}

struct Capture<'a> {
    hub: Hub<'a>,
    id: String,
}

impl<'a> Capture<'a> {
    fn new(hub: Hub<'a>) -> Result<Self, End> {
        // serve-sim accepts v4 UUIDs only.
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| End::Unavailable)?;
        bytes[6] = (bytes[6] & 15) | 64;
        bytes[8] = (bytes[8] & 63) | 128;
        let hex = hex::encode(bytes);
        let id = [
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..],
        ]
        .join("-");
        Ok(Self { hub, id })
    }
}

impl Drop for Capture<'_> {
    fn drop(&mut self) {
        // Dropping the view can interrupt even the initial offer. Keep the owning
        // connection only until the bounded best-effort release has finished.
        let Hub {
            base,
            auth,
            host,
            device,
            vendor,
        } = self.hub;
        let (base, auth, host, device) = (
            base.to_owned(),
            auth.clone(),
            host.to_owned(),
            device.to_owned(),
        );
        let body = json!({ "sessionId": self.id });
        tokio::spawn(async move {
            let hub = Hub {
                base: &base,
                auth: &auth,
                host: &host,
                device: &device,
                vendor,
            };
            let _ = timeout(WRITE_TIMEOUT, signal(hub, "close", body)).await;
        });
    }
}

async fn send(input: &mut ChildStdin, object: Value) -> Result<(), End> {
    let bytes = serde_json::to_vec(&object).map_err(|_| End::Unavailable)?;
    if bytes.len() > SIGNAL_LIMIT {
        return Err(End::Unavailable);
    }
    timeout(WRITE_TIMEOUT, async {
        input.write_u32(bytes.len() as u32).await?;
        input.write_all(&bytes).await
    })
    .await
    .map_err(|_| End::Disconnected)?
    .map_err(|_| End::Unavailable)
}

async fn receive(output: &mut ChildStdout, limit: usize) -> Result<Vec<u8>, End> {
    timeout(TIMEOUT, async {
        let len = output.read_u32().await.map_err(|_| End::Unavailable)? as usize;
        if !(1..=limit).contains(&len) {
            return Err(End::Unavailable);
        }
        let mut bytes = vec![0; len];
        output
            .read_exact(&mut bytes)
            .await
            .map_err(|_| End::Disconnected)?;
        Ok(bytes)
    })
    .await
    .map_err(|_| End::Disconnected)?
}

async fn stream(hub: Hub<'_>, feed: &Feed, config: &Value) -> Result<(), End> {
    let mut child = Command::new(receiver()?)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| End::Unavailable)?;
    let mut input = child.stdin.take().ok_or(End::Unavailable)?;
    let mut output = child.stdout.take().ok_or(End::Unavailable)?;
    send(&mut input, json!({"iceServers":config["iceServers"],"iceTransportPolicy":config["iceTransportPolicy"]})).await?;
    let sdp = String::from_utf8(receive(&mut output, SIGNAL_LIMIT).await?)
        .map_err(|_| End::Unavailable)?;
    let capture = Capture::new(hub)?;
    let offer = json!({"type":"offer","sdp":sdp,"codec":"h264","sessionId":capture.id});
    let answer = timeout(TIMEOUT, async {
        response(signal(hub, "offer", offer).await?).await
    })
    .await
    .map_err(|_| End::Disconnected)??;
    if answer["type"] != "answer" || !answer["sdp"].is_string() {
        return Err(End::Unavailable);
    }
    send(&mut input, json!({"type":"answer","sdp":answer["sdp"]})).await?;
    loop {
        let bytes = receive(&mut output, SOCKET_LIMIT).await?;
        let frame = tokio::task::spawn_blocking(move || decode(&bytes))
            .await
            .ok()
            .flatten()
            .ok_or(End::Unavailable)?;
        feed.publish(View::Frame(frame));
    }
}

pub(super) async fn play(hub: Hub<'_>, feed: &Feed, locked: bool) -> Result<(), End> {
    let config = match timeout(WRITE_TIMEOUT, settings(hub)).await {
        Ok(Ok(config)) if locked || config["transport"] == "webrtc" => config,
        Ok(Err(End::Unauthorized)) => return Err(End::Unauthorized),
        _ if locked => Value::Null,
        _ => return Err(End::Unavailable),
    };
    feed.publish(View::Waiting);
    for delay in [500, 1000] {
        match stream(hub, feed, &config).await {
            Err(End::Disconnected) => tokio::time::sleep(Duration::from_millis(delay)).await,
            result => return result,
        }
    }
    stream(hub, feed, &config).await
}
