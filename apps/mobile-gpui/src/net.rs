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
pub(crate) mod lookup;
pub(crate) mod media;
pub(crate) mod remote_image;
#[cfg(test)]
mod tests;
pub(crate) mod transcript;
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
        ticket: Option<Box<crate::outbox::Ticket>>,
        files: uploads::Files,
        project: String,
        model: compose::Model,
        options: Box<compose::LaunchOptions>,
    },
    Thread(String),
    Queue(String),
    Reply {
        id: String,
        queue: bool,
        /// The agent starts over with this message and does not see the ones before it.
        fresh: bool,
        compact: bool,
        files: uploads::Files,
        context: Vec<Value>,
        /// Moves the thread to another model along with this message.
        model: Option<compose::Model>,
        /// Changes the thread's permission mode before this message starts a turn.
        runtime: Option<String>,
        ticket: Option<Box<crate::outbox::Ticket>>,
    },
}

impl Destination {
    fn context(&self) -> &[Value] {
        match self {
            Self::New { options, .. } => &options.context,
            Self::Reply { context, .. } => context,
            Self::Thread(_) | Self::Queue(_) => &[],
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Access {
    pub epoch: u64,
    pub read: bool,
    pub operate: bool,
    pub files_read: bool,
    pub files_write: bool,
    pub git_write: bool,
    pub diagnostics: bool,
    pub settings_write: bool,
    pub providers_manage: bool,
    pub access_write: bool,
    pub terminal_read: bool,
    pub terminal_operate: bool,
    pub preview_operate: bool,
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
    Queue(queue::Request),
    DraftUploads(uploads::Sync),
    Archive(archive::Request),
    Lifecycle(lifecycle::Request),
    ModelSettings(model_settings::Request),
    ThreadAction(thread_actions::Request),
    ThreadGit(thread_git::Request),
    GitWatch(thread_git::Follow),
    GitRead(git_reads::Request),
    Branches(branches::Request),
    DraftDefaults(branches::Defaults),
    DraftFolders(branches::Folders),
    DraftFiles(draft_files::Request),
    Inspect(Box<inspect::Request>),
    Visit(Visit),
    Favicon(favicons::Request),
    ContextFile(Box<context_file::Request>),
    Fetch(Box<fetch::Request>),
    Lookup(Box<lookup::Request>),
    ThreadCall(Box<thread_calls::Request>),
    Feed(Box<feed::Request>),
    Media(String, media::Request),
    Review(Box<review::Request>),
    Terminal(Box<terminal::Request>),
    ThreadPeers {
        epoch: u64,
        reply: Sender<std::collections::HashSet<String>>,
    },
    Scheduled(crate::scheduled::Request),
    /// A lookup for the composer's popover, or none once it closes.
    ComposerSearch(Option<composer_search::Request>),
    RefreshEnvironment {
        epoch: u64,
    },
    ProjectSetting {
        epoch: u64,
        edit: crate::thread_controls::ProjectEdit,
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
        /// Every checkout of the selected project, or all projects.
        projects: Option<Vec<String>>,
    },
    Usage {
        generation: u64,
        epoch: u64,
        span: Option<usage_data::Window>,
        read: UsageRead,
        await_refresh: bool,
    },
    UsageAccess {
        epoch: u64,
        choices: Vec<UsageAccessChoice>,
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
    Queue(String, std::sync::Arc<queue::State>),
    Notices(String, std::sync::Arc<notices::State>),
    Media(String, transcript::Media),
    Upload(uploads::Change),
    Archive(archive::Reply),
    Lifecycle(lifecycle::Reply),
    ModelSettings(model_settings::Reply),
    ThreadAction(thread_actions::Reply),
    ThreadGit(thread_git::News),
    Terminals(terminal::News),
    GitRead(git_reads::Reply),
    Detail(String, std::sync::Arc<thread_detail::Detail>),
    Pressure(Vec<host_pressure::Culprit>),
    Branches(branches::Reply),
    DraftDefaults(branches::ReadReply<branches::Defaults>),
    DraftFolders(branches::ReadReply<branches::Folders>),
    DraftFiles(draft_files::Reply),
    ComposerSearch(composer_search::Reply),
    Inspect(Box<inspect::Reply>),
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
    UsageAccessSaved(Result<(), String>),
    Limits(u64, Result<provider_limits::Change, String>),
    ResetCredit {
        request: u64,
        result: Result<String, String>,
    },
    Sent(Result<Option<String>, String>),
    Failed(String),
    Threads(Vec<Project>, Vec<ThreadRow>),
    Transcript(String, Vec<Entry>),
    ThreadDeleted(String),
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
                    Ok(Command::ContextFile(_)|Command::Fetch(_)|Command::Lookup(_)|Command::Feed(_)|Command::Media(..))=>{},
                    Ok(Command::ThreadPeers { .. } | Command::Queue(_) | Command::ComposerSearch(_) | Command::ThreadCall(_))=>{},
                    Ok(Command::Review(request)) => request.failed(review::OFFLINE),
                    Ok(Command::Terminal(request)) => request.failed(review::OFFLINE),
                    Ok(Command::Send {..}) => self.emit(Update::Sent(Err("Connection lost. Check the thread before retrying.".into()))).await,
                    Ok(Command::DraftUploads(_) | Command::GitWatch(_) | Command::Visit(_) | Command::Favicon(_) | Command::Scheduled(_) | Command::RefreshEnvironment {..} | Command::Search {..} | Command::Usage {..} | Command::Limits {..}) => {}
                    Ok(Command::ThreadSetting{..}|Command::ProjectSetting{..}) => self.emit(Update::SettingSaved(false)).await,
                    Ok(Command::Archive(request)) => self.emit(Update::Archive(request.failed())).await,
                    Ok(Command::Lifecycle(request)) => self.emit(Update::Lifecycle(request.failed())).await,
                    Ok(Command::ModelSettings(request)) => self.emit(Update::ModelSettings(request.failed())).await,
                    Ok(Command::ThreadAction(request)) => self.emit(Update::ThreadAction(request.failed())).await,
                    Ok(Command::ThreadGit(request)) => self.emit(Update::ThreadGit(request.failed())).await,
                    Ok(Command::GitRead(request)) => self.emit(Update::GitRead(request.failed())).await,
                    Ok(Command::Branches(request)) => self.emit(Update::Branches(request.failed())).await,
                    Ok(Command::DraftDefaults(request)) => self.emit(Update::DraftDefaults(branches::ReadReply::failed(request))).await,
                    Ok(Command::DraftFolders(request)) => self.emit(Update::DraftFolders(branches::ReadReply::failed(request))).await,
                    Ok(Command::DraftFiles(request)) => self.emit(Update::DraftFiles(request.failed())).await,
                    Ok(Command::Inspect(request)) => self.emit(Update::Inspect(request.failed())).await,
                    Ok(Command::UsageAccess { .. }) => self.emit(Update::UsageAccessSaved(usage_access::failure())).await,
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
                    match serve(socket, link, access, &target.base, &token).await {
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
    queue: queue::Projection,
    id: String,
    request_id: String,
    state: ThreadState,
    detail: thread_detail::Projection,
}

impl OpenThread {
    fn folder(&self) -> Option<(&str, &str)> {
        Some((&self.id, self.detail.workspace()?))
    }

    async fn describe(&mut self, shell: &Shell, link: &Link) {
        if let Some(detail) = self.detail.update(&self.id, shell) {
            link.emit(Update::Detail(self.id.clone(), detail)).await;
        }
    }
}

fn may_manage_providers(session: &Value) -> bool {
    // sessionGrantsScope falls back to operate only on pre-split servers.
    compose::granted(session, "providers:manage")
        || (session.get("permissions").is_none()
            && session["auth"].get("serverUpdateScope").is_none()
            && compose::may_operate(session))
}

fn may_operate_previews(session: &Value) -> bool {
    compose::granted(session, "preview:operate")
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
        files_read: compose::granted(&session, "filesystem:read"),
        files_write: compose::granted(&session, "filesystem:write"),
        git_write: compose::granted(&session, "source-control:write"),
        diagnostics: compose::may_read_diagnostics(&session),
        settings_write: compose::granted(&session, "settings:write"),
        providers_manage: may_manage_providers(&session),
        access_write: compose::granted(&session, "access:write"),
        terminal_read: compose::granted(&session, "terminal:read"),
        terminal_operate: compose::granted(&session, "terminal:operate"),
        preview_operate: may_operate_previews(&session),
    }
}

struct Write {
    request_id: String,
    launched: Option<String>,
    held: Option<Held>,
    deadline: Instant,
}

/// A reply that waits for the server to take the compaction before it.
struct Held {
    compaction: String,
    frame: String,
}

fn request_reply(
    rpc: &mut Session,
    payload: &mut Value,
    compact: bool,
) -> Result<((String, String), Option<Held>), String> {
    let first = compact
        .then(|| compose::compact_first(payload))
        .map(|compaction| rpc.request::<rpc::OrchestrationDispatchCommand>(&compaction))
        .transpose()?;
    let (id, frame) = rpc.request::<rpc::OrchestrationDispatchCommand>(payload)?;
    Ok(match first {
        Some((compaction, first)) => ((id, first), Some(Held { compaction, frame })),
        None => ((id, frame), None),
    })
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

pub(crate) mod activity;
pub(crate) mod archive;
pub(crate) mod asks;
pub(crate) mod branches;
pub(crate) mod composer_search;
pub(crate) mod context_file;
pub(crate) mod context_usage;
pub(crate) mod draft_files;
pub(crate) mod favicons;
pub(crate) mod feed;
pub(crate) mod fetch;
pub(crate) mod git_reads;
pub(crate) mod host_pressure;
pub(crate) mod inspect;
pub(crate) mod lifecycle;
pub mod mcp_app;
pub(crate) mod model_settings;
pub(crate) mod notices;
pub(crate) mod queue;
pub(crate) mod requests;
pub(crate) mod review;
pub(crate) mod subagents;
mod t3_tools;
pub(crate) mod terminal;
pub(crate) mod thread_actions;
pub(crate) mod thread_calls;
pub(crate) mod thread_detail;
pub(crate) mod thread_git;
mod thread_mode;
mod thread_peers;
mod tunnel;
pub(crate) mod turns;
pub(crate) mod uploads;
mod usage_access;
mod usage_report;
mod voice;
pub use usage_access::Choice as UsageAccessChoice;
pub use usage_report::{CLIENT_BEHIND, SERVER_BEHIND, UsageReport};

const USAGE_MAX_STALE_MS: u64 = 60_000;
const USAGE_FAILED: &str = "This environment could not report usage.";

/// How recent a usage summary has to be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsageRead {
    /// Whatever the last scan found, at once.
    Provisional,
    Recent,
    /// A new scan with a new price table.
    Fresh,
}

enum UsageQuery {
    /// The price table, then the summary with this request.
    Rates(u64, Value),
    Summary {
        generation: u64,
        hourly: bool,
    },
    Limits(u64),
}

impl UsageQuery {
    fn finish(self, result: Result<&Value, &'static str>) -> Update {
        match self {
            Self::Rates(generation, _) | Self::Summary { generation, .. } => Update::Usage(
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
    control: Option<(String, Instant, Sender<bool>)>,
    peers: thread_peers::Queries,
    thread_mode: thread_mode::Change,
    file_limit: u64,
    upload: uploads::Queue,
    edit_upload: uploads::Queue,
    edit_request: Option<queue::Request>,
    visits: HashMap<String, (Visit, Instant)>,
    models: Vec<compose::Model>,
    catalog: crate::model_catalog::Catalog,
    project_search: bool,
    config: Option<(String, Instant)>,
    setting: Option<(String, Instant)>,
    thread_controls: crate::thread_controls::Values,
    usage_filter: Option<Value>,
    search: Option<(String, u64)>,
    usage: Option<UsageCall>,
    usage_access: usage_access::Saves,
    limits: Option<LimitsStream>,
    limits_refresh: Option<UsageCall>,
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

    /// Totals and limits are read side by side. A usage command without a window ends both.
    fn superseded_usage(&mut self, command: &Command) -> Vec<String> {
        let limits = matches!(command, Command::Limits { .. });
        let leaving = matches!(command, Command::Usage { span: None, .. });
        let mut ids = Vec::new();
        if !limits {
            ids.extend(self.usage.take().map(|call| call.request_id));
        }
        if limits || leaving {
            ids.extend(self.limits_refresh.take().map(|call| call.request_id));
        }
        if leaving {
            ids.extend(self.limits.take().map(|stream| stream.request_id));
        }
        ids
    }

    fn limits_item(&mut self, owner: Owner, id: &str, value: &Value) -> Option<Update> {
        let stream = self.limits.as_mut().filter(|s| s.request_id == id)?;
        let change = provider_limits::decode_change(owner, value)?;
        if matches!(change, provider_limits::Change::Providers(_)) {
            stream.snapshot_deadline = None;
        }
        Some(Update::Limits(stream.generation, Ok(change)))
    }

    /// Old prices still give useful totals, so the summary follows even a failed update.
    fn after_rates(&mut self, rpc: &mut Session, id: &str) -> Option<String> {
        let call = self.usage.as_mut().filter(|call| call.request_id == id)?;
        let UsageQuery::Rates(generation, payload) = &call.query else {
            return None;
        };
        let (request_id, frame) = rpc.request::<rpc::ServerGetUsageSummary>(payload).ok()?;
        *call = UsageCall {
            request_id,
            query: UsageQuery::Summary {
                generation: *generation,
                hourly: payload["resolution"] == "hour",
            },
            deadline: Instant::now() + USAGE_TIMEOUT,
        };
        Some(frame)
    }

    fn after_compaction(&mut self, id: &str) -> Option<String> {
        let write = self.write.as_mut()?;
        let held = write.held.take_if(|held| held.compaction == id)?;
        write.deadline = Instant::now() + Duration::from_secs(30);
        Some(held.frame)
    }

    fn saves_usage(&self, id: &str, value: &Value) -> bool {
        self.usage.as_ref().is_some_and(|call| {
            call.request_id == id && matches!(call.query, UsageQuery::Summary { hourly: false, .. })
        }) && value["contractVersion"] == usage_data::CONTRACT_VERSION
            && value["notModified"] != true
            && !value["sources"]
                .as_array()
                .is_some_and(|sources| sources.iter().any(|source| source["refreshing"] == true))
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
                Update::Limits(stream.generation, Err(USAGE_FAILED.into())),
            ));
        }
        let call = self
            .usage
            .take_if(|call| now >= call.deadline)
            .or_else(|| self.limits_refresh.take_if(|call| now >= call.deadline))?;
        Some((call.request_id, call.query.finish(Err(USAGE_FAILED))))
    }

    fn send(
        &mut self,
        session: &mut Session,
        shell: &Shell,
        access: Access,
        selected: Option<&str>,
        destination: Destination,
        text: &str,
    ) -> Result<Vec<String>, String> {
        if crate::composer_context::retained(text, destination.context())
            .iter()
            .any(|r| r["kind"] == "thread" && r["environmentId"].as_str() != shell.environment_id())
        {
            if self.write.is_some() || self.upload.sending() || !self.offers_links(access) {
                return Err("Attached thread unavailable".into());
            }
            return self.peers.before_send(session, destination, text);
        }
        self.send_verified(session, shell, access, selected, (destination, text), None)
    }

    fn offers(&self, project: &str, model: &compose::Model) -> bool {
        self.models.iter().any(|offered| offered.same(model)) || self.catalog.offers(project, model)
    }

    fn offers_links(&self, access: Access) -> bool {
        access.read
            && access.operate
            && self
                .thread_controls
                .get(crate::thread_controls::Key::PeerLinks)
                == true
    }

    fn send_verified(
        &mut self,
        session: &mut Session,
        shell: &Shell,
        access: Access,
        selected: Option<&str>,
        (mut destination, text): (Destination, &str),
        peers: Option<&std::collections::HashSet<String>>,
    ) -> Result<Vec<String>, String> {
        if !access.operate
            || !access.read
            || self.write.is_some()
            || self.upload.sending()
            || self.thread_mode.waits()
        {
            return Err("Read-only".into());
        }
        let context = crate::composer_context::retained(text, destination.context());
        if context.iter().any(|record| {
            record["kind"] == "thread"
                && (shell.environment_id().is_none()
                    || record["environmentId"].as_str().is_none_or(|id| {
                        Some(id) != shell.environment_id()
                            && !(self.offers_links(access)
                                && peers.is_some_and(|names| names.contains(id)))
                    }))
        }) {
            return Err("Attached thread unavailable".into());
        }
        if let Destination::Reply { id, runtime, .. } = &mut destination
            && let Some(mode) = runtime.take()
        {
            let thread = id.clone();
            let frame = self.thread_mode.before_send(
                session,
                (&thread, &mode),
                (destination, text),
                peers.cloned(),
            )?;
            return Ok(vec![frame]);
        }
        let queue = matches!(
            destination,
            Destination::Queue(_) | Destination::Reply { queue: true, .. }
        );
        let mut held = None;
        let ((request_id, frame), launched) = match destination {
            Destination::New {
                ticket,
                files,
                project,
                model,
                options,
            } => {
                if !shell.has_project(&project) || !self.offers(&project, &model) {
                    return Err("Choose an available project and model.".into());
                }
                if !self
                    .thread_controls
                    .allows_launch(&project, &model, &options)
                {
                    return Err("Choose an available model and permission level.".into());
                }
                uploads::validate(&files, self.file_limit)?;
                let text = if !files.is_empty() && text.trim().is_empty() {
                    uploads::ONLY_FILES
                } else {
                    text
                };
                let mut plan = compose::launch(&project, &model, &options, text)?;
                if text == uploads::ONLY_FILES {
                    plan.payload["title"] = json!(uploads::title(files.iter()));
                }
                if !files.is_empty() {
                    return Ok(self.upload.submit(
                        session,
                        files,
                        uploads::Submission::Launch {
                            plan,
                            model,
                            options,
                            ticket,
                        },
                    ));
                }
                if let Some(ticket) = ticket {
                    ticket.dispatch(&mut plan)?;
                }
                (
                    session.request::<rpc::OrchestrationLaunchThread>(&plan.payload)?,
                    Some(plan.thread_id),
                )
            }
            Destination::Thread(ref id)
            | Destination::Queue(ref id)
            | Destination::Reply { ref id, .. } => {
                let (files, model, ticket, fresh, compact) = match &destination {
                    Destination::Reply {
                        files,
                        model,
                        ticket,
                        fresh,
                        compact,
                        ..
                    } => (
                        files.clone(),
                        model.clone(),
                        ticket.clone(),
                        *fresh,
                        *compact,
                    ),
                    _ => Default::default(),
                };
                let running = shell
                    .message_running(id)
                    .filter(|_| ticket.is_some() || selected == Some(id.as_str()))
                    .ok_or("This thread is no longer available for messages.")?;
                if !files.is_empty() {
                    uploads::validate(&files, self.file_limit)?;
                    let text = if text.trim().is_empty() {
                        uploads::ONLY_FILES
                    } else {
                        text
                    };
                    return Ok(self.upload.submit(
                        session,
                        files,
                        uploads::Submission::Reply {
                            id: id.clone(),
                            queue,
                            fresh,
                            compact,
                            context,
                            text: text.to_owned(),
                            model,
                            ticket,
                        },
                    ));
                }
                let mut plan = compose::reply(id, running, queue, text)?;
                if fresh {
                    plan.payload["freshContext"] = json!(true);
                }
                if let Some(model) = model {
                    plan.payload["modelSelection"] = model.selection();
                }
                crate::composer_context::bind(&mut plan.payload, context)?;
                if let Some(ticket) = ticket {
                    ticket.dispatch(&mut plan)?;
                }
                let (request, waiting) = request_reply(session, &mut plan.payload, compact)?;
                held = waiting;
                (request, None)
            }
        };
        self.write = Some(Write {
            request_id,
            launched,
            held,
            deadline: Instant::now() + Duration::from_secs(30),
        });
        Ok(vec![frame])
    }

    fn complete(&mut self, id: &str, result: Result<&Value, &str>) -> Option<Update> {
        if let Some((_, _, reply)) = self.control.take_if(|(key, _, _)| key == id) {
            let _ = reply.try_send(result.is_ok_and(|v| v["sequence"].is_u64()));
            return None;
        }
        if let Some(reset) = self.reset.take_if(|call| call.request_id == id) {
            return Some(Update::ResetCredit {
                request: reset.request,
                result: result
                    .map_err(|error| {
                        if error.trim().is_empty() {
                            "Could not use the reset credit.".to_owned()
                        } else {
                            error.to_owned()
                        }
                    })
                    .and_then(reset_status),
            });
        }
        if let Some((visit, _)) = self.visits.remove(id) {
            return result.ok().map(|_| Update::Visited(visit));
        }
        if let Some(stream) = self.limits.take_if(|s| s.request_id == id) {
            return Some(Update::Limits(stream.generation, Err(USAGE_FAILED.into())));
        }
        if let Some(call) = self
            .usage
            .take_if(|call| call.request_id == id)
            .or_else(|| self.limits_refresh.take_if(|call| call.request_id == id))
        {
            if matches!(call.query, UsageQuery::Limits(_)) && result.is_ok() {
                self.next_limits_refresh = Some(Instant::now() + LIMITS_REFRESH_INTERVAL);
            }
            return Some(call.query.finish(result.map_err(|_| USAGE_FAILED)));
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
            self.file_limit = info.as_ref().map_or(0, |i| i.file_limit);
            self.catalog = info
                .as_ref()
                .map(|info| info.catalog.clone())
                .unwrap_or_default();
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
        if self.write.as_ref().is_some_and(|write| {
            write.request_id == id
                || write
                    .held
                    .as_ref()
                    .is_some_and(|held| held.compaction == id)
        }) {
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
    token: &str,
) -> Ended {
    let (mut sink, mut stream) = socket.split();
    let mut rpc = Session::new();
    let mut shell = Shell::default();
    let mut shell_request = None;
    let mut open: Option<OpenThread> = None;
    let mut calls = Calls::default();
    let mut tasks = crate::scheduled::Calls::default();
    let mut archive = archive::Calls::default();
    let mut lifecycle = lifecycle::Calls::default();
    let mut model_settings = model_settings::Calls::default();
    let mut actions = thread_actions::Calls::default();
    let mut git = thread_git::Git::default();
    let mut git_reads = git_reads::Calls::default();
    let mut pressure = host_pressure::Watch::default();
    let mut branches = branches::Calls::default();
    let mut defaults = branches::Reads::<branches::Defaults>::default();
    let mut folders = branches::Reads::<branches::Folders>::default();
    let mut draft_files = draft_files::Calls::default();
    let mut composer = composer_search::Calls::default();
    let mut inspector = inspect::Calls::new(base);
    let mut reviews = review::Calls::default();
    let mut terminals = terminal::Calls::default();
    let mut icons = favicons::Calls::new(base);
    let mut clipboard = context_file::Calls::default();
    let mut thread_calls = thread_calls::Calls::new(base, token);
    let mut notices = notices::Watch::default();
    let mut feed = feed::Calls::default();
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
                    accept_history_gap: None,
                    accept_pruned_off_window_messages: None,
                    accept_text_deltas: None,
                    after_sequence: None,
                    event_log_id: None,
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
                            queue: Default::default(),
                            detail: Default::default(),
                        });
                        if let Some(thread) = open.as_mut() {
                            thread.describe(&shell, link).await;
                        }
                    }
                    Err(error) => return Ended::Stop(error),
                }
            }
        }
        let (frames, changed) = notices.drive(&mut rpc, &shell, access, want.as_deref());
        if let Some((id, state)) = changed {
            link.emit(Update::Notices(id, state)).await;
        }
        let (listing, news) = terminals.drive(&mut rpc, access, want.as_deref());
        if let Some(news) = news {
            link.emit(Update::Terminals(news)).await;
        }
        for frame in frames.into_iter().chain(listing) {
            if let Err(error) = sink.send(Message::text(frame)).await {
                return Ended::Stop(error.to_string());
            }
        }
        for frame in calls
            .drive_uploads(&mut rpc, &shell, link, access.epoch)
            .into_iter()
            .chain(calls.drive_edit(&mut rpc, &shell, link, access, open.as_ref()))
            .chain(git.drive(&mut rpc, access, open.as_ref().and_then(OpenThread::folder)))
        {
            if let Err(error) = sink.send(Message::text(frame)).await {
                return Ended::Stop(error.to_string());
            }
        }
        tokio::select! {
                    reply = icons.next() => link.emit(Update::Favicon(reply)).await,
                    _ = clipboard.next()=>{},
                    _ = calls.upload.next() => {},
                    _ = calls.edit_upload.next() => {},
                    reply = inspector.next() => link.emit(Update::Inspect(reply)).await,
                    _ = ping.tick() => {
                        if let Some((id, _, _)) = calls.control.take_if(|(_, deadline, _)| Instant::now() >= *deadline)
                            && let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await
                        {
                            return Ended::Stop(error.to_string());
                        }
                        for (id,send) in calls.peers.expire(Instant::now()) {
                            if send {link.emit(Update::Sent(Err("Attached thread unavailable".into()))).await;}
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await{return Ended::Stop(error.to_string());}
                        }
                        if let Some(id) = calls.thread_mode.expire(Instant::now()) {
                            link.emit(Update::Sent(Err(thread_mode::FAILED.into()))).await;
                            if let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await {
                                return Ended::Stop(error.to_string());
                            }
                        }
                        for (id, _) in calls.visits.extract_if(|_, (_, until)| Instant::now() >= *until) {
                            if let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await {
                                return Ended::Stop(error.to_string());
                            }
                        }
                        for id in thread_calls.expire(Instant::now()) {
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await{return Ended::Stop(error.to_string());}
                        }
                        for id in clipboard.expire().into_iter().chain(feed.expire(std::time::Instant::now())) {
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await{return Ended::Stop(error.to_string());}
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
                        if let Some(ids) = calls.usage_access.expire(Instant::now()) {
                            link.emit(Update::UsageAccessSaved(usage_access::failure())).await;
                            for id in ids {
                                if let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await {
                                    return Ended::Stop(error.to_string());
                                }
                            }
                        }
                        if let Some((id,_))=calls.config.as_ref().filter(|(_,until)|Instant::now()>=*until).cloned() {
                            if let Some(update) = calls.complete(&id, Err("Server settings timed out.")) {
                                link.emit(update).await;
                            }
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        if let Some((id,reply))=archive.expire(Instant::now()) {
                            link.emit(Update::Archive(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=actions.expire(Instant::now()) {
                            link.emit(Update::ThreadAction(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,news))=git.expire(Instant::now()) {
                            link.emit(Update::ThreadGit(news)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=git_reads.expire(Instant::now()) {
                            link.emit(Update::GitRead(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=model_settings.expire(Instant::now()) {
                            link.emit(Update::ModelSettings(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=lifecycle.expire(Instant::now()) {
                            link.emit(Update::Lifecycle(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=branches.expire(Instant::now()) {
                            link.emit(Update::Branches(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=defaults.expire(Instant::now()) {
                            link.emit(Update::DraftDefaults(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=folders.expire(Instant::now()) {
                            link.emit(Update::DraftFolders(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=inspector.expire(Instant::now()) {
                            link.emit(Update::Inspect(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        for id in reviews.expire(Instant::now()).into_iter().chain(terminals.expire(Instant::now())) {
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        while let Some((id,reply))=draft_files.expire(Instant::now()) {
                            link.emit(Update::DraftFiles(reply)).await;
                            if let Err(error)=sink.send(Message::text(rpc.interrupt(&id))).await {return Ended::Stop(error.to_string());}
                        }
                        for (id,reply) in composer.expire(Instant::now()) {
                            link.emit(Update::ComposerSearch(reply)).await;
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
                        Ok(Command::Media(thread,request)) => {
                            if link.selected.as_ref()==Some(&thread)
                                && let Some(frame)=clipboard.media(&mut rpc,access,&shell,request)
                                && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::ContextFile(request)) => {
                            if let Some(frame)=clipboard.start(&mut rpc,access,&shell,*request) && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::Fetch(request)) => {
                            if let Some(frame)=clipboard.media(&mut rpc,access,&shell,media::Request::Fetch(request)) && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::Lookup(request)) => {
                            if let Some(frame)=clipboard.media(&mut rpc,access,&shell,media::Request::Lookup(request)) && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::ThreadCall(request)) => {
                            if let Some(frame)=thread_calls.start(&mut rpc,access,*request) && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::Feed(request)) => {
                            if let Some(frame)=feed.start(&mut rpc,access,*request) && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::Terminal(request)) => {
                            if let Some(frame)=terminals.start(&mut rpc,access,*request) && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::Review(request)) => {
                            if let Some(frame)=reviews.start(&mut rpc,access,*request) && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::ThreadPeers{epoch,reply}) => {
                            if access.epoch==epoch && calls.offers_links(access)
                                && let Some(frame)=calls.peers.for_paste(&mut rpc,reply)
                                && let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                        }
                        Ok(Command::Favicon(request)) => {
                            if let Some(frame) = icons.request(&mut rpc, access, request)
                                && let Err(error) = sink.send(Message::text(frame)).await
                            {
                                return Ended::Stop(error.to_string());
                            }
                        }
                        Ok(Command::Archive(request)) => match archive.start(&mut rpc, access, &shell, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::Archive(reply)).await,
                        },
                        Ok(Command::ThreadAction(request)) => match actions.start(&mut rpc, access, &shell, request) {
                            Ok(frames) => for frame in frames {
                                if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());}
                            },
                            Err(reply) => link.emit(Update::ThreadAction(*reply)).await,
                        },
                        Ok(Command::ThreadGit(request)) => match git.start(&mut rpc, access, &shell, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(news) => link.emit(Update::ThreadGit(news)).await,
                        },
                        Ok(Command::GitWatch(follow)) => for frame in git.follow(&mut rpc, access, &shell, follow) {
                            if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());}
                        },
                        Ok(Command::GitRead(request)) => match git_reads.start(&mut rpc, access, &shell, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::GitRead(*reply)).await,
                        },
                        Ok(Command::ModelSettings(request)) => match model_settings.start(&mut rpc, access, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::ModelSettings(*reply)).await,
                        },
                        Ok(Command::Lifecycle(request)) => match lifecycle.start(&mut rpc, access, &shell, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::Lifecycle(reply)).await,
                        },
                        Ok(Command::Branches(request)) => match branches.start(&mut rpc, access, &shell, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::Branches(reply)).await,
                        },
                        Ok(Command::DraftDefaults(request)) => match defaults.start(&mut rpc, access, &shell, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::DraftDefaults(reply)).await,
                        },
                        Ok(Command::DraftFolders(request)) => match folders.start(&mut rpc, access, &shell, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::DraftFolders(reply)).await,
                        },
                        Ok(Command::Inspect(request)) => match inspector.start(&mut rpc, access, &shell, *request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::Inspect(reply)).await,
                        },
                        Ok(Command::DraftFiles(request)) => match draft_files.start(&mut rpc, access, &shell, request) {
                            Ok(frame) => if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());},
                            Err(reply) => link.emit(Update::DraftFiles(reply)).await,
                        },
                        Ok(Command::ComposerSearch(request)) => {
                            let (frames,reply)=match request {
                                Some(request)=>composer.start(&mut rpc,access,request),
                                None=>(composer.stop_searches(&mut rpc),None),
                            };
                            for frame in frames { if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());} }
                            if let Some(reply)=reply { link.emit(Update::ComposerSearch(reply)).await; }
                        }
                        Ok(Command::Scheduled(request)) => {
                            let (frames, update) = tasks.send(&mut rpc, access, request);
                            if let Some(update)=update { link.emit(Update::Scheduled(update)).await; }
                            for frame in frames { if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());} }
                        }
                        Ok(setting @ (Command::ThreadSetting{..}|Command::ProjectSetting{..}))=>{
        let (epoch,payload)=match setting {
        Command::ThreadSetting{epoch,change}=>(epoch,calls.thread_controls.allows(&change).then(||change.payload())),
        Command::ProjectSetting{epoch,edit}=>(epoch,if shell.has_project(&edit.project){calls.thread_controls.project_patch(&edit)}else{None}),
        _=>unreachable!(),
        };
                            if epoch!=access.epoch || !access.read || !access.settings_write || calls.config.is_some() || calls.setting.is_some() {
                                link.emit(Update::SettingSaved(false)).await;
                                continue;
                            }
                            let Some(payload)=payload else{link.emit(Update::SettingSaved(false)).await;continue;};
        let Ok((id,frame))=rpc.request::<rpc::ServerUpdateSettings>(&payload) else {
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
                        Ok(Command::DraftUploads(request)) => {
                            for frame in calls.upload.sync(request, access, &shell,calls.file_limit,&mut rpc,link) {
                                if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());}
                            }
                        }
                        Ok(Command::Queue(request)) => {
                            if calls.edit_request.is_none() && calls.control.is_none() && calls.write.is_none() && !calls.upload.sending() && !calls.thread_mode.waits()
                                && link.selected.as_ref()==Some(&request.thread)
                            {
                                for frame in calls.begin_edit(request,&mut rpc){
                                    if let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());}
                                }
                            }
                        }
                        Ok(Command::Send {epoch,destination,text}) => {
                            if epoch != access.epoch { continue; }
                            match calls.send(&mut rpc, &shell, access, link.selected.as_deref(), destination, &text) {
                                Ok(frames) => for frame in frames {
                                    if let Err(error) = sink.send(Message::text(frame)).await {
                                        return Ended::Stop(error.to_string());
                                    }
                                },
                                Err(error) => link.emit(Update::Sent(Err(error))).await,
                            }
                        }
                        Ok(Command::Search {generation, query, projects}) => {
                            if let Some((id,_)) = calls.search.take()
                                && let Err(error) = sink.send(Message::text(rpc.interrupt(&id))).await {
                                return Ended::Stop(error.to_string());
                            }
                            if !access.read { continue; }
                            let Some(mut payload) = search::payload(&query) else { continue; };
                            if calls.project_search && let Some(ids) = projects { payload["projectIds"] = json!(ids); }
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
                            for request_id in calls.superseded_usage(&cmd) {
                                if let Err(error) = sink.send(Message::text(rpc.interrupt(&request_id))).await {
                                    return Ended::Stop(error.to_string());
                                }
                            }
                            let (query, request) = if let Command::Usage { span, read, await_refresh, .. } = cmd {
                                let Some(span) = span else { continue; };
                                if !access.diagnostics {
                                    link.emit(Update::Usage(generation, Err("This connection does not have access to diagnostics and usage.".into()))).await;
                                    continue;
                                }
                                let mut payload = span.payload(await_refresh);
                                if let Some(filter) = &calls.usage_filter {
                                    payload["modelFilter"] = filter.clone();
                                }
                                match read {
                                    UsageRead::Provisional => payload["provisional"] = json!(true),
                                    UsageRead::Recent => payload["maxStaleMs"] = json!(USAGE_MAX_STALE_MS),
                                    UsageRead::Fresh => {}
                                }
                                if read == UsageRead::Fresh && !await_refresh {
                                    let request = rpc.request::<rpc::ServerRefreshUsageRates>(&json!({}));
                                    (UsageQuery::Rates(generation, payload), request)
                                } else {
                                    let request = rpc.request::<rpc::ServerGetUsageSummary>(&payload);
                                    (UsageQuery::Summary { generation, hourly: span.hourly }, request)
                                }
                            } else {
                                if !access.read {
                                    link.emit(Update::Limits(generation, Err(USAGE_FAILED.into()))).await;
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
                                        link.emit(Update::Limits(generation, Err(USAGE_FAILED.into()))).await;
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
                                    let call = UsageCall { request_id, query, deadline: Instant::now() + USAGE_TIMEOUT };
                                    if matches!(call.query, UsageQuery::Limits(_)) {
                                        calls.limits_refresh = Some(call);
                                    } else {
                                        calls.usage = Some(call);
                                    }
                                    if let Err(error) = sink.send(Message::text(frame)).await {
                                        return Ended::Stop(error.to_string());
                                    }
                                }
                                Err(_) => link.emit(query.finish(Err(USAGE_FAILED))).await,
                            }
                        }
                        Ok(Command::UsageAccess { epoch, choices }) => {
                            match calls.usage_access.start(&mut rpc, access, epoch, choices) {
                                Ok(frame) => if let Err(error) = sink.send(Message::text(frame)).await {
                                    return Ended::Stop(error.to_string());
                                },
                                Err(message) => link.emit(Update::UsageAccessSaved(Err(message))).await,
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
                                if let Some((request,names))=calls.peers.receive(&event){
                                    match request {
                                        thread_peers::Request::Paste(reply)=>{if calls.offers_links(access){let _=reply.try_send(names);}},
                                        thread_peers::Request::Send(msg)=>{
                                            let (destination,text)=*msg;
                                            match calls.send_verified(&mut rpc,&shell,access,link.selected.as_deref(),(destination,&text),Some(&names)){
                                                Ok(frames)=>for frame in frames{
                                                    if let Err(error)=sink.send(Message::text(frame)).await{return Ended::Stop(error.to_string());}
                                                },
                                                Err(error)=>link.emit(Update::Sent(Err(error))).await,
                                            }
                                        }
                                    }
                                    continue;
                                }
                                if let Some(waiting) = calls.thread_mode.receive(&event) {
                                    let sent = waiting.ok_or_else(|| thread_mode::FAILED.to_owned()).and_then(|message| {
                                        calls.send_verified(
                                            &mut rpc,
                                            &shell,
                                            access,
                                            link.selected.as_deref(),
                                            (message.destination, &message.text),
                                            message.peers.as_ref(),
                                        )
                                    });
                                    match sent {
                                        Ok(frames) => for frame in frames {
                                            if let Err(error) = sink.send(Message::text(frame)).await {
                                                return Ended::Stop(error.to_string());
                                            }
                                        },
                                        Err(error) => link.emit(Update::Sent(Err(error))).await,
                                    }
                                    continue;
                                }
                                if icons.receive(&event) || thread_calls.receive(&event) || notices.receive(&event) { continue; }
                                if clipboard.receive(&event,base) || feed.receive(&event) {continue;}
                                if calls.upload.receive(&event,base,link,access.epoch) || calls.edit_upload.receive(&event,base,link,access.epoch){continue;}
                                if reviews.receive(&event) || terminals.receive(&event) {continue;}
                                if let Some(reply)=inspector.receive(&event,&shell){link.emit(Update::Inspect(reply)).await;continue;}
                                if let Some(reply)=archive.receive(&event,&shell){link.emit(Update::Archive(reply)).await;continue;}
                                if let Some(reply)=model_settings.receive(&event){link.emit(Update::ModelSettings(reply)).await;continue;}
                                if let Some(reply)=actions.receive(&event){link.emit(Update::ThreadAction(reply)).await;continue;}
                                if let Some((frame,news))=git.receive(&mut rpc,access,&shell,&event){
                                    if let Some(news)=news {link.emit(Update::ThreadGit(news)).await;}
                                    if let Some(frame)=frame && let Err(error)=sink.send(Message::text(frame)).await {return Ended::Stop(error.to_string());}
                                    continue;
                                }
                                if let Some(reply)=git_reads.receive(&event){link.emit(Update::GitRead(reply)).await;continue;}
                                if let Some(change)=pressure.receive(&event){
                                    if let Some(culprits)=change {link.emit(Update::Pressure(culprits)).await;}
                                    continue;
                                }
                                if let Some(reply)=lifecycle.receive(&event){link.emit(Update::Lifecycle(reply)).await;continue;}
                                if let Some(reply)=branches.receive(&event,&shell){
                                    inspector.remember_refs(&reply);
                                    link.emit(Update::Branches(reply)).await;
                                    continue;
                                }
                                if let Some(reply)=defaults.receive(&event,&shell){link.emit(Update::DraftDefaults(reply)).await;continue;}
                                if let Some(reply)=folders.receive(&event,&shell){link.emit(Update::DraftFolders(reply)).await;continue;}
                                if let Some(reply)=draft_files.receive(&event,&shell){link.emit(Update::DraftFiles(reply)).await;continue;}
                                if let Some(reply)=composer.receive(&event){link.emit(Update::ComposerSearch(reply)).await;continue;}
                                if let Some(update)=tasks.receive(&event){link.emit(Update::Scheduled(update)).await;continue;}
                                if let Some(reaction) = calls.usage_access.receive(&event, &mut rpc) {
                                    match reaction {
                                        usage_access::Reaction::Send(frames) => for frame in frames {
                                            if let Err(error) = sink.send(Message::text(frame)).await {
                                                return Ended::Stop(error.to_string());
                                            }
                                        },
                                        usage_access::Reaction::Finished(result) => {
                                            link.emit(Update::UsageAccessSaved(result)).await;
                                        }
                                        usage_access::Reaction::Waiting => {}
                                    }
                                    continue;
                                }
                                if let Event::Done { request_id, .. } | Event::Failed { request_id, .. } = &event
                                    && let Some(frame) = calls.after_rates(&mut rpc, request_id) {
                                    if let Err(error) = sink.send(Message::text(frame)).await {
                                        return Ended::Stop(error.to_string());
                                    }
                                    continue;
                                }
                                if let Event::Done { request_id, .. } = &event
                                    && let Some(frame) = calls.after_compaction(request_id) {
                                    if let Err(error) = sink.send(Message::text(frame)).await {
                                        return Ended::Stop(error.to_string());
                                    }
                                    continue;
                                }
                                match event {
                                    Event::Item { request_id, value } if shell_request.as_ref() == Some(&request_id) => {
                                        if shell.apply(&value) {
                                            notices.shell_changed();
                                            link.emit(Update::Threads(shell.projects(), shell.rows())).await;
                                            if let Some(thread) = open.as_mut() { thread.describe(&shell, link).await; }
                                        }
                                    }
                                    Event::Item { request_id, value } => {
                                        if let Some(update) = calls.limits_item(link.owner, &request_id, &value) {
                                            link.emit(update).await;
                                        } else if let Some(thread) = open.as_mut().filter(|t| t.request_id == request_id)
                                        {
                                            if value["event"]["type"] == "thread.deleted" {
                                                link.emit(Update::ThreadDeleted(thread.id.clone())).await;
                                                continue;
                                            }
                                            if let Some(state) = thread.queue.apply(&value) { link.emit(Update::Queue(thread.id.clone(), state)).await; }
                                            if thread.detail.apply(&value) { thread.describe(&shell, link).await; }
                                            notices.read(&value);
                                            let media = transcript::Media::read(&value);
                                            let changed = transcript::apply(&mut thread.state, value);
                                            if let Some(media) = media && (changed || !media.runs.is_empty()) {
                                                link.emit(Update::Media(thread.id.clone(), media)).await;
                                            }
                                            if changed {
                                                link.emit(Update::Transcript(thread.id.clone(), thread.state.entries())).await;
                                            }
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
                                            if let Some(frame) = pressure.start(&mut rpc, &value)
                                                && let Err(error) = sink.send(Message::text(frame)).await
                                            {
                                                return Ended::Stop(error.to_string());
                                            }
                                        }
                                        if calls.saves_usage(&request_id, &value) {
                                            crate::saved_usage::save(base, &value);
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
