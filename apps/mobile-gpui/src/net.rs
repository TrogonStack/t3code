//! Pairing, the RPC socket, and the subscriptions the UI reads. Runs on a tokio runtime and
//! talks to the UI through `Command` and `Update` channels.

use crate::auth::{self, AuthError, Credential};
use crate::rpc::{Event, PING_FRAME, Session, SubscribeShell, SubscribeThread};
use crate::shell_model::{Project, Shell, ThreadRow};
use crate::thread::{Entry, ThreadState};
use crate::wire::{SubscribeShellPayload, SubscribeThreadPayload};
use crate::{compose, provider_limits, rpc, search, usage_data};
use async_channel::{Receiver, Sender};
use futures_util::{SinkExt, StreamExt};
#[cfg(target_os = "ios")]
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

const PING_INTERVAL: Duration = Duration::from_secs(5);
#[cfg(test)]
mod tests;
const PING_TIMEOUT: Duration = Duration::from_secs(15);
const USAGE_TIMEOUT: Duration = Duration::from_secs(60);
const LIMITS_REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);
#[cfg(target_os = "ios")]
const SESSION_SERVICE: &str = "dev.t3code.mobile-gpui.poc.session";

/// Older builds saved sessions but no server list. Request only account names from our service.
#[cfg(all(target_os = "ios", not(test)))]
pub fn saved_addresses() -> Vec<String> {
    use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
    ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(SESSION_SERVICE)
        .load_attributes(true)
        .load_data(false)
        .limit(Limit::All)
        .search()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| item.simplify_dict()?.remove("acct"))
        .collect()
}

pub struct Target {
    pub base: String,
    pub token: Option<String>,
}

pub type Owner = u64;

pub enum Destination {
    New {
        project: String,
        model: compose::Model,
    },
    Thread(String),
    Queue(String),
}

#[derive(Clone, Copy, Default)]
pub struct Access {
    pub epoch: u64,
    pub read: bool,
    pub operate: bool,
    pub diagnostics: bool,
    pub settings_write: bool,
    pub providers_manage: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ResetCreditInput {
    Instance {
        instance_id: String,
        credit_id: Option<String>,
    },
    Source {
        source_id: String,
        account_id: String,
        credit_id: String,
    },
}

impl ResetCreditInput {
    fn payload(self) -> Option<Value> {
        match self {
            Self::Instance {
                instance_id,
                credit_id,
            } if !instance_id.trim().is_empty() => {
                let mut payload = json!({"instanceId": instance_id});
                if let Some(id) = credit_id {
                    if id.trim().is_empty() {
                        return None;
                    }
                    payload["creditId"] = Value::String(id);
                }
                Some(payload)
            }
            Self::Source {
                source_id,
                account_id,
                credit_id,
            } if [&source_id, &account_id, &credit_id]
                .iter()
                .all(|id| !id.trim().is_empty()) =>
            {
                Some(json!({"sourceId":source_id, "accountId":account_id, "creditId":credit_id}))
            }
            _ => None,
        }
    }
}

pub struct Visit {
    pub epoch: u64,
    pub id: String,
    pub at: i64,
    pub previous: Option<i64>,
    pub opened: bool,
}

pub enum Command {
    Visit(Visit),
    Favicon(favicons::Request),
    Scheduled(crate::scheduled::Request),
    RefreshEnvironment {
        epoch: u64,
    },
    ThreadSetting {
        epoch: u64,
        change: crate::thread_controls::Change,
    },
    Connect(Target),
    Disconnect,
    Search {
        generation: u64,
        query: String,
        project: Option<String>,
    },
    Usage {
        generation: u64,
        epoch: u64,
        span: Option<usage_data::Window>,
        await_refresh: bool,
    },
    Limits {
        generation: u64,
        epoch: u64,
        fresh: bool,
    },
    ResetCredit {
        epoch: u64,
        request: u64,
        input: ResetCreditInput,
    },
    Send {
        epoch: u64,
        destination: Destination,
        text: String,
    },
    Open(String),
    Close,
}

pub enum Update {
    Visited(Visit),
    Favicon(favicons::Reply),
    PairingRequired(String),
    #[cfg(any(target_os = "ios", test))]
    SessionNotSaved,
    Connecting,
    Connected(Access),
    Models(
        Vec<compose::Model>,
        Option<Box<crate::environment_settings::Info>>,
    ),
    Scheduled(crate::scheduled::Reply),
    SettingSaved(bool),
    Matches(u64, Result<search::Results, String>),
    Usage(u64, Result<Box<UsageReport>, String>),
    Limits(u64, Result<provider_limits::Change, String>),
    ResetCredit {
        request: u64,
        result: Result<String, String>,
    },
    Sent(Result<Option<String>, String>),
    Failed(String),
    Threads(Vec<Project>, Vec<ThreadRow>),
    Transcript(String, Vec<Entry>),
    ThreadFailed(String, String),
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

enum Ended {
    Stop(String),
    PairingRequired(String),
    Closed,
}

struct Link {
    owner: Owner,
    cmds: Receiver<Command>,
    updates: Sender<(Owner, Update)>,
    selected: Option<String>,
}

impl Link {
    async fn emit(&self, update: Update) {
        let _ = self.updates.send((self.owner, update)).await;
    }

    /// Never replay a write on a replacement connection.
    async fn pause(&mut self, delay: Duration) -> Option<Ended> {
        let timer = sleep(delay);
        tokio::pin!(timer);
        loop {
            tokio::select! {
                _ = &mut timer => return None,
                cmd = self.cmds.recv() => match cmd {
                    Err(_) => return Some(Ended::Closed),
                    Ok(Command::Connect(_) | Command::Disconnect) => return Some(Ended::Closed),
                    Ok(Command::Send {..}) => self.emit(Update::Sent(Err("Connection lost. Check the thread before retrying.".into()))).await,
                    Ok(Command::Visit(_) | Command::Favicon(_) | Command::Scheduled(_) | Command::RefreshEnvironment {..} | Command::Search {..} | Command::Usage {..} | Command::Limits {..}) => {}
                    Ok(Command::ThreadSetting{..}) => self.emit(Update::SettingSaved(false)).await,
                    Ok(Command::ResetCredit { request, .. }) => self.emit(Update::ResetCredit {
                        request, result: Err("Connection lost. Check limits before trying again.".into())
                    }).await,
                    Ok(Command::Open(id)) => self.selected = Some(id),
                    Ok(Command::Close) => self.selected = None,
                },
            }
        }
    }
}

pub async fn run(cmds: Receiver<(Owner, Command)>, updates: Sender<(Owner, Update)>) {
    let mut links: HashMap<Owner, (Sender<Command>, tokio::task::JoinHandle<()>)> = HashMap::new();
    while let Ok((owner, command)) = cmds.recv().await {
        match command {
            Command::Connect(target) => {
                let (tx, cmds) = async_channel::unbounded();
                let mut link = Link {
                    owner,
                    cmds,
                    updates: updates.clone(),
                    selected: None,
                };
                let handle = tokio::spawn(async move {
                    match session(&target, &mut link).await {
                        Ended::Stop(message) => link.emit(Update::Failed(message)).await,
                        Ended::PairingRequired(message) => {
                            link.emit(Update::PairingRequired(message)).await
                        }
                        Ended::Closed => {}
                    }
                });
                if let Some((_, old)) = links.insert(owner, (tx, handle)) {
                    old.abort();
                }
            }
            Command::Disconnect => {
                if let Some((_, handle)) = links.remove(&owner) {
                    handle.abort();
                }
            }
            other => {
                if let Some((tx, _)) = links.get(&owner) {
                    let _ = tx.try_send(other);
                }
            }
        }
    }
    for (_, handle) in links.into_values() {
        handle.abort();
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
    _link: &Link,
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
                _link.emit(Update::SessionNotSaved).await;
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
        .or_else(|| {
            base.strip_prefix("http://")
                .map(|rest| format!("ws://{rest}"))
        })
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
    let ticket =
        auth::issue_ws_ticket(client, base, bearer)
            .await
            .map_err(|error| match error {
                AuthError::Rejected(_) => ConnectError::Rejected,
                other => ConnectError::Failed(other.to_string()),
            })?;
    let url = socket_url(base, &ticket).map_err(ConnectError::Failed)?;
    let config = WebSocketConfig::default()
        .max_frame_size(None)
        .max_message_size(None);
    let (socket, _) =
        tokio_tungstenite::connect_async_with_config(url.as_str(), Some(config), false)
            .await
            .map_err(|error| ConnectError::Failed(error.to_string()))?;
    Ok(socket)
}

async fn session(target: &Target, link: &mut Link) -> Ended {
    let client = auth::http_client();
    let mut pairing = target.token.clone();
    #[cfg(target_os = "ios")]
    let mut bearer = loop {
        match get_generic_password(SESSION_SERVICE, &target.base) {
            Ok(bytes) => break String::from_utf8(bytes).ok(),
            Err(error) if error.code() == -25300 => break None, // errSecItemNotFound
            Err(error) if matches!(error.code(), -25308 | -25291) => {
                link.emit(Update::Failed(
                    "Waiting for iPhone Keychain. Unlock your phone to retry.".into(),
                ))
                .await;
                if let Some(ended) = link.pause(Duration::from_secs(5)).await {
                    return ended;
                }
            }
            Err(_) if pairing.is_some() => break None,
            Err(_) => return Ended::Stop("Could not read the saved session from Keychain.".into()),
        }
    };
    #[cfg(not(target_os = "ios"))]
    let mut bearer: Option<String> = None;
    let mut attempt = 0u32;
    let mut epoch = 0;
    link.selected = None;
    loop {
        link.emit(Update::Connecting).await;
        let failure: String = 'attempt: {
            let token = match bearer.clone() {
                Some(token) => token,
                None => match obtain(&client, target, &mut pairing, link).await {
                    Ok(token) => token,
                    Err(Obtain::Fatal(message)) => return Ended::PairingRequired(message),
                    Err(Obtain::Transient(message)) => break 'attempt message,
                },
            };
            bearer = Some(token.clone());
            match connect(&client, &target.base, &token).await {
                Ok(socket) => {
                    attempt = 0;
                    epoch += 1;
                    let access = permissions(&client, &target.base, &token, epoch).await;
                    link.emit(Update::Connected(access)).await;
                    match serve(socket, link, access, &target.base).await {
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
                        return Ended::PairingRequired(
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
        link.emit(Update::Failed(format!("{failure} Retrying.")))
            .await;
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

fn may_manage_providers(session: &Value) -> bool {
    // sessionGrantsScope falls back to operate only on pre-split servers.
    compose::granted(session, "providers:manage")
        || (session.get("permissions").is_none()
            && session["auth"].get("serverUpdateScope").is_none()
            && compose::may_operate(session))
}

async fn permissions(client: &reqwest::Client, base: &str, token: &str, epoch: u64) -> Access {
    let response = tokio::time::timeout(Duration::from_secs(6), async {
        client
            .get(format!("{base}/api/auth/session"))
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await
    })
    .await;
    let session = response.ok().and_then(Result::ok).unwrap_or_default();
    Access {
        epoch,
        read: compose::may_read(&session),
        operate: compose::may_operate(&session),
        diagnostics: compose::may_read_diagnostics(&session),
        settings_write: compose::granted(&session, "settings:write"),
        providers_manage: may_manage_providers(&session),
    }
}

struct Write {
    request_id: String,
    launched: Option<String>,
    deadline: Instant,
}

impl Write {
    fn finish(self, value: &Value) -> Update {
        let confirmed = match &self.launched {
            Some(id) => value["threadId"] == *id,
            None => value["sequence"].is_u64(),
        };
        Update::Sent(if confirmed {
            Ok(self.launched)
        } else {
            Err("No confirmation. Check the thread before retrying.".into())
        })
    }
}

pub(crate) mod favicons;
mod usage_report;
pub use usage_report::UsageReport;

enum UsageQuery {
    Summary(u64),
    Limits(u64),
}

impl UsageQuery {
    fn finish(self, result: Result<&Value, &'static str>) -> Update {
        match self {
            Self::Summary(generation) => Update::Usage(
                generation,
                result.map_err(str::to_owned).and_then(UsageReport::decode),
            ),
            // A limits-only refresh acknowledges with an empty provider list.
            // Only the config stream owns the contents of the cards.
            Self::Limits(generation) => Update::Limits(
                generation,
                result
                    .map(|_| provider_limits::Change::Refreshed)
                    .map_err(str::to_owned),
            ),
        }
    }
}

struct UsageCall {
    request_id: String,
    query: UsageQuery,
    deadline: Instant,
}

struct LimitsStream {
    request_id: String,
    generation: u64,
    snapshot_deadline: Option<Instant>,
}

struct ResetCall {
    request_id: String,
    request: u64,
    deadline: Instant,
}

fn reset_status(value: &Value) -> Result<String, String> {
    let outcome = match value["outcome"].as_str() {
        Some("reset") => "Reset applied. Your windows have cleared.",
        Some("nothingToReset") => "Nothing to reset right now.",
        Some("noCredit") => "No reset credit left.",
        Some("alreadyRedeemed") => "That credit was already redeemed.",
        _ => return Err("No confirmation. Check limits before trying again.".into()),
    };
    Ok(value["warning"]
        .as_str()
        .filter(|w| !w.trim().is_empty())
        .unwrap_or(outcome)
        .to_owned())
}

#[derive(Default)]
struct Calls {
    visits: HashMap<String, (Visit, Instant)>,
    models: Vec<compose::Model>,
    project_search: bool,
    config: Option<(String, Instant)>,
    setting: Option<(String, Instant)>,
    thread_controls: crate::thread_controls::Values,
    usage_filter: Option<Value>,
    search: Option<(String, u64)>,
    usage: Option<UsageCall>,
    limits: Option<LimitsStream>,
    reset: Option<ResetCall>,
    next_limits_refresh: Option<Instant>,
    write: Option<Write>,
}

impl Calls {
    fn reset_credit(
        &mut self,
        rpc: &mut Session,
        access: Access,
        epoch: u64,
        request: u64,
        input: ResetCreditInput,
    ) -> Result<String, &'static str> {
        if epoch != access.epoch || !access.providers_manage {
            return Err("This connection cannot manage provider accounts.");
        }
        if self.reset.is_some() {
            return Err("A reset is already in progress.");
        }
        let payload = input.payload().ok_or("Invalid reset credit.")?;
        let (request_id, frame) = rpc
            .request::<rpc::ProviderConsumeResetCredit>(&payload)
            .map_err(|_| "Could not request a reset.")?;
        self.reset = Some(ResetCall {
            request_id,
            request,
            deadline: Instant::now() + USAGE_TIMEOUT,
        });
        Ok(frame)
    }

    fn limits_item(&mut self, owner: Owner, id: &str, value: &Value) -> Option<Update> {
        let stream = self.limits.as_mut().filter(|s| s.request_id == id)?;
        let change = provider_limits::decode_change(owner, value)?;
        if matches!(change, provider_limits::Change::Providers(_)) {
            stream.snapshot_deadline = None;
        }
        Some(Update::Limits(stream.generation, Ok(change)))
    }

    fn expire_usage(&mut self, now: Instant) -> Option<(String, Update)> {
        if let Some(reset) = self.reset.take_if(|call| now >= call.deadline) {
            return Some((
                reset.request_id,
                Update::ResetCredit {
                    request: reset.request,
                    result: Err("Reset timed out. Check limits before trying again.".into()),
                },
            ));
        }
        if let Some(stream) = self
            .limits
            .take_if(|s| s.snapshot_deadline.is_some_and(|until| now >= until))
        {
            return Some((
                stream.request_id,
                Update::Limits(
                    stream.generation,
                    Err("Usage timed out. Try refreshing.".into()),
                ),
            ));
        }
        let call = self.usage.take_if(|call| now >= call.deadline)?;
        Some((
            call.request_id,
            call.query.finish(Err("Usage timed out. Try refreshing.")),
        ))
    }

    fn send(
        &mut self,
        session: &mut Session,
        shell: &Shell,
        access: Access,
        selected: Option<&str>,
        destination: Destination,
        text: &str,
    ) -> Result<String, String> {
        if !access.operate || !access.read || self.write.is_some() {
            return Err("Cannot send on this connection.".into());
        }
        let queue = matches!(&destination, Destination::Queue(_));
        let ((request_id, frame), launched) = match destination {
            Destination::New { project, model } => {
                if !shell.has_project(&project) || !self.models.contains(&model) {
                    return Err("Choose an available project and model.".into());
                }
                let plan = compose::launch(&project, &model, text)?;
                (
                    session.request::<rpc::OrchestrationLaunchThread>(&plan.payload)?,
                    Some(plan.thread_id),
                )
            }
            Destination::Thread(id) | Destination::Queue(id) => {
                let running = shell
                    .message_running(&id)
                    .filter(|_| selected == Some(id.as_str()))
                    .ok_or("This thread is no longer available for messages.")?;
                let mut plan = compose::dispatch(&id, running, text)?;
                if queue && running {
                    plan.payload
                        .as_object_mut()
                        .unwrap()
                        .remove("deliveryIntent");
                    plan.payload["dispatchMode"] = json!({"type":"queue_after_active"});
                }
                (
                    session.request::<rpc::OrchestrationDispatchCommand>(&plan.payload)?,
                    None,
                )
            }
        };
        self.write = Some(Write {
            request_id,
            launched,
            deadline: Instant::now() + Duration::from_secs(30),
        });
        Ok(frame)
    }

    fn complete(&mut self, id: &str, result: Result<&Value, &str>) -> Option<Update> {
        if let Some(reset) = self.reset.take_if(|call| call.request_id == id) {
            return Some(Update::ResetCredit {
                request: reset.request,
                result: result
                    .map_err(|_| "Could not use the reset credit.".to_owned())
                    .and_then(reset_status),
            });
        }
        if let Some((visit, _)) = self.visits.remove(id) {
            return result.ok().map(|_| Update::Visited(visit));
        }
        if let Some(stream) = self.limits.take_if(|s| s.request_id == id) {
            return Some(Update::Limits(
                stream.generation,
                Err("Provider limits disconnected. Try refreshing.".into()),
            ));
        }
        if let Some(call) = self.usage.take_if(|call| call.request_id == id) {
            if matches!(call.query, UsageQuery::Limits(_)) && result.is_ok() {
                self.next_limits_refresh = Some(Instant::now() + LIMITS_REFRESH_INTERVAL);
            }
            return Some(
                call.query
                    .finish(result.map_err(|_| "This server could not report usage.")),
            );
        }
        if self
            .setting
            .as_ref()
            .is_some_and(|(request, _)| request == id)
        {
            self.setting = None;
            return Some(Update::SettingSaved(result.is_ok()));
        }
        if self
            .config
            .as_ref()
            .is_some_and(|(request, _)| request == id)
        {
            self.config = None;
            self.usage_filter = result
                .ok()
                .and_then(|v| v["settings"]["usageModelFilter"].as_object())
                .cloned()
                .map(Value::Object);
            self.project_search = result.is_ok_and(|v| v["shellOlderSettled"] == true);
            self.models = result.map(compose::models).unwrap_or_default();
            let info = result
                .ok()
                .map(|v| Box::new(crate::environment_settings::Info::decode(v)));
            self.thread_controls = info
                .as_ref()
                .map(|info| info.threads.clone())
                .unwrap_or_default();
            return Some(Update::Models(self.models.clone(), info));
        }
        if self
            .search
            .as_ref()
            .is_some_and(|(request, _)| request == id)
        {
            let (_, generation) = self.search.take()?;
            return Some(Update::Matches(
                generation,
                result
                    .map_err(str::to_owned)
                    .and_then(search::Results::decode),
            ));
        }
        if self
            .write
            .as_ref()
            .is_some_and(|write| write.request_id == id)
        {
            let write = self.write.take()?;
            return Some(match result {
                Ok(value) => write.finish(value),
                Err(message) => Update::Sent(Err(message.to_owned())),
            });
        }
        None
    }
}

/// Returns `Ended::Stop(reason)` when the socket drops, so the caller reconnects.
async fn serve<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    socket: tokio_tungstenite::WebSocketStream<S>,
    link: &mut Link,
    access: Access,
    base: &str,
) -> Ended {
    let (mut sink, mut stream) = socket.split();
    let mut rpc = Session::new();
    let mut shell = Shell::default();
    let mut shell_request = None;
    let mut open: Option<OpenThread> = None;
    let mut calls = Calls::default();
    let mut tasks = crate::scheduled::Calls::default();
    let mut icons = favicons::Calls::new(base);
    if access.read {
        let (id, frame) = match rpc.request::<SubscribeShell>(&SubscribeShellPayload::default()) {
            Ok(request) => request,
            Err(error) => return Ended::Stop(error),
        };
        if let Err(error) = sink.send(Message::text(frame)).await {
            return Ended::Stop(error.to_string());
        }
        shell_request = Some(id);
    } else {
        link.selected = None;
    }
    if access.read
        && let Ok((id, frame)) = rpc.request::<rpc::ServerGetConfig>(&json!({}))
    {
        if let Err(error) = sink.send(Message::text(frame)).await {
            return Ended::Stop(error.to_string());
        }
        calls.config = Some((id, Instant::now() + Duration::from_secs(20)));
    }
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
            reply = icons.next() => link.emit(Update::Favicon(reply)).await,
            _ = ping.tick() => {
                for (id, _) in calls.visits.extract_if(|_, (_, until)| Instant::now() >= *until) {
                    if let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await {
                        return Ended::Stop(error.to_string());
                    }
                }
                for (id, reply) in icons.expire(Instant::now()) {
                    link.emit(Update::Favicon(reply)).await;
                    if let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await {
                        return Ended::Stop(error.to_string());
                    }
                }
                while let Some((id, update)) = calls.expire_usage(Instant::now()) {
                    link.emit(update).await;
                    if let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await {
                        return Ended::Stop(error.to_string());
                    }
                }
                if let Some((id,_))=calls.config.as_ref().filter(|(_,until)|Instant::now()>=*until).cloned() {
                    if let Some(update) = calls.complete(&id, Err("Server settings timed out.")) {
                        link.emit(update).await;
                    }
                    if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                }
                if let Some((id,_))=calls.setting.take_if(|(_,until)|Instant::now()>=*until) {
                    link.emit(Update::SettingSaved(false)).await;
                    if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                }
                if calls.write.as_ref().is_some_and(|write| Instant::now() >= write.deadline) {
                    return Ended::Stop("Message confirmation timed out.".into());
                }
                if let Err(error) = sink.send(Message::text(PING_FRAME)).await {
                    return Ended::Stop(error.to_string());
                }
            }
            _ = sleep_until(deadline) => {
                return Ended::Stop(format!("Server stopped responding for {}s.", PING_TIMEOUT.as_secs()));
            }
            cmd = link.cmds.recv() => match cmd {
                Err(_) => return Ended::Closed,
                Ok(Command::Connect(_) | Command::Disconnect) => return Ended::Closed,
                Ok(Command::Visit(visit)) => {
                    if !access.read || !access.operate || visit.epoch != access.epoch
                        || link.selected.as_ref() != Some(&visit.id) { continue; }
                    let Ok(command_id) = compose::new_id() else { continue };
                    let mut payload = json!({
                        "type": "thread.visit", "commandId": command_id, "threadId": visit.id,
                        "visitedAt": usage_data::iso_from_ms(visit.at),
                    });
                    if visit.opened { payload["opened"] = json!(true); }
                    let Ok((id, frame)) = rpc.request::<rpc::OrchestrationDispatchCommand>(&payload) else { continue };
                    calls.visits.insert(id, (visit, Instant::now() + Duration::from_secs(20)));
                    if let Err(error) = sink.send(Message::text(frame)).await {
                        return Ended::Stop(error.to_string());
                    }
                }
                Ok(Command::Favicon(request)) => {
                    if let Some(frame) = icons.request(&mut rpc, access, request)
                        && let Err(error) = sink.send(Message::text(frame)).await
                    {
                        return Ended::Stop(error.to_string());
                    }
                }
                Ok(Command::Scheduled(request)) => {
                    let (frames, update) = tasks.send(&mut rpc, access, request);
                    if let Some(update)=update { link.emit(Update::Scheduled(update)).await; }
                    for frame in frames { if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());} }
                }
                Ok(Command::ThreadSetting{epoch,change})=>{
                    if epoch!=access.epoch || !access.read || !access.settings_write || calls.config.is_some() || calls.setting.is_some() || !calls.thread_controls.allows(&change){
                        link.emit(Update::SettingSaved(false)).await;
                        continue;
                    }
                    let Ok((id,frame))=rpc.request::<rpc::ServerUpdateSettings>(&change.payload()) else {
                        link.emit(Update::SettingSaved(false)).await;
                        continue;
                    };
                    calls.setting=Some((id, Instant::now()+Duration::from_secs(20)));
                    if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());}
                }
                Ok(Command::RefreshEnvironment{epoch})=>{
                    if epoch!=access.epoch || !access.read || calls.config.is_some() || calls.setting.is_some(){continue;}
                    if let Ok((id,frame))=rpc.request::<rpc::ServerGetConfig>(&json!({})){
                        calls.config=Some((id, Instant::now() + Duration::from_secs(20)));
                        if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());}
                    }
                }
                Ok(Command::Send {epoch,destination,text}) => {
                    if epoch != access.epoch { continue; }
                    match calls.send(&mut rpc, &shell, access, link.selected.as_deref(), destination, &text) {
                        Ok(frame) => if let Err(error) = sink.send(Message::text(frame)).await {
                            return Ended::Stop(error.to_string());
                        },
                        Err(error) => link.emit(Update::Sent(Err(error))).await,
                    }
                }
                Ok(Command::Search {generation, query, project}) => {
                    if let Some((id,_)) = calls.search.take()
                        && let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await {
                        return Ended::Stop(error.to_string());
                    }
                    if !access.read { continue; }
                    let Some(mut payload) = search::payload(&query) else { continue; };
                    if calls.project_search && let Some(id) = project { payload["projectIds"] = json!([id]); }
                    match rpc.request::<search::SearchThreads>(&payload) {
                        Ok((id, frame)) => {
                            calls.search = Some((id, generation));
                            if let Err(error) = sink.send(Message::text(frame)).await {
                                return Ended::Stop(error.to_string());
                            }
                        }
                        Err(error) => link.emit(Update::Matches(generation, Err(error))).await,
                    }
                }
                Ok(Command::ResetCredit { epoch, request, input }) => {
                    match calls.reset_credit(&mut rpc, access, epoch, request, input) {
                        Ok(frame) => if let Err(error) = sink.send(Message::text(frame)).await {
                            return Ended::Stop(error.to_string());
                        },
                        Err(message) => link.emit(Update::ResetCredit { request, result: Err(message.into()) }).await,
                    }
                }
                Ok(cmd @ (Command::Usage { epoch, generation, .. } | Command::Limits { epoch, generation, .. })) => {
                    if epoch != access.epoch { continue; }
                    if let Some(call) = calls.usage.take()
                        && let Err(error) = sink.send(Message::text(rpc.interrupt(&call.request_id))).await {
                        return Ended::Stop(error.to_string());
                    }
                    let (query, request) = if let Command::Usage { span, await_refresh, .. } = cmd {
                        if let Some(stream) = calls.limits.take()
                            && let Err(error) = sink.send(Message::text(rpc.interrupt(&stream.request_id))).await {
                            return Ended::Stop(error.to_string());
                        }
                        let Some(span) = span else { continue; };
                        if !access.diagnostics {
                            link.emit(Update::Usage(generation, Err("This connection cannot read diagnostics.".into()))).await;
                            continue;
                        }
                        let mut payload = span.payload(await_refresh);
                        if let Some(filter) = &calls.usage_filter {
                            payload["modelFilter"] = filter.clone();
                        }
                        (UsageQuery::Summary(generation), rpc.request::<rpc::ServerGetUsageSummary>(&payload))
                    } else {
                        if !access.read {
                            link.emit(Update::Limits(generation, Err("This connection cannot read provider limits.".into()))).await;
                            continue;
                        }
                        let fresh = matches!(cmd, Command::Limits {fresh: true, ..});
                        if let Some(stream) = &mut calls.limits {
                            stream.generation = generation;
                        } else {
                            let payload = json!({
                                "usageLimitSources": true, "omitKeybindings": true,
                                "workspaceSnapshotsOnDemand": true, "providerCatalogsOnDemand": true,
                                "discoveryDeltas": true
                            });
                            let Ok((request_id, frame)) = rpc.request::<rpc::SubscribeServerConfig>(&payload) else {
                                link.emit(Update::Limits(generation, Err("Could not request provider limits.".into()))).await;
                                continue;
                            };
                            if let Err(error) = sink.send(Message::text(frame)).await {
                                return Ended::Stop(error.to_string());
                            }
                            calls.limits = Some(LimitsStream {
                                request_id, generation, snapshot_deadline: Some(Instant::now() + USAGE_TIMEOUT),
                            });
                        }
                        if !fresh && calls.next_limits_refresh.is_some_and(|next| Instant::now() < next) {
                            link.emit(Update::Limits(generation, Ok(provider_limits::Change::Refreshed))).await;
                            continue;
                        }
                        (UsageQuery::Limits(generation), rpc.request::<rpc::ServerRefreshProviders>(&json!({"limitsOnly":true, "fresh":fresh})))
                    };
                    match request {
                        Ok((request_id, frame)) => {
                            calls.usage = Some(UsageCall { request_id, query, deadline: Instant::now() + USAGE_TIMEOUT });
                            if let Err(error) = sink.send(Message::text(frame)).await {
                                return Ended::Stop(error.to_string());
                            }
                        }
                        Err(_) => link.emit(query.finish(Err("Could not request usage."))).await,
                    }
                }
                Ok(Command::Open(id)) => {
                    if !access.read { continue; }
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
                        if icons.receive(&event) { continue; }
                        if let Some(update)=tasks.receive(&event){link.emit(Update::Scheduled(update)).await;continue;}
                        match event {
                            Event::Item { request_id, value } if shell_request.as_ref() == Some(&request_id) => {
                                if shell.apply(&value) {
                                    link.emit(Update::Threads(shell.projects(), shell.rows())).await;
                                }
                            }
                            Event::Item { request_id, value } => {
                                if let Some(update) = calls.limits_item(link.owner, &request_id, &value) {
                                    link.emit(update).await;
                                } else if let Some(thread) = open.as_mut().filter(|t| t.request_id == request_id)
                                    && thread.state.apply(&value)
                                {
                                    link.emit(Update::Transcript(thread.id.clone(), thread.state.entries())).await;
                                }
                            }
                            Event::Failed { request_id, message, .. } if shell_request.as_ref() == Some(&request_id) => {
                                return Ended::Stop(message);
                            }
                            Event::Failed { request_id, message, .. } => {
                                if let Some(update) = calls.complete(&request_id, Err(&message)) {
                                    link.emit(update).await;
                                } else if let Some(thread) = open.as_ref().filter(|t| t.request_id == request_id) {
                                    link.emit(Update::ThreadFailed(thread.id.clone(), message)).await;
                                }
                            }
                            Event::Defect(message) => return Ended::Stop(message),
                            Event::Done { request_id, value } => {
                                if calls.config.as_ref().is_some_and(|(id, _)| *id == request_id) {
                                    let changed = value["environment"]["environmentId"].as_str()
                                        .is_some_and(|id| shell.set_environment_id(id.to_owned()));
                                    if shell.set_inbox_settings(&value["settings"]) || changed {
                                        link.emit(Update::Threads(shell.projects(), shell.rows())).await;
                                    }
                                }
                                if let Some(update) = calls.complete(&request_id, Ok(&value)) {
                                    link.emit(update).await;
                                }
                            }
                            Event::Pong | Event::Ignored => {}
                        }
                    }
                }
                Some(Ok(_)) => deadline = Instant::now() + PING_TIMEOUT,
            },
        }
    }
}
