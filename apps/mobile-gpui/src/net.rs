//! Pairing, the RPC socket, and the two subscriptions the UI reads. Runs on a tokio runtime and
//! talks to the UI through `Command` and `Update` channels.

use crate::auth::{self, AuthError, Credential};
use crate::rpc::{Event, PING_FRAME, Session, SubscribeShell, SubscribeThread};
use crate::shell_model::{Shell, ThreadRow};
use crate::thread::{Entry, ThreadState};
use crate::wire::{SubscribeShellPayload, SubscribeThreadPayload};
use async_channel::{Receiver, Sender};
use futures_util::{SinkExt, StreamExt};
#[cfg(target_os = "ios")]
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

const PING_INTERVAL: Duration = Duration::from_secs(5);
const PING_TIMEOUT: Duration = Duration::from_secs(15);
#[cfg(target_os = "ios")]
const SESSION_SERVICE: &str = "dev.t3code.mobile-gpui.poc.session";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub base: String,
    pub token: Option<String>,
}

pub enum Command {
    Connect(Target),
    Open(String),
    Close,
}

pub enum Update {
    Connecting,
    Connected,
    Failed(String),
    Threads(Vec<ThreadRow>),
    Transcript(String, Vec<Entry>),
    ThreadFailed(String, String),
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

enum Ended {
    Retarget(Target),
    Stop(String),
    Closed,
}

struct Link {
    cmds: Receiver<Command>,
    updates: Sender<Update>,
    selected: Option<String>,
}

impl Link {
    async fn emit(&self, update: Update) {
        let _ = self.updates.send(update).await;
    }

    /// Waits out a backoff, still hearing the UI. A new target cuts the wait short.
    async fn pause(&mut self, delay: Duration) -> Option<Ended> {
        let timer = sleep(delay);
        tokio::pin!(timer);
        loop {
            tokio::select! {
                _ = &mut timer => return None,
                cmd = self.cmds.recv() => match cmd {
                    Err(_) => return Some(Ended::Closed),
                    Ok(Command::Connect(target)) => return Some(Ended::Retarget(target)),
                    Ok(Command::Open(id)) => self.selected = Some(id),
                    Ok(Command::Close) => self.selected = None,
                },
            }
        }
    }
}

pub async fn run(cmds: Receiver<Command>, updates: Sender<Update>) {
    let mut link = Link {
        cmds,
        updates,
        selected: None,
    };
    let mut target = loop {
        match link.cmds.recv().await {
            Ok(Command::Connect(target)) => break target,
            Ok(_) => {}
            Err(_) => return,
        }
    };
    loop {
        match session(&target, &mut link).await {
            Ended::Retarget(next) => target = next,
            Ended::Closed => return,
            Ended::Stop(message) => {
                link.emit(Update::Failed(message)).await;
                target = loop {
                    match link.cmds.recv().await {
                        Ok(Command::Connect(target)) => break target,
                        Ok(_) => {}
                        Err(_) => return,
                    }
                };
            }
        }
    }
}

fn backoff(attempt: u32) -> Duration {
    Duration::from_millis((500u64 << attempt.min(5)).min(10_000))
}

enum Obtain {
    Fatal(String),
    Transient(String),
}

async fn obtain(
    client: &reqwest::Client,
    target: &Target,
    pairing: &mut Option<String>,
) -> Result<String, Obtain> {
    let Some(token) = pairing.clone() else {
        return Err(Obtain::Fatal(
            "Not paired with this server. Enter a pairing token from `t3 pair`.".to_owned(),
        ));
    };
    let credential = Credential::Pairing(auth::pairing_token(&token));
    match auth::exchange_session(client, &target.base, &credential).await {
        Ok(session) => {
            *pairing = None;
            #[cfg(target_os = "ios")]
            if set_generic_password(SESSION_SERVICE, &target.base, session.token.as_bytes()).is_err() {
                eprintln!("[pairing] could not save the session to Keychain");
            }
            Ok(session.token)
        }
        Err(AuthError::Rejected(_)) => Err(Obtain::Fatal(
            "The pairing token was rejected. It works once and expires; mint a new one with `t3 pair`."
                .to_owned(),
        )),
        Err(error) => Err(Obtain::Transient(format!(
            "Cannot reach {}: {error}",
            target.base
        ))),
    }
}

fn socket_url(base: &str, ticket: &str) -> Result<reqwest::Url, String> {
    let ws = base
        .strip_prefix("https://")
        .map(|rest| format!("wss://{rest}"))
        .or_else(|| base.strip_prefix("http://").map(|rest| format!("ws://{rest}")))
        .ok_or_else(|| format!("unsupported server URL: {base}"))?;
    reqwest::Url::parse_with_params(
        &format!("{}/ws", ws.trim_end_matches('/')),
        [
            ("orchestrationProtocol", "2"),
            ("wsTicket", ticket),
            ("clientSurface", "mobile"),
            ("clientDeviceType", "mobile"),
            ("clientOs", "iOS"),
            ("clientAppVersion", env!("CARGO_PKG_VERSION")),
            ("connectionMethod", "direct"),
        ],
    )
    .map_err(|error| error.to_string())
}

enum ConnectError {
    Rejected,
    Failed(String),
}

async fn connect(
    client: &reqwest::Client,
    base: &str,
    bearer: &str,
) -> Result<Socket, ConnectError> {
    let ticket = auth::issue_ws_ticket(client, base, bearer)
        .await
        .map_err(|error| match error {
            AuthError::Rejected(_) => ConnectError::Rejected,
            other => ConnectError::Failed(other.to_string()),
        })?;
    let url = socket_url(base, &ticket).map_err(ConnectError::Failed)?;
    let config = WebSocketConfig::default()
        .max_frame_size(None)
        .max_message_size(None);
    let (socket, _) = tokio_tungstenite::connect_async_with_config(url.as_str(), Some(config), false)
        .await
        .map_err(|error| ConnectError::Failed(error.to_string()))?;
    Ok(socket)
}

async fn session(target: &Target, link: &mut Link) -> Ended {
    let client = auth::http_client();
    let mut pairing = target.token.clone();
    #[cfg(target_os = "ios")]
    let mut bearer = match get_generic_password(SESSION_SERVICE, &target.base) {
        Ok(bytes) => String::from_utf8(bytes).ok(),
        Err(error) if error.code() == -25300 => None, // errSecItemNotFound
        Err(_) if pairing.is_some() => None,
        Err(_) => return Ended::Stop("Could not read the saved session from Keychain.".into()),
    };
    #[cfg(not(target_os = "ios"))]
    let mut bearer: Option<String> = None;
    let mut attempt = 0u32;
    link.selected = None;
    loop {
        link.emit(Update::Connecting).await;
        let failure: String = 'attempt: {
            let token = match bearer.clone() {
                Some(token) => token,
                None => match obtain(&client, target, &mut pairing).await {
                    Ok(token) => token,
                    Err(Obtain::Fatal(message)) => return Ended::Stop(message),
                    Err(Obtain::Transient(message)) => break 'attempt message,
                },
            };
            bearer = Some(token.clone());
            match connect(&client, &target.base, &token).await {
                Ok(socket) => {
                    attempt = 0;
                    link.emit(Update::Connected).await;
                    match serve(socket, link).await {
                        Ended::Stop(message) => break 'attempt message,
                        other => return other,
                    }
                }
                Err(ConnectError::Rejected) => {
                    bearer = None;
                    #[cfg(target_os = "ios")]
                    if delete_generic_password(SESSION_SERVICE, &target.base).is_err() {
                        eprintln!("[pairing] could not delete the rejected session from Keychain");
                    }
                    if pairing.is_none() {
                        return Ended::Stop(
                            "The saved session was rejected (revoked or expired). Enter a new pairing token."
                                .to_owned(),
                        );
                    }
                    break 'attempt "The saved session was rejected.".to_owned();
                }
                Err(ConnectError::Failed(message)) => {
                    break 'attempt format!("Cannot connect to {}: {message}", target.base);
                }
            }
        };
        link.emit(Update::Failed(format!("{failure} Retrying."))).await;
        if let Some(ended) = link.pause(backoff(attempt)).await {
            return ended;
        }
        attempt += 1;
    }
}

struct OpenThread {
    id: String,
    request_id: String,
    state: ThreadState,
}

/// Returns `Ended::Stop(reason)` when the socket drops, so the caller reconnects.
async fn serve(socket: Socket, link: &mut Link) -> Ended {
    let (mut sink, mut stream) = socket.split();
    let mut rpc = Session::new();
    let mut shell = Shell::default();
    let shell_request = match rpc.request::<SubscribeShell>(&SubscribeShellPayload::default()) {
        Ok((id, frame)) => {
            if let Err(error) = sink.send(Message::text(frame)).await {
                return Ended::Stop(error.to_string());
            }
            id
        }
        Err(error) => return Ended::Stop(error),
    };
    let mut open: Option<OpenThread> = None;
    let mut want = link.selected.clone();
    let mut ping = interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut deadline = Instant::now() + PING_TIMEOUT;
    loop {
        if open.as_ref().map(|o| &o.id) != want.as_ref() {
            if let Some(previous) = open.take() {
                let frame = rpc.interrupt(&previous.request_id);
                if let Err(error) = sink.send(Message::text(frame)).await {
                    return Ended::Stop(error.to_string());
                }
            }
            if let Some(id) = want.clone() {
                let payload = SubscribeThreadPayload {
                    accept_bounded_snapshot: None,
                    accept_compact_ids: None,
                    accept_compact_item_bodies: None,
                    accept_compact_turn_items: None,
                    accept_deduped_bodies: None,
                    accept_deferred_turns: None,
                    accept_deferred_work: None,
                    accept_pruned_off_window_messages: None,
                    accept_text_deltas: None,
                    after_sequence: None,
                    request_completion_marker: None,
                    thread_id: id.clone(),
                };
                match rpc.request::<SubscribeThread>(&payload) {
                    Ok((request_id, frame)) => {
                        if let Err(error) = sink.send(Message::text(frame)).await {
                            return Ended::Stop(error.to_string());
                        }
                        open = Some(OpenThread {
                            id,
                            request_id,
                            state: ThreadState::default(),
                        });
                    }
                    Err(error) => return Ended::Stop(error),
                }
            }
        }
        tokio::select! {
            _ = ping.tick() => {
                if let Err(error) = sink.send(Message::text(PING_FRAME)).await {
                    return Ended::Stop(error.to_string());
                }
            }
            _ = sleep_until(deadline) => {
                return Ended::Stop(format!("Server stopped responding for {}s.", PING_TIMEOUT.as_secs()));
            }
            cmd = link.cmds.recv() => match cmd {
                Err(_) => return Ended::Closed,
                Ok(Command::Connect(target)) => return Ended::Retarget(target),
                Ok(Command::Open(id)) => {
                    link.selected = Some(id);
                    want = link.selected.clone();
                }
                Ok(Command::Close) => {
                    link.selected = None;
                    want = None;
                }
            },
            frame = stream.next() => match frame {
                None => return Ended::Stop("Connection closed.".to_owned()),
                Some(Err(error)) => return Ended::Stop(error.to_string()),
                Some(Ok(Message::Close(_))) => return Ended::Stop("Connection closed.".to_owned()),
                Some(Ok(Message::Text(text))) => {
                    deadline = Instant::now() + PING_TIMEOUT;
                    let reaction = rpc.react(text.as_str());
                    for reply in reaction.send {
                        if let Err(error) = sink.send(Message::text(reply)).await {
                            return Ended::Stop(error.to_string());
                        }
                    }
                    for event in reaction.events {
                        match event {
                            Event::Item { request_id, value } if request_id == shell_request => {
                                if shell.apply(&value) {
                                    link.emit(Update::Threads(shell.rows())).await;
                                }
                            }
                            Event::Item { request_id, value } => {
                                if let Some(thread) = open.as_mut().filter(|t| t.request_id == request_id)
                                    && thread.state.apply(&value)
                                {
                                    link.emit(Update::Transcript(thread.id.clone(), thread.state.entries())).await;
                                }
                            }
                            Event::Failed { request_id, message, .. } if request_id == shell_request => {
                                return Ended::Stop(message);
                            }
                            Event::Failed { request_id, message, .. } => {
                                if let Some(thread) = open.as_ref().filter(|t| t.request_id == request_id) {
                                    link.emit(Update::ThreadFailed(thread.id.clone(), message)).await;
                                }
                            }
                            Event::Defect(message) => return Ended::Stop(message),
                            Event::Pong | Event::Done { .. } | Event::Ignored => {}
                        }
                    }
                }
                Some(Ok(_)) => deadline = Instant::now() + PING_TIMEOUT,
            },
        }
    }
}
