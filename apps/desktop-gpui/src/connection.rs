//! The authenticated RPC WebSocket: connect, keep alive, reconnect.

use crate::asset_fetch::Fetcher;
use crate::auth::{self, AuthError, ConnectionAuth, Credential};
use crate::details::VcsStatus;
use crate::diff;
use crate::environment_prefs;
use crate::keybindings::Keybindings;
use crate::permissions::{self, PermissionState};
use crate::preview::{self, BrowserEvent, BrowserList, DeviceSnapshot};
use crate::projects::MachineKind;
use crate::providers::Catalog;
use crate::rpc::{
    AgentSessionsImport, AgentSessionsScan, PullRequestsActivity, PullRequestsChangeBreakdown,
    PullRequestsChecks, PullRequestsComment, PullRequestsDetail, PullRequestsFilterOptions,
    PullRequestsInvalidate, PullRequestsLinkedThreads, PullRequestsList, PullRequestsListStats,
    PullRequestsRouting, PullRequestsRunAction, PullRequestsStack, PullRequestsSummary,
};
use crate::rpc::{
    AssetsCreateUrl, AttachmentsCreateUploadUrl, AttachmentsDelete, ChatGptHandoffSubscribe,
    ChatGptImportProfile, ChatGptReconnectProfile, DeviceConfigure, DeviceEasAccount, DeviceList,
    DeviceSimlockIdentity, DeviceTestHost, Event, GitRunStackedAction, IssueTrackersBindProject,
    IssueTrackersConnect, IssueTrackersList, IssuesDetail, IssuesList, McpGatewayServerInput,
    McpGatewayServers, McpGatewaySignInComplete, McpGatewaySignInCompleteInput,
    McpGatewaySignInStart, McpGatewaySignOut, OrchestrationDispatchCommand,
    OrchestrationLaunchThread, OrchestrationOpenProjectCoordinator, PING_FRAME,
    PreviewClearProfile, PreviewOpen, PreviewStopLocalServer, ProjectsMutate, ProviderAuthCancel,
    ProviderAuthComplete, ProviderAuthLogout, ProviderAuthRemoveMethod, ProviderAuthRespond,
    ProviderAuthStart, ProviderAuthSubscribe, ProviderConsumeResetCredit, ProviderInstallCancel,
    ProviderInstallRemove, ProviderInstallStart, ProviderInstallSubscribe, ReviewGetDiffPreview,
    SandboxesCreate, SandboxesList, SandboxesListConversations, SandboxesStartConversation,
    ServerAcceptAcpRegistryUrlAuth, ServerCheckOtlpEndpoint, ServerCheckSecretSource,
    ServerCommitDesktopUpdate, ServerDeleteAcpRegistrySession, ServerDisableAcpRegistryProvider,
    ServerDiscoverSourceControl, ServerGetConfig, ServerGetDatabaseStorage, ServerGetHostResources,
    ServerGetNpmRelease, ServerGetResourceTelemetryHistory, ServerGetStorageCleanupReport,
    ServerGetUsageSummary, ServerImportAcpRegistrySession, ServerListAcpRegistryProviders,
    ServerListAcpRegistrySessions, ServerListOnePasswordAccounts, ServerListTextGeneratorModels,
    ServerLogoutAcpRegistry, ServerPrepareAcpRegistryAgent, ServerReclaimDatabaseSpace,
    ServerRefreshProviders, ServerRefreshUsageRates, ServerRetryResourceTelemetry,
    ServerRunStorageCleanup, ServerSearchAcpRegistry, ServerSetAcpRegistryProvider,
    ServerSignalProcess, ServerUpdateProvider, ServerUpdateServer, ServerUpdateServerWithProgress,
    ServerUpdateSettings, Session, ShellOpenInEditor, SourceControlPublishRepository,
    SubscribeDeviceState, SubscribeDiscoveredLocalServers, SubscribeResourceTelemetry,
    SubscribeShell, SubscribeTerminalMetadata, SubscribeThread, SubscribeVcsStatus, TerminalAttach,
    TerminalClose, TerminalResize, TerminalWrite, ToolsAgentMcpServers, VcsCreateRef, VcsListRefs,
    VcsPull, VcsRefreshStatus, VcsSwitchRef,
};
use crate::rpc::{
    FilesystemBrowse, FilesystemGetMetadata, ProjectCloneRetry, ProjectCloneStart,
    ProjectsListIgnoredFiles, ProjectsMutateJson, ProjectsReadFile, ProjectsSearchEntries,
    ProjectsWriteFile, ServerRemoveKeybinding, ServerUpsertKeybinding, SubscribeProjectClones,
    SubscribeServerConfig, WorkspaceApproveLayoutCommands, WorkspaceLayoutCommands,
    WorkspaceListFolders, WorkspaceScanFolders,
};
use crate::rpc::{
    ScheduledTasksDelete, ScheduledTasksGetWebhookDelivery, ScheduledTasksListWebhookDeliveries,
    ScheduledTasksRotateWebhookToken, ScheduledTasksRunNow, ScheduledTasksSetEnabled,
    ScheduledTasksUpsert, SubscribeScheduledTasks,
};
use crate::settings_access::AccessMutation;
use crate::settings_links::{LinkCallEvent, PeerLinkAccess};
use crate::shell::ShellState;
use crate::status::{CallEvent, Status, StatusSender, publish};
use crate::strip::{self, Branch};
use crate::terminal::{self, Grid, Target};
use crate::thread::ThreadState;
use crate::upload::Uploader;
use crate::wire::generated::ServerCommitDesktopUpdatePayload;
use crate::wire::{
    ProjectMutation, ProjectMutationCreateType, ProjectMutationType, ShellItem,
    SubscribeShellPayload, SubscribeThreadPayload,
};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

const PING_INTERVAL: Duration = Duration::from_secs(5);
// Pings go out every 5 s and a busy server stops answering them, so allow 15 s
// without any frame (packages/client-runtime/src/rpc/protocol.ts PING_TIMEOUT).
const PING_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone)]
enum HtmlAssetReply {
    Source(crate::html_source::Reply),
    Artifact(crate::html_artifact::Reply),
}

impl HtmlAssetReply {
    async fn closed(&self) {
        match self {
            Self::Source(reply) => reply.closed().await,
            Self::Artifact(reply) => reply.closed().await,
        }
    }

    fn finish_none(self) {
        match self {
            Self::Source(reply) => reply.finish(None),
            Self::Artifact(reply) => reply.finish(None),
        }
    }
}

struct PendingHtmlAsset {
    reply: HtmlAssetReply,
    deadline: Instant,
}
const ORCHESTRATION_PROTOCOL_VERSION: &str = "2";

fn retry_signals() -> &'static Mutex<HashMap<String, Arc<tokio::sync::Notify>>> {
    static SIGNALS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Notify>>>> = OnceLock::new();
    SIGNALS.get_or_init(Mutex::default)
}

fn reconnect_signals() -> &'static Mutex<HashMap<String, Arc<tokio::sync::Notify>>> {
    static SIGNALS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Notify>>>> = OnceLock::new();
    SIGNALS.get_or_init(Mutex::default)
}

#[cfg(test)]
fn retry_log() -> &'static Mutex<Vec<String>> {
    static LOG: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    LOG.get_or_init(Mutex::default)
}

/// The wake-up a connection waits on between attempts. One per environment id, kept for the
/// process so a retry requested before the next wait is not lost.
pub(crate) fn retry_signal(environment_id: &str) -> Arc<tokio::sync::Notify> {
    retry_signals()
        .lock()
        .expect("retry signals")
        .entry(environment_id.to_owned())
        .or_default()
        .clone()
}

fn reconnect_signal(environment_id: &str) -> Arc<tokio::sync::Notify> {
    reconnect_signals()
        .lock()
        .expect("reconnect signals")
        .entry(environment_id.to_owned())
        .or_default()
        .clone()
}

/// Drops the live connection so the environment loop picks its preferred route again, after a
/// direct pairing added a route or a route's credential changed.
pub fn reconnect(environment_id: &str) {
    if let Ok(signals) = reconnect_signals().lock()
        && let Some(signal) = signals.get(environment_id)
    {
        signal.notify_one();
    }
}

/// `EnvironmentRegistry.retryNow`: skip the remaining backoff and dial again. A live session is
/// left alone.
pub fn retry_now(environment_id: &str) {
    #[cfg(test)]
    if let Ok(mut log) = retry_log().lock() {
        log.push(environment_id.to_owned());
    }
    if let Ok(signals) = retry_signals().lock()
        && let Some(signal) = signals.get(environment_id)
    {
        signal.notify_one();
    }
}

#[cfg(test)]
pub fn retry_requests_for_test() -> Vec<String> {
    retry_log()
        .lock()
        .map(|log| log.clone())
        .unwrap_or_default()
}

/// What the connection needs to know about the server it dialed.
pub struct Environment {
    pub id: String,
    pub label: String,
    /// The machine icon the server's descriptor reports (`platform.machine`).
    pub machine: MachineKind,
    /// `platform.machine` itself; `None` when the descriptor omits it.
    pub detected_machine: Option<MachineKind>,
    /// `capabilities.environmentName`.
    pub environment_name: bool,
    /// `capabilities.environmentIcon`.
    pub environment_icon: bool,
    /// The server keeps `pinned` from `project.update` (`capabilities.projectOrganization`).
    pub project_organization: bool,
    pub peer_link_pairing_codes: bool,
    /// `capabilities.sessionKeyPairing`: a code can be bound to this device's key.
    pub session_key_pairing: bool,
    /// `capabilities.accessTokenRenewal`: a key-bound session can renew itself.
    pub access_token_renewal: bool,
}

/// An OpenRouter sign-in request. Its state and code are one-time credentials, so Debug only
/// records which parts are present.
#[derive(Clone, PartialEq, Eq)]
pub enum OpenRouterSignInRequest {
    Start,
    Status { state: String },
    Finish { state: String, code: String },
}

impl OpenRouterSignInRequest {
    pub fn payload(&self) -> serde_json::Value {
        match self {
            Self::Start => serde_json::json!({"kind": "openrouter-sign-in-start"}),
            Self::Status { state } => serde_json::json!({
                "kind": "openrouter-sign-in-status",
                "state": state,
            }),
            Self::Finish { state, code } => serde_json::json!({
                "kind": "openrouter-sign-in-finish",
                "state": state,
                "code": code,
            }),
        }
    }
}

impl std::fmt::Debug for OpenRouterSignInRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Start => formatter.write_str("Start"),
            Self::Status { state } => formatter
                .debug_struct("Status")
                .field("has_state", &!state.is_empty())
                .finish(),
            Self::Finish { state, code } => formatter
                .debug_struct("Finish")
                .field("has_state", &!state.is_empty())
                .field("has_code", &!code.is_empty())
                .finish(),
        }
    }
}

impl Environment {
    pub fn supports_direct_pairing(&self) -> bool {
        self.session_key_pairing && self.access_token_renewal
    }
}

/// A request from the window that the connection sends as an RPC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    SetProjectPinned {
        project_id: String,
        pinned: bool,
    },
    /// Registers a folder as a project; the outcome comes back as `Status::ProjectAdded` or
    /// `Status::ProjectFailed`.
    AddProject {
        project_id: String,
        title: String,
        workspace_root: String,
    },
    /// The branch checked out in a project's workspace root, for the strip under the composer.
    LoadBranch {
        root: String,
    },
    /// The thread whose transcript the window shows; `None` closes the subscription.
    SelectThread(Option<String>),
    /// A secondary thread shown in a side panel; `watch` false closes its subscription.
    WatchThread {
        thread_id: String,
        watch: bool,
    },
    /// A secondary transcript subscription, such as a pop-out window. `key` 0 is the main
    /// window's `SelectThread` subscription.
    SubscribeThread {
        key: u64,
        thread_id: Option<String>,
    },
    ViewBrowserPreview {
        environment_id: String,
        thread_id: String,
        tab_id: String,
        interactive: bool,
        feed: crate::preview_stream::Feed,
    },
    #[cfg(unix)]
    ViewTunneledPreview {
        environment_id: String,
        thread_id: String,
        tab_id: String,
        page: crate::preview::PageUrl,
        feed: crate::preview_stream::Feed,
    },
    ViewDevicePreview {
        environment_id: String,
        host_id: String,
        device_id: String,
        platform: String,
        feed: crate::preview_stream::Feed,
    },
    FetchHtmlSource {
        environment_id: String,
        thread_id: String,
        attachment_id: std::sync::Arc<str>,
        reply: crate::html_source::Reply,
    },
    FetchHtmlArtifact {
        environment_id: String,
        thread_id: String,
        attachment_id: std::sync::Arc<str>,
        reply: crate::html_artifact::Reply,
    },
    /// The directory whose version control status the details card shows; `None` stops watching.
    WatchVcs(Option<String>),
    /// The working-tree diff of `cwd`, for the right panel's Diff surface.
    LoadDiff {
        cwd: String,
    },
    /// Launches `editor` (an `EditorId`) on the server's machine at `cwd`. With a `token`, the
    /// outcome comes back as `Status::Call`; otherwise only a transport failure is logged.
    OpenInEditor {
        cwd: String,
        editor: String,
        token: Option<u64>,
    },
    /// The terminals the drawer shows; any not listed detach, and their shells keep running.
    AttachTerminals(Vec<Target>),
    TerminalWrite {
        thread_id: String,
        terminal_id: String,
        data: String,
    },
    TerminalResize {
        thread_id: String,
        terminal_id: String,
        grid: Grid,
    },
    /// Ends a shell and its history.
    TerminalClose {
        thread_id: String,
        terminal_id: String,
    },
    /// Posts a file to the signed URL `attachments.createUploadUrl` minted; progress and the
    /// outcome come back as `Status::Call` with `token`.
    Upload {
        token: u64,
        relative_url: String,
        path: std::path::PathBuf,
        mime: String,
    },
    /// Downloads a signed asset URL; the outcome comes back as `Status::Call` with `token`, as
    /// `{ "type": <content type>, "data": <base64> }`.
    Fetch {
        token: u64,
        relative_url: String,
    },
    /// A request the details card makes; the outcome comes back as `Status::Call` with `token`.
    Call {
        token: u64,
        call: Call,
        payload: serde_json::Value,
    },
    /// A scoped auth-access HTTP request on this environment's authenticated connection.
    AccessMutation {
        token: u64,
        mutation: AccessMutation,
    },
    /// Pairs a T3 Connect-learned address directly, using a code the live session mints.
    PairRouteDirect {
        token: u64,
        route_id: String,
        url: String,
    },
    CompleteMcpSignIn {
        token: u64,
        input: McpGatewaySignInCompleteInput,
    },
    OpenRouterSignIn {
        token: u64,
        request: OpenRouterSignInRequest,
    },
    /// Stops a streaming `Call`; nothing more arrives under `token`.
    EndCall {
        token: u64,
    },
    /// One local transcription on this environment (`voice_input::EnvironmentTransport`).
    VoiceTranscribe {
        token: u64,
        pcm: std::sync::Arc<Vec<u8>>,
        options: serde_json::Value,
    },
    /// One cloud transcription through this environment's own HTTP route.
    VoiceCloudTranscribe {
        token: u64,
        provider: crate::settings_voice::CloudSpeechProvider,
        model: Option<String>,
        pcm: std::sync::Arc<Vec<u8>>,
        options: serde_json::Value,
    },
    /// One live local transcription stream on this environment.
    VoiceStream {
        token: u64,
        command: VoiceStreamCommand,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceStreamCommand {
    Start { options: serde_json::Value },
    Audio(Vec<u8>),
    Finish,
    Cancel,
}

/// The RPCs an `Action::Call` can name, all with untyped payloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    dead_code,
    reason = "the pull request surface constructs the PullRequests calls next"
)]
pub enum Call {
    ListRefs,
    SwitchRef,
    CreateRef,
    Pull,
    RefreshStatus,
    LaunchThread,
    DispatchCommand,
    /// `orchestration.openProjectCoordinator` for one checkout.
    OpenProjectCoordinator,
    UpdateSettings,
    GetNpmRelease,
    UpdateServer,
    UpdateServerWithProgress,
    CheckOtlpEndpoint,
    McpGatewayServers,
    McpGatewaySignInStart,
    McpGatewaySignOut,
    ToolsAgentMcpServers,
    ClearBrowserProfile,
    UpsertKeybinding,
    RemoveKeybinding,
    ProjectsMutate,
    WorkspaceListFolders,
    WorkspaceScanFolders,
    WorkspaceLayoutCommands,
    WorkspaceApproveLayoutCommands,
    FilesystemBrowse,
    /// A stream: progress events, then the result.
    RunStackedAction,
    CreateUploadUrl,
    /// `assets.createUrl`: the signed URL of a project's favicon.
    CreateAssetUrl,
    DeleteAttachment,
    GetUsageSummary,
    RefreshUsageRates,
    RefreshProviders,
    UpdateProvider,
    AcceptUrlAuth,
    ListAcpSessions,
    ImportAcpSession,
    DeleteAcpSession,
    ListAcpProviders,
    SetAcpProvider,
    DisableAcpProvider,
    LogoutAcpRegistry,
    SearchAcpRegistry,
    PrepareAcpRegistryAgent,
    ProviderAuthSubscribe,
    ProviderAuthStart,
    ProviderAuthRespond,
    ProviderAuthComplete,
    ProviderAuthCancel,
    ProviderAuthLogout,
    ProviderAuthRemoveMethod,
    ChatGptReconnectProfile,
    ChatGptImportProfile,
    ChatGptHandoffSubscribe,
    ProviderInstallSubscribe,
    ProviderInstallStart,
    ProviderInstallCancel,
    ProviderInstallRemove,
    ConsumeResetCredit,
    DeviceList,
    SubscribeDeviceState,
    DeviceConfigure,
    DeviceTestHost,
    DeviceEasAccount,
    DeviceSimlockIdentity,
    DiscoverSourceControl,
    SourceControlSignInStart,
    SourceControlSignInWait,
    SourceControlSignInCancel,
    PublishRepository,
    IssueTrackersBindProject,
    IssueTrackersConnect,
    IssueTrackersList,
    CheckSecretSource,
    ListTextGeneratorModels,
    ListOnePasswordAccounts,
    GetConfig,
    GetStorageCleanupReport,
    RunStorageCleanup,
    GetDatabaseStorage,
    ReclaimDatabaseSpace,
    GetTraceDiagnostics,
    GetResourceTelemetryHistory,
    RetryResourceTelemetry,
    SubscribeResourceTelemetry,
    GetHostResources,
    SubscribeDiscoveredLocalServers,
    StopLocalServer,
    OpenPreview,
    GetProcessDiagnostics,
    GetProcessResourceHistory,
    SignalProcess,
    GetSandboxInventory,
    SubscribeAuthAccess,
    /// The environment's linked machines (`peerLinks.list`).
    PeerLinksList,
    /// `peerLinks.link` with a one-use code.
    PeerLinksLink,
    /// `peerLinks.unlink`.
    PeerLinksUnlink,
    /// `peerLinks.pairLink` through another environment's full-access link.
    PeerLinksPairLink,
    /// Mint a peer-link pairing code on this environment over its auth HTTP API.
    MintPeerLinkCode,
    SandboxesList,
    SandboxesCreate,
    SandboxesListConversations,
    SandboxesStartConversation,
    ListIgnoredFiles,
    ReadFile,
    /// `projects.searchEntries`: the web file picker's image search, on the owning environment.
    SearchEntries,
    /// `filesystem.getMetadata`: size and type of one chosen image, on the owning environment.
    GetMetadata,
    WriteFile,
    StartProjectClone,
    RetryProjectClone,
    /// A stream of the clone list that never ends by itself.
    WatchProjectClones,
    /// A stream of an environment's scheduled tasks that never ends by itself.
    WatchScheduledTasks,
    SetScheduledTaskEnabled,
    RunScheduledTask,
    DeleteScheduledTask,
    UpsertScheduledTask,
    RotateScheduledTaskWebhook,
    ListScheduledTaskWebhookDeliveries,
    GetScheduledTaskWebhookDelivery,
    /// `GET /api/connect/link-state` on this environment's own HTTP route.
    CloudLinkState,
    /// One speech-model HTTP effect (`settings_voice::voice_http`) on this environment.
    VoiceEffect,
    /// `POST /api/connect/preferences` on this environment's own HTTP route.
    CloudLinkPreferences,
    /// Clerk and relay link or relink. The payload's `managedTunnelsEnabled` is the
    /// environment's current tunnel intent, which a publish change must not replace.
    CloudEnvironmentLink,
    CloudEnvironmentUnlink,
    PullRequestsList,
    PullRequestsListStats,
    PullRequestsFilterOptions,
    PullRequestsSummary,
    PullRequestsRouting,
    PullRequestsStack,
    PullRequestsLinkedThreads,
    PullRequestsDetail,
    /// `POST /api/pull-requests/diff`, the scoped HTTP read behind the Code tab.
    PullRequestsDiff,
    PullRequestsActivity,
    PullRequestsChecks,
    PullRequestsChangeBreakdown,
    PullRequestsInvalidate,
    PullRequestsRunAction,
    PullRequestsComment,
    GetArchivedShellSnapshot,
    IssuesDetail,
    IssuesList,
    /// `agentSessions.scan`, the web onboarding scan of per-project candidates.
    AgentSessionsScan,
    /// `agentSessions.import`, importing one candidate's sessions.
    AgentSessionsImport,
}

pub type ActionSender = async_channel::Sender<Action>;
pub type ActionReceiver = async_channel::Receiver<Action>;

impl Action {
    fn describe(&self) -> &'static str {
        match self {
            Self::SetProjectPinned { pinned: true, .. } => "pin project",
            Self::SetProjectPinned { pinned: false, .. } => "unpin project",
            Self::AddProject { .. } => "add the project",
            Self::LoadBranch { .. } => "load the branch",
            Self::Fetch { .. } => "load the asset",
            Self::VoiceTranscribe { .. } => "transcribe voice input",
            Self::VoiceCloudTranscribe { .. } => "transcribe voice input",
            Self::VoiceStream { .. } => "stream voice input",
            Self::SelectThread(_) => "open the thread",
            Self::WatchThread { watch: true, .. } => "watch the thread",
            Self::WatchThread { watch: false, .. } => "stop watching the thread",
            Self::SubscribeThread { .. } => "open the thread in another window",
            Self::ViewBrowserPreview { .. } => "view the browser preview",
            #[cfg(unix)]
            Self::ViewTunneledPreview { .. } => "open a private browser preview",
            Self::ViewDevicePreview { .. } => "view the device preview",
            Self::FetchHtmlSource { .. } => "load HTML source",
            Self::FetchHtmlArtifact { .. } => "load the HTML preview",
            Self::WatchVcs(_) => "watch the version control status",
            Self::LoadDiff { .. } => "load the diff",
            Self::OpenInEditor { .. } => "open in the editor",
            Self::AttachTerminals(_) => "attach the terminals",
            Self::TerminalWrite { .. } => "write to the terminal",
            Self::TerminalResize { .. } => "resize the terminal",
            Self::TerminalClose { .. } => "close the terminal",
            Self::Upload { .. } => "upload the attachment",
            Self::Call { call, .. } => call.describe(),
            Self::AccessMutation { .. } => "update sharing and access",
            Self::PairRouteDirect { .. } => "pair the route directly",
            Self::CompleteMcpSignIn { .. } => "finish the MCP sign-in",
            Self::OpenRouterSignIn { .. } => "sign in with OpenRouter",
            Self::EndCall { .. } => "end the request",
        }
    }
}

impl Call {
    fn describe(self) -> &'static str {
        match self {
            Self::ListRefs => "list the refs",
            Self::SwitchRef => "switch the ref",
            Self::CreateRef => "create the ref",
            Self::Pull => "pull",
            Self::RefreshStatus => "refresh the status",
            Self::LaunchThread => "start the thread",
            Self::DispatchCommand => "send the command",
            Self::OpenProjectCoordinator => "open the project conversation",
            Self::UpdateSettings => "update the settings",
            Self::GetNpmRelease => "check releases",
            Self::UpdateServer => "update the server",
            Self::UpdateServerWithProgress => "update the server",
            Self::McpGatewayServers => "load the MCP servers",
            Self::McpGatewaySignInStart => "start the MCP sign-in",
            Self::McpGatewaySignOut => "sign out of the MCP server",
            Self::ToolsAgentMcpServers => "read the agents' MCP servers",
            Self::ClearBrowserProfile => "clear the browser profile",
            Self::UpsertKeybinding => "save the keybinding",
            Self::RemoveKeybinding => "remove the keybinding",
            Self::ProjectsMutate => "update the project",
            Self::WorkspaceListFolders => "list the project's folders",
            Self::WorkspaceScanFolders => "scan the project folders",
            Self::WorkspaceLayoutCommands => "load the worktree layout commands",
            Self::WorkspaceApproveLayoutCommands => "update the worktree layout approval",
            Self::FilesystemBrowse => "browse the folders",
            Self::RunStackedAction => "run the action",
            Self::CreateUploadUrl => "prepare the upload",
            Self::CreateAssetUrl => "load the project icon",
            Self::DeleteAttachment => "delete the attachment",
            Self::GetUsageSummary => "load usage",
            Self::RefreshUsageRates => "refresh usage rates",
            Self::RefreshProviders => "refresh the provider limits",
            Self::UpdateProvider => "update the provider",
            Self::AcceptUrlAuth => "continue provider authentication",
            Self::ListAcpSessions => "list the ACP sessions",
            Self::ImportAcpSession => "import the ACP session",
            Self::DeleteAcpSession => "delete the ACP session",
            Self::ListAcpProviders => "list the ACP providers",
            Self::SetAcpProvider => "configure the ACP provider",
            Self::DisableAcpProvider => "disable the ACP provider",
            Self::LogoutAcpRegistry => "sign out of the ACP agent",
            Self::SearchAcpRegistry => "search the ACP Registry",
            Self::PrepareAcpRegistryAgent => "prepare the ACP Registry agent",
            Self::ProviderAuthSubscribe => "watch provider authentication",
            Self::ProviderAuthStart => "start provider authentication",
            Self::ProviderAuthRespond => "answer provider authentication",
            Self::ProviderAuthComplete => "complete provider authentication",
            Self::ProviderAuthCancel => "cancel provider authentication",
            Self::ProviderAuthLogout => "sign out of the provider",
            Self::ProviderAuthRemoveMethod => "remove the saved account connection",
            Self::ChatGptReconnectProfile => "prepare the ChatGPT account handoff",
            Self::ChatGptImportProfile => "import the ChatGPT account",
            Self::ChatGptHandoffSubscribe => "continue ChatGPT sign-in on the primary environment",
            Self::ProviderInstallSubscribe => "watch the provider runtime",
            Self::ProviderInstallStart => "install the provider runtime",
            Self::ProviderInstallCancel => "cancel the runtime installation",
            Self::ProviderInstallRemove => "remove the provider runtime",
            Self::ConsumeResetCredit => "use the reset credit",
            Self::DeviceList => "load the devices",
            Self::SubscribeDeviceState => "watch the devices",
            Self::DeviceConfigure => "update the device settings",
            Self::DeviceTestHost => "test the connection",
            Self::CheckOtlpEndpoint => "test the OTLP endpoint",
            Self::DeviceEasAccount => "check the Expo account",
            Self::DeviceSimlockIdentity => "check the Simlock token",
            Self::DiscoverSourceControl => "scan the server environment",
            Self::SourceControlSignInStart => "start the GitHub App sign-in",
            Self::SourceControlSignInWait => "wait for the GitHub App sign-in",
            Self::SourceControlSignInCancel => "cancel the GitHub App sign-in",
            Self::PublishRepository => "publish the repository",
            Self::IssueTrackersList => "load the issue trackers",
            Self::IssueTrackersConnect => "save the issue tracker account",
            Self::IssueTrackersBindProject => "bind the project's issue tracker",
            Self::CheckSecretSource => "check the secret",
            Self::ListTextGeneratorModels => "list the text generator models",
            Self::ListOnePasswordAccounts => "list the 1Password accounts",
            Self::GetConfig => "load the server settings",
            Self::GetStorageCleanupReport => "load the last cleanup run",
            Self::RunStorageCleanup => "run storage cleanup",
            Self::GetDatabaseStorage => "load the database storage",
            Self::ReclaimDatabaseSpace => "reclaim database space",
            Self::GetTraceDiagnostics => "load trace diagnostics",
            Self::GetResourceTelemetryHistory => "load resource history",
            Self::RetryResourceTelemetry => "retry the resource monitor",
            Self::SubscribeResourceTelemetry => "watch resource telemetry",
            Self::GetHostResources => "load machine load",
            Self::SubscribeDiscoveredLocalServers => "watch local servers",
            Self::StopLocalServer => "stop the local server",
            Self::OpenPreview => "open the local server",
            Self::GetProcessDiagnostics => "load process diagnostics",
            Self::GetProcessResourceHistory => "load process resource history",
            Self::SignalProcess => "signal the process",
            Self::GetSandboxInventory => "load sandbox inventory",
            Self::SubscribeAuthAccess => "load authorized clients",
            Self::PeerLinksList => "list linked environments",
            Self::PeerLinksLink => "link the environment",
            Self::PeerLinksUnlink => "forget the linked environment",
            Self::PeerLinksPairLink => "get a pairing code through a linked environment",
            Self::MintPeerLinkCode => "create a pairing code",
            Self::SandboxesList => "load E2B sandboxes",
            Self::SandboxesCreate => "create an E2B sandbox",
            Self::SandboxesListConversations => "load sandbox conversations",
            Self::SandboxesStartConversation => "start a sandbox conversation",
            Self::ListIgnoredFiles => "list the ignored files",
            Self::ReadFile => "read the file",
            Self::SearchEntries => "search project files",
            Self::GetMetadata => "read the file",
            Self::WriteFile => "write the file",
            Self::StartProjectClone => "start the clone",
            Self::RetryProjectClone => "retry the clone",
            Self::WatchProjectClones => "watch the clones",
            Self::WatchScheduledTasks => "load the scheduled tasks",
            Self::SetScheduledTaskEnabled => "update the scheduled task",
            Self::RunScheduledTask => "run the scheduled task",
            Self::DeleteScheduledTask => "delete the scheduled task",
            Self::UpsertScheduledTask => "save the scheduled task",
            Self::RotateScheduledTaskWebhook => "rotate the webhook URL",
            Self::ListScheduledTaskWebhookDeliveries => "load the webhook deliveries",
            Self::GetScheduledTaskWebhookDelivery => "load the webhook delivery",
            Self::CloudLinkState => "load T3 Connect link state",
            Self::VoiceEffect => "update transcription models",
            Self::CloudLinkPreferences => "update T3 Connect preferences",
            Self::CloudEnvironmentLink => "link the environment to T3 Connect",
            Self::CloudEnvironmentUnlink => "unlink the environment from T3 Connect",
            Self::PullRequestsList => "list the pull requests",
            Self::IssuesList => "list the issues",
            Self::IssuesDetail => "load the issue",
            Self::PullRequestsListStats => "count the pull requests",
            Self::PullRequestsFilterOptions => "load the list filters",
            Self::PullRequestsSummary => "load the pull request",
            Self::PullRequestsRouting => "route the pull request",
            Self::PullRequestsStack => "load the stack",
            Self::PullRequestsLinkedThreads => "load the linked threads",
            Self::PullRequestsDetail => "load the pull request",
            Self::PullRequestsDiff => "load the pull request files",
            Self::PullRequestsActivity => "load the activity",
            Self::PullRequestsChecks => "load the checks",
            Self::PullRequestsChangeBreakdown => "load the changed files",
            Self::PullRequestsInvalidate => "refresh the pull request",
            Self::PullRequestsRunAction => "run the pull request action",
            Self::PullRequestsComment => "post the comment",
            Self::GetArchivedShellSnapshot => "load archived threads",
            Self::AgentSessionsScan => "scan the agent sessions",
            Self::AgentSessionsImport => "import the agent sessions",
        }
    }

    fn request(
        self,
        session: &mut Session,
        payload: &serde_json::Value,
    ) -> Result<(String, String), String> {
        match self {
            Self::ListRefs => session.request::<VcsListRefs>(payload),
            Self::SwitchRef => session.request::<VcsSwitchRef>(payload),
            Self::CreateRef => session.request::<VcsCreateRef>(payload),
            Self::Pull => session.request::<VcsPull>(payload),
            Self::RefreshStatus => session.request::<VcsRefreshStatus>(payload),
            Self::LaunchThread => session.request::<OrchestrationLaunchThread>(payload),
            Self::DispatchCommand => session.request::<OrchestrationDispatchCommand>(payload),
            Self::OpenProjectCoordinator => {
                session.request::<OrchestrationOpenProjectCoordinator>(payload)
            }
            Self::UpdateSettings => session.request::<ServerUpdateSettings>(payload),
            Self::GetNpmRelease => session.request::<ServerGetNpmRelease>(payload),
            Self::UpdateServer => session.request::<ServerUpdateServer>(payload),
            Self::UpdateServerWithProgress => {
                session.request::<ServerUpdateServerWithProgress>(payload)
            }
            Self::CheckOtlpEndpoint => {
                let payload =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<ServerCheckOtlpEndpoint>(&payload)
            }
            Self::McpGatewayServers => session.request::<McpGatewayServers>(payload),
            Self::McpGatewaySignInStart => {
                let payload: McpGatewayServerInput =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<McpGatewaySignInStart>(&payload)
            }
            Self::McpGatewaySignOut => {
                let payload: McpGatewayServerInput =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<McpGatewaySignOut>(&payload)
            }
            Self::ToolsAgentMcpServers => session.request::<ToolsAgentMcpServers>(payload),
            Self::ClearBrowserProfile => session.request::<PreviewClearProfile>(payload),
            Self::UpsertKeybinding => session.request::<ServerUpsertKeybinding>(payload),
            Self::RemoveKeybinding => session.request::<ServerRemoveKeybinding>(payload),
            Self::ProjectsMutate => session.request::<ProjectsMutateJson>(payload),
            Self::WorkspaceListFolders => session.request::<WorkspaceListFolders>(payload),
            Self::WorkspaceScanFolders => session.request::<WorkspaceScanFolders>(payload),
            Self::WorkspaceLayoutCommands => session.request::<WorkspaceLayoutCommands>(payload),
            Self::WorkspaceApproveLayoutCommands => {
                session.request::<WorkspaceApproveLayoutCommands>(payload)
            }
            Self::FilesystemBrowse => session.request::<FilesystemBrowse>(payload),
            Self::RunStackedAction => session.request::<GitRunStackedAction>(payload),
            Self::CreateUploadUrl => session.request::<AttachmentsCreateUploadUrl>(payload),
            Self::CreateAssetUrl => session.request::<AssetsCreateUrl>(payload),
            Self::DeleteAttachment => session.request::<AttachmentsDelete>(payload),
            Self::GetUsageSummary => session.request::<ServerGetUsageSummary>(payload),
            Self::RefreshUsageRates => session.request::<ServerRefreshUsageRates>(payload),
            Self::RefreshProviders => session.request::<ServerRefreshProviders>(payload),
            Self::UpdateProvider => session.request::<ServerUpdateProvider>(payload),
            Self::AcceptUrlAuth => session.request::<ServerAcceptAcpRegistryUrlAuth>(payload),
            Self::ListAcpSessions => session.request::<ServerListAcpRegistrySessions>(payload),
            Self::ImportAcpSession => session.request::<ServerImportAcpRegistrySession>(payload),
            Self::DeleteAcpSession => session.request::<ServerDeleteAcpRegistrySession>(payload),
            Self::ListAcpProviders => session.request::<ServerListAcpRegistryProviders>(payload),
            Self::SetAcpProvider => session.request::<ServerSetAcpRegistryProvider>(payload),
            Self::DisableAcpProvider => {
                session.request::<ServerDisableAcpRegistryProvider>(payload)
            }
            Self::LogoutAcpRegistry => session.request::<ServerLogoutAcpRegistry>(payload),
            Self::SearchAcpRegistry => session.request::<ServerSearchAcpRegistry>(payload),
            Self::PrepareAcpRegistryAgent => {
                session.request::<ServerPrepareAcpRegistryAgent>(payload)
            }
            Self::ProviderAuthSubscribe => session.request::<ProviderAuthSubscribe>(payload),
            Self::ProviderAuthStart => session.request::<ProviderAuthStart>(payload),
            Self::ProviderAuthRespond => session.request::<ProviderAuthRespond>(payload),
            Self::ProviderAuthComplete => session.request::<ProviderAuthComplete>(payload),
            Self::ProviderAuthCancel => session.request::<ProviderAuthCancel>(payload),
            Self::ProviderAuthLogout => session.request::<ProviderAuthLogout>(payload),
            Self::ProviderAuthRemoveMethod => session.request::<ProviderAuthRemoveMethod>(payload),
            Self::ChatGptReconnectProfile => session.request::<ChatGptReconnectProfile>(payload),
            Self::ChatGptImportProfile => session.request::<ChatGptImportProfile>(payload),
            Self::ChatGptHandoffSubscribe => session.request::<ChatGptHandoffSubscribe>(payload),
            Self::ProviderInstallSubscribe => session.request::<ProviderInstallSubscribe>(payload),
            Self::ProviderInstallStart => session.request::<ProviderInstallStart>(payload),
            Self::ProviderInstallCancel => session.request::<ProviderInstallCancel>(payload),
            Self::ProviderInstallRemove => session.request::<ProviderInstallRemove>(payload),
            Self::ConsumeResetCredit => session.request::<ProviderConsumeResetCredit>(payload),
            Self::DeviceList => session.request::<DeviceList>(payload),
            Self::SubscribeDeviceState => session.request::<SubscribeDeviceState>(payload),
            Self::DeviceConfigure => session.request::<DeviceConfigure>(payload),
            Self::DeviceTestHost => session.request::<DeviceTestHost>(payload),
            Self::DeviceEasAccount => session.request::<DeviceEasAccount>(payload),
            Self::DeviceSimlockIdentity => session.request::<DeviceSimlockIdentity>(payload),
            Self::DiscoverSourceControl => session.request::<ServerDiscoverSourceControl>(payload),
            Self::SourceControlSignInStart => {
                let payload =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<crate::rpc::SourceControlSignInStart>(&payload)
            }
            Self::SourceControlSignInWait => {
                let payload =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<crate::rpc::SourceControlSignInWait>(&payload)
            }
            Self::SourceControlSignInCancel => {
                let payload =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<crate::rpc::SourceControlSignInCancel>(&payload)
            }
            Self::PublishRepository => session.request::<SourceControlPublishRepository>(payload),
            Self::IssueTrackersList => {
                let payload =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<IssueTrackersList>(&payload)
            }
            Self::IssueTrackersConnect => {
                let payload =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<IssueTrackersConnect>(&payload)
            }
            Self::IssueTrackersBindProject => {
                let payload =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<IssueTrackersBindProject>(&payload)
            }
            Self::CheckSecretSource => session.request::<ServerCheckSecretSource>(payload),
            Self::ListTextGeneratorModels => {
                session.request::<ServerListTextGeneratorModels>(payload)
            }
            Self::ListOnePasswordAccounts => {
                session.request::<ServerListOnePasswordAccounts>(payload)
            }
            Self::GetConfig => session.request::<ServerGetConfig>(payload),
            Self::GetStorageCleanupReport => {
                session.request::<ServerGetStorageCleanupReport>(payload)
            }
            Self::RunStorageCleanup => session.request::<ServerRunStorageCleanup>(payload),
            Self::GetDatabaseStorage => session.request::<ServerGetDatabaseStorage>(payload),
            Self::ReclaimDatabaseSpace => session.request::<ServerReclaimDatabaseSpace>(payload),
            Self::GetTraceDiagnostics => {
                session.request::<crate::rpc::ServerGetTraceDiagnostics>(payload)
            }
            Self::GetResourceTelemetryHistory => {
                session.request::<ServerGetResourceTelemetryHistory>(payload)
            }
            Self::RetryResourceTelemetry => {
                session.request::<ServerRetryResourceTelemetry>(payload)
            }
            Self::SubscribeResourceTelemetry => {
                session.request::<SubscribeResourceTelemetry>(payload)
            }
            Self::GetHostResources => session.request::<ServerGetHostResources>(payload),
            Self::SubscribeDiscoveredLocalServers => {
                session.request::<SubscribeDiscoveredLocalServers>(payload)
            }
            Self::StopLocalServer => session.request::<PreviewStopLocalServer>(payload),
            Self::OpenPreview => session.request::<PreviewOpen>(payload),
            Self::GetProcessDiagnostics => {
                session.request::<crate::rpc::ServerGetProcessDiagnostics>(payload)
            }
            Self::GetProcessResourceHistory => {
                session.request::<crate::rpc::ServerGetProcessResourceHistory>(payload)
            }
            Self::SignalProcess => session.request::<ServerSignalProcess>(payload),
            Self::GetSandboxInventory => {
                session.request::<crate::rpc::ServerGetSandboxInventory>(payload)
            }
            Self::SubscribeAuthAccess => {
                session.request::<crate::rpc::SubscribeAuthAccess>(payload)
            }
            Self::PeerLinksList => session.request::<crate::rpc::PeerLinksList>(payload),
            Self::PeerLinksLink => session.request::<crate::rpc::PeerLinksLink>(payload),
            Self::PeerLinksUnlink => session.request::<crate::rpc::PeerLinksUnlink>(payload),
            Self::PeerLinksPairLink => session.request::<crate::rpc::PeerLinksPairLink>(payload),
            Self::MintPeerLinkCode => Err("the pairing-code mint is an HTTP request".to_owned()),
            Self::SandboxesList => session.request::<SandboxesList>(payload),
            Self::SandboxesCreate => session.request::<SandboxesCreate>(payload),
            Self::SandboxesListConversations => {
                session.request::<SandboxesListConversations>(payload)
            }
            Self::SandboxesStartConversation => {
                session.request::<SandboxesStartConversation>(payload)
            }
            Self::ListIgnoredFiles => session.request::<ProjectsListIgnoredFiles>(payload),
            Self::ReadFile => session.request::<ProjectsReadFile>(payload),
            Self::SearchEntries => session.request::<ProjectsSearchEntries>(payload),
            Self::GetMetadata => session.request::<FilesystemGetMetadata>(payload),
            Self::WriteFile => session.request::<ProjectsWriteFile>(payload),
            Self::StartProjectClone => session.request::<ProjectCloneStart>(payload),
            Self::RetryProjectClone => session.request::<ProjectCloneRetry>(payload),
            Self::WatchProjectClones => session.request::<SubscribeProjectClones>(payload),
            Self::WatchScheduledTasks => session.request::<SubscribeScheduledTasks>(payload),
            Self::SetScheduledTaskEnabled => session.request::<ScheduledTasksSetEnabled>(payload),
            Self::RunScheduledTask => session.request::<ScheduledTasksRunNow>(payload),
            Self::DeleteScheduledTask => session.request::<ScheduledTasksDelete>(payload),
            Self::UpsertScheduledTask => session.request::<ScheduledTasksUpsert>(payload),
            Self::RotateScheduledTaskWebhook => {
                session.request::<ScheduledTasksRotateWebhookToken>(payload)
            }
            Self::ListScheduledTaskWebhookDeliveries => {
                session.request::<ScheduledTasksListWebhookDeliveries>(payload)
            }
            Self::GetScheduledTaskWebhookDelivery => {
                session.request::<ScheduledTasksGetWebhookDelivery>(payload)
            }
            Self::CloudLinkState => Err("the cloud link state is an HTTP request".to_owned()),
            Self::VoiceEffect => Err("transcription models are an HTTP request".to_owned()),
            Self::CloudLinkPreferences => {
                Err("the cloud link preferences are an HTTP request".to_owned())
            }
            Self::CloudEnvironmentLink | Self::CloudEnvironmentUnlink => {
                Err("environment linking is an HTTP and relay request".to_owned())
            }
            Self::PullRequestsList => session.request::<PullRequestsList>(payload),
            Self::IssuesList => session.request::<IssuesList>(payload),
            Self::IssuesDetail => session.request::<IssuesDetail>(payload),
            Self::PullRequestsListStats => session.request::<PullRequestsListStats>(payload),
            Self::PullRequestsFilterOptions => {
                session.request::<PullRequestsFilterOptions>(payload)
            }
            Self::PullRequestsSummary => session.request::<PullRequestsSummary>(payload),
            Self::PullRequestsRouting => session.request::<PullRequestsRouting>(payload),
            Self::PullRequestsStack => session.request::<PullRequestsStack>(payload),
            Self::PullRequestsLinkedThreads => {
                session.request::<PullRequestsLinkedThreads>(payload)
            }
            Self::PullRequestsDetail => session.request::<PullRequestsDetail>(payload),
            Self::PullRequestsDiff => Err("the pull request diff is an HTTP request".to_owned()),
            Self::PullRequestsActivity => session.request::<PullRequestsActivity>(payload),
            Self::PullRequestsChecks => session.request::<PullRequestsChecks>(payload),
            Self::PullRequestsChangeBreakdown => {
                session.request::<PullRequestsChangeBreakdown>(payload)
            }
            Self::PullRequestsInvalidate => session.request::<PullRequestsInvalidate>(payload),
            Self::PullRequestsRunAction => session.request::<PullRequestsRunAction>(payload),
            Self::PullRequestsComment => session.request::<PullRequestsComment>(payload),
            Self::GetArchivedShellSnapshot => {
                let payload =
                    serde_json::from_value(payload.clone()).map_err(|error| error.to_string())?;
                session.request::<crate::rpc::OrchestrationGetArchivedShellSnapshot>(&payload)
            }
            Self::AgentSessionsScan => session.request::<AgentSessionsScan>(payload),
            Self::AgentSessionsImport => session.request::<AgentSessionsImport>(payload),
        }
    }

    /// Whether the reply belongs to the linked-environments surfaces, which need the typed
    /// PeerLinkError that a plain `Status::Call` message would lose.
    fn is_peer_link(self) -> bool {
        matches!(
            self,
            Self::PeerLinksList
                | Self::PeerLinksLink
                | Self::PeerLinksUnlink
                | Self::PeerLinksPairLink
        )
    }
}

/// The MCP gateway's Tools-scoped RPCs over one environment's connection. Constructing this with
/// the selected environment's sender is the scope authority: no call falls back to the primary
/// connection, and its tokens stay in the Tools range so `Status::Call` reaches the Tools panel.
#[derive(Clone)]
pub struct McpGatewayRpc {
    actions: ActionSender,
}

impl From<ActionSender> for McpGatewayRpc {
    fn from(actions: ActionSender) -> Self {
        Self::new(actions)
    }
}

impl McpGatewayRpc {
    pub fn new(actions: ActionSender) -> Self {
        Self { actions }
    }

    pub fn start(&self, server: &str) -> Result<u64, String> {
        self.send(
            Call::McpGatewaySignInStart,
            serde_json::json!({ "server": server }),
        )
    }

    pub fn complete(&self, server: &str, callback_url: &str) -> Result<u64, String> {
        let token = crate::settings_tools::next_token();
        self.actions
            .try_send(Action::CompleteMcpSignIn {
                token,
                input: McpGatewaySignInCompleteInput {
                    server: server.to_owned(),
                    callback_url: callback_url.to_owned(),
                },
            })
            .map_err(|_| "The environment's connection is unavailable.".to_owned())?;
        Ok(token)
    }

    pub fn sign_out(&self, server: &str) -> Result<u64, String> {
        self.send(
            Call::McpGatewaySignOut,
            serde_json::json!({ "server": server }),
        )
    }

    pub fn cancel(&self, token: u64) {
        let _ = self.actions.try_send(Action::EndCall { token });
    }

    fn send(&self, call: Call, payload: serde_json::Value) -> Result<u64, String> {
        let token = crate::settings_tools::next_token();
        self.actions
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .map_err(|_| "The environment's connection is unavailable.".to_owned())?;
        Ok(token)
    }
}

fn pin_mutation(project_id: &str, pinned: bool, command_id: String) -> ProjectMutation {
    ProjectMutation::Variant1 {
        archived: None,
        auto_pull: None,
        command_id,
        default_model_selection: None,
        default_thread_env_mode: None,
        favicon_path: None,
        pinned: Some(pinned),
        project_icon: None,
        project_id: project_id.to_owned(),
        scripts: None,
        title: None,
        track_folders: None,
        tracked_folders: None,
        type_: ProjectMutationType::ProjectUpdate,
        untrack_folders: None,
        workspace_root: None,
    }
}

fn create_mutation(
    project_id: &str,
    title: &str,
    workspace_root: &str,
    command_id: String,
) -> ProjectMutation {
    ProjectMutation::Variant0 {
        command_id,
        // The web's add project flow creates a folder that is missing.
        create_workspace_root_if_missing: Some(true),
        default_model_selection: None,
        project_id: project_id.to_owned(),
        scripts: None,
        title: title.to_owned(),
        tracked_folders: None,
        type_: ProjectMutationCreateType::ProjectCreate,
        workspace_root: workspace_root.to_owned(),
    }
}

fn refs_query(root: &str) -> serde_json::Value {
    serde_json::json!({"cwd": root, "refKind": "local", "limit": strip::REFS_LIMIT})
}

/// Doubling delay between attempts, capped (Electron restarts the backend the same way).
pub struct Backoff {
    next: Duration,
}

impl Backoff {
    const INITIAL: Duration = Duration::from_millis(500);
    const MAX: Duration = Duration::from_secs(10);

    pub fn new() -> Self {
        Self {
            next: Self::INITIAL,
        }
    }

    pub fn reset(&mut self) {
        self.next = Self::INITIAL;
    }

    pub fn next_delay(&mut self) -> Duration {
        let delay = self.next;
        self.next = (self.next * 2).min(Self::MAX);
        delay
    }
}

fn socket_url(http_base: &str, ticket: &str) -> Result<reqwest::Url, String> {
    socket_url_with(http_base, ticket, "direct")
}

/// `base` may be an http(s) or ws(s) origin; the RPC socket lives at its `/ws` path.
fn socket_url_with(
    base: &str,
    ticket: &str,
    connection_method: &str,
) -> Result<reqwest::Url, String> {
    let ws_base = [
        ("https://", "wss://"),
        ("http://", "ws://"),
        ("wss://", "wss://"),
        ("ws://", "ws://"),
    ]
    .iter()
    .find_map(|(from, to)| base.strip_prefix(from).map(|rest| format!("{to}{rest}")))
    .ok_or_else(|| format!("unsupported server URL: {base}"))?;
    let trimmed = ws_base.trim_end_matches('/');
    let endpoint = match reqwest::Url::parse(trimmed) {
        Ok(url) if url.path() != "/" && !url.path().is_empty() => trimmed.to_owned(),
        _ => format!("{trimmed}/ws"),
    };
    reqwest::Url::parse_with_params(
        &endpoint,
        [
            ("orchestrationProtocol", ORCHESTRATION_PROTOCOL_VERSION),
            ("wsTicket", ticket),
            ("clientSurface", "desktop"),
            ("clientDeviceType", "desktop"),
            ("clientAppVersion", env!("CARGO_PKG_VERSION")),
            ("connectionMethod", connection_method),
            (
                "clientCapabilities",
                "settingsSecretReferences,httpUsageLimitSources",
            ),
        ],
    )
    .map_err(|error| error.to_string())
}

/// Why a connection stopped retrying on its current route.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// The server answered 401 to a saved session (revoked or expired); pairing again is the fix.
    SessionRejected,
    /// The saved route was removed or another route became preferred; the follower chooses again.
    RouteUnavailable,
    /// The direct transport failed and a T3 Connect fallback is available.
    DirectTransportLost,
}

pub(crate) struct LinkedRoute<'a> {
    pub route: crate::routes::Route,
    pub account: &'a crate::cloud::Cloud,
    pub direct_expires_at_ms: Option<u64>,
}

/// Connects and stays connected until cancelled, reporting through `status`. A saved
/// (`Credential::Bearer`) session that the server rejects ends it instead of retrying forever.
pub async fn run(
    http_base: &str,
    credential: &Credential,
    environment: &Environment,
    linked: Option<LinkedRoute<'_>>,
    actions: &ActionReceiver,
    status: &StatusSender,
) -> Ended {
    let client = auth::http_client();
    let uploader = Uploader::new(client.clone(), http_base);
    let fetcher = Fetcher::new(http_base);
    let mut bearer: Option<String> = None;
    // Outlives a socket: a reconnect subscribes to the thread again.
    let mut selected: Option<String> = None;
    let mut subscriptions: HashMap<u64, String> = HashMap::new();
    let mut watched: Option<String> = None;
    let mut terminal: Vec<Target> = Vec::new();
    let mut backoff = Backoff::new();
    let retry = retry_signal(&environment.id);
    let reconnect = reconnect_signal(&environment.id);
    let route = linked.as_ref().map(|linked| linked.route);
    let route_order = route.map(|_| crate::environment_prefs::load().route_order(&environment.id));
    let may_fall_back = || {
        linked.as_ref().is_some_and(|linked| {
            linked.route == crate::routes::Route::Direct
                && crate::environments::has_relay_fallback(
                    &environment.id,
                    linked.account.subscribe().borrow().signed_in,
                )
        })
    };
    loop {
        let generation = permissions::next_connection_generation();
        publish(status, Status::Connecting);
        // Scope state belongs to this socket. A reconnect starts unknown until
        // this environment's authenticated session answers again.
        publish(
            status,
            Status::Permissions {
                environment_id: environment.id.clone(),
                generation,
                state: PermissionState::Unknown,
            },
        );
        let attempt = connect(&client, http_base, credential, &mut bearer);
        let connected = if may_fall_back() {
            tokio::time::timeout(crate::routes::DIRECT_TIMEOUT, attempt)
                .await
                .unwrap_or_else(|_| {
                    Err(ConnectError::Failed(
                        "the direct connection timed out".into(),
                    ))
                })
        } else {
            attempt.await
        };
        let failure = match connected {
            Ok(socket) => {
                publish(
                    status,
                    Status::Connected {
                        label: environment.label.clone(),
                        machine: environment.machine,
                        can_pin: environment.project_organization,
                        environment_id: environment.id.clone(),
                        shell: None,
                    },
                );
                backoff.reset();
                let auth = ConnectionAuth::for_connection(credential, &bearer);
                let environment_http = auth.as_ref().map(|auth| EnvironmentHttp {
                    client: client.clone(),
                    base: http_base.to_owned(),
                    auth: auth.clone(),
                });
                let socket = serve(
                    socket,
                    environment,
                    (&uploader, &fetcher),
                    actions,
                    (
                        &mut selected,
                        &mut subscriptions,
                        &mut watched,
                        &mut terminal,
                    ),
                    (environment_http, route.is_none()),
                    status,
                );
                let session = async {
                    tokio::pin!(socket);
                    if let Some(auth) = auth {
                        tokio::select! {
                            failure = &mut socket => return failure,
                            () = permissions::follow(&client, http_base, &auth, &environment.id, generation, status) => {}
                        }
                    }
                    socket.await
                };
                // A newly paired route can replace the socket even after permissions resolve.
                let failure = tokio::select! {
                    failure = session => failure,
                    () = reconnect.notified() => return Ended::RouteUnavailable,
                };
                PreviewWatches::publish(&environment.id, preview::Update::BrowserReset, status);
                crate::server_maintenance::on_transport_loss(&environment.id, &failure);
                // The requests died with the socket.
                publish(
                    status,
                    Status::SlowRequests {
                        label: environment.label.clone(),
                        requests: Vec::new(),
                    },
                );
                failure
            }
            Err(ConnectError::SessionRejected) => return Ended::SessionRejected,
            Err(ConnectError::Failed(message)) => message,
        };
        publish(status, Status::Failed(format!("Reconnecting: {failure}")));
        if let Some(route) = route {
            let prefs = crate::environment_prefs::load();
            let preferred = prefs.route_order(&environment.id);
            let no_longer_preferred = route_order.as_ref() != Some(&preferred)
                && preferred.first().is_some_and(|first| first != route.id());
            if !prefs.route_visible(&environment.id, route.id()) || no_longer_preferred {
                return Ended::RouteUnavailable;
            }
            if may_fall_back() {
                return Ended::DirectTransportLost;
            }
        }
        tokio::select! {
            _ = sleep(backoff.next_delay()) => {}
            _ = retry.notified() => {}
            _ = reconnect.notified() => return Ended::RouteUnavailable,
        }
        // The follower owns renewable pairings. Re-open there before minting
        // another ticket with an expired access token.
        if route == Some(crate::routes::Route::Direct)
            && crate::environments::renewal_due(
                linked.as_ref().and_then(|link| link.direct_expires_at_ms),
            )
        {
            return Ended::RouteUnavailable;
        }
    }
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[derive(Clone)]
struct EnvironmentHttp {
    client: reqwest::Client,
    base: String,
    auth: ConnectionAuth,
}

impl EnvironmentHttp {
    fn start(&self, token: u64, mutation: AccessMutation, status: &StatusSender) {
        let http = self.clone();
        let status = status.clone();
        tokio::spawn(async move {
            let request = async {
                let response = http
                    .auth
                    .post_json(
                        &http.client,
                        &http.base,
                        mutation.path(),
                        mutation.payload().as_ref(),
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                let status = response.status();
                let value = response.json::<serde_json::Value>().await.ok();
                if !status.is_success() {
                    let message = value
                        .as_ref()
                        .and_then(|value| {
                            value
                                .get("message")
                                .or_else(|| value.get("reason"))
                                .and_then(serde_json::Value::as_str)
                        })
                        .filter(|message| !message.is_empty())
                        .unwrap_or("The access request was refused.");
                    return Err(format!("{message} (HTTP {status})"));
                }
                mutation.result(value.unwrap_or(serde_json::Value::Null))
            };
            let result = tokio::time::timeout(Duration::from_secs(8), request)
                .await
                .unwrap_or_else(|_| Err("The access request timed out.".to_owned()));
            publish(&status, Status::AccessMutation { token, result });
        });
    }

    /// `POST /api/connect/preferences` with this environment's own credentials.
    fn start_cloud_preferences(
        &self,
        token: u64,
        payload: serde_json::Value,
        status: &StatusSender,
    ) {
        let http = self.clone();
        let status = status.clone();
        tokio::spawn(async move {
            let request = async {
                let response = http
                    .auth
                    .post_json(
                        &http.client,
                        &http.base,
                        "/api/connect/preferences",
                        Some(&payload),
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                let status = response.status();
                let value = response.json::<serde_json::Value>().await.ok();
                if !status.is_success() {
                    let message = value
                        .as_ref()
                        .and_then(|value| {
                            value
                                .get("message")
                                .or_else(|| value.get("reason"))
                                .or_else(|| value.get("detail"))
                                .and_then(serde_json::Value::as_str)
                        })
                        .filter(|message| !message.is_empty())
                        .unwrap_or("The T3 Connect preferences request was refused.");
                    return Err(format!("{message} (HTTP {status})"));
                }
                Ok(value.unwrap_or(serde_json::Value::Null))
            };
            let event = match tokio::time::timeout(Duration::from_secs(8), request).await {
                Ok(Ok(value)) => CallEvent::Done(value),
                Ok(Err(message)) => CallEvent::Failed(message),
                Err(_) => {
                    CallEvent::Failed("The T3 Connect preferences request timed out.".to_owned())
                }
            };
            publish(&status, Status::Call { token, event });
        });
    }

    /// Clerk challenge, environment proof, relay link, then relay config on this environment.
    fn start_cloud_environment_link(
        &self,
        token: u64,
        managed_tunnels: bool,
        environment_id: String,
        status: &StatusSender,
    ) {
        let http = self.clone();
        let status = status.clone();
        tokio::spawn(async move {
            let event =
                match link_environment_for_publish(&http, managed_tunnels, &environment_id).await {
                    Ok(()) => CallEvent::Done(serde_json::json!({ "ok": true })),
                    Err(message) => CallEvent::Failed(message),
                };
            publish(&status, Status::Call { token, event });
        });
    }

    fn start_cloud_environment_unlink(
        &self,
        token: u64,
        environment_id: String,
        status: &StatusSender,
    ) {
        let http = self.clone();
        let status = status.clone();
        tokio::spawn(async move {
            let event = match unlink_environment_for_publish(&http, &environment_id).await {
                Ok(()) => CallEvent::Done(serde_json::json!({ "ok": true })),
                Err(message) => CallEvent::Failed(message),
            };
            publish(&status, Status::Call { token, event });
        });
    }

    /// Mint a one-use peer-link pairing code with this environment's own session. The reply is
    /// a credential and stays out of logs and the Debug output of the request.
    fn start_peer_link_mint(&self, token: u64, access: PeerLinkAccess, status: &StatusSender) {
        let http = self.clone();
        let status = status.clone();
        tokio::spawn(async move {
            let request = async {
                let payload = crate::settings_links::mint_payload(access);
                let response = http
                    .auth
                    .post_json(
                        &http.client,
                        &http.base,
                        "/api/auth/pairing-token",
                        Some(&payload),
                    )
                    .await
                    .map_err(|_| {
                        "Could not contact the environment to create a pairing code.".to_owned()
                    })?;
                let status = response.status();
                if !status.is_success() {
                    return Err(format!(
                        "The pairing code could not be created (HTTP {status})."
                    ));
                }
                response
                    .json::<serde_json::Value>()
                    .await
                    .map_err(|_| "The pairing code response could not be read.".to_owned())
            };
            let event = match tokio::time::timeout(Duration::from_secs(8), request).await {
                Ok(Ok(value)) => LinkCallEvent::Done(value),
                Ok(Err(message)) => LinkCallEvent::Failed {
                    message,
                    error: None,
                },
                Err(_) => LinkCallEvent::Failed {
                    message: "The pairing code request timed out.".to_owned(),
                    error: None,
                },
            };
            publish(&status, Status::PeerLinkCall { token, event });
        });
    }
}

/// Pairs a T3 Connect-learned address using a code the live session mints and binds to this
/// device's key. The code is redeemed as a DPoP session for the direct address.
async fn pair_route_direct(
    http: &EnvironmentHttp,
    store: Option<std::sync::Arc<dyn crate::credentials::CredentialStore>>,
    environment_id: &str,
    route_id: &str,
    url: &str,
) -> Result<serde_json::Value, String> {
    pair_route_direct_with_key(
        http,
        store,
        environment_id,
        route_id,
        url,
        crate::cloud::device_key(),
    )
    .await
}

async fn pair_route_direct_with_key(
    http: &EnvironmentHttp,
    store: Option<std::sync::Arc<dyn crate::credentials::CredentialStore>>,
    environment_id: &str,
    route_id: &str,
    url: &str,
    key: std::sync::Arc<crate::dpop::DpopKey>,
) -> Result<serde_json::Value, String> {
    let store = store.ok_or_else(|| "This app cannot save the direct pairing.".to_owned())?;
    let payload = serde_json::json!({ "bindToSessionKey": true });
    let mint = async {
        let response = http
            .auth
            .post_json(
                &http.client,
                &http.base,
                "/api/auth/pairing-token",
                Some(&payload),
            )
            .await
            .map_err(|_| "The environment could not issue a pairing code.".to_owned())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!(
                "The pairing code could not be created (HTTP {status})."
            ));
        }
        response
            .json::<crate::settings_links::MintedPairingCode>()
            .await
            .map_err(|_| "The pairing code response could not be read.".to_owned())
    };
    let minted = tokio::time::timeout(Duration::from_secs(8), mint)
        .await
        .map_err(|_| "The pairing code request timed out.".to_owned())??;
    let revoke = || {
        let http = http.clone();
        let id = minted.id.clone();
        async move {
            let _ = http
                .auth
                .post_json(
                    &http.client,
                    &http.base,
                    "/api/auth/pairing-links/revoke",
                    Some(&serde_json::json!({ "id": id })),
                )
                .await;
        }
    };
    let paired = async {
        let base = crate::add_environment::http_base(url)?;
        let client = auth::http_client();
        let environment = crate::server::fetch_environment(&client, &base)
            .await
            .map_err(|message| format!("Could not reach {base}: {message}"))?;
        if let Some(message) = crate::add_environment::different_machine(
            environment_id,
            &environment.id,
            &environment.label,
        ) {
            return Err(message);
        }
        let token = crate::auth_dpop::exchange_dpop_token(&client, &base, &key, &minted.credential)
            .await
            .map_err(|error| match error {
                AuthError::Rejected(_) => {
                    "The pairing code was rejected. It works only once and expires.".to_owned()
                }
                error => format!("Pairing failed: {error}"),
            })?;
        let now = auth::now_ms();
        let expires_at_ms = token.expires_in_secs.map(|secs| now + secs * 1000);
        let credential = crate::credentials::StoredCredential {
            environment_id: environment.id,
            label: environment.label,
            http_base: base,
            token: String::new(),
            saved_at_ms: now,
            expires_at_ms,
            dpop: Some(crate::credentials::StoredDpop {
                access_token: token.access_token,
                expires_at_ms,
                ws_base: None,
                connection_method: "direct".to_owned(),
            }),
        };
        let to_save = credential.clone();
        tokio::task::spawn_blocking(move || store.save(&to_save))
            .await
            .map_err(|error| error.to_string())??;
        crate::credentials::mark_credential_changed(environment_id);
        if !cfg!(test) {
            environment_prefs::record_direct_pairing(environment_id, route_id);
            environment_prefs::remember_direct_route(environment_id, &credential.http_base);
        }
        crate::connection::reconnect(environment_id);
        Ok(credential)
    }
    .await;
    match paired {
        Ok(credential) => Ok(serde_json::json!({
            "environmentId": credential.environment_id,
            "routeId": route_id,
        })),
        Err(message) => {
            revoke().await;
            Err(message)
        }
    }
}

enum ConnectError {
    SessionRejected,
    Failed(String),
}

impl From<String> for ConnectError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

async fn bearer_socket_url(
    client: &reqwest::Client,
    http_base: &str,
    credential: &Credential,
    bearer: &mut Option<String>,
) -> Result<reqwest::Url, ConnectError> {
    let token = match bearer {
        Some(token) => token.clone(),
        None => {
            let token = auth::exchange_bearer(client, http_base, credential)
                .await
                .map_err(|error| error.to_string())?;
            *bearer = Some(token.clone());
            token
        }
    };
    let ticket = match auth::issue_ws_ticket(client, http_base, &token).await {
        Ok(ticket) => ticket,
        Err(error) => {
            if matches!(error, AuthError::Rejected(_)) {
                *bearer = None;
            }
            let saved = matches!(credential, Credential::Bearer(_));
            if saved && matches!(error, AuthError::Rejected(401)) {
                return Err(ConnectError::SessionRejected);
            }
            return Err(ConnectError::Failed(error.to_string()));
        }
    };
    Ok(socket_url(http_base, &ticket)?)
}

/// A DPoP session's ticket and upgrade proof. A 401 or 403 means the token is spent, which ends
/// the run so the caller can mint a new one.
async fn dpop_socket_url(
    client: &reqwest::Client,
    http_base: &str,
    session: &crate::auth_dpop::DpopSession,
) -> Result<reqwest::Url, ConnectError> {
    let ticket = match crate::auth_dpop::issue_dpop_ws_ticket(
        client,
        http_base,
        &session.key,
        &session.access_token,
    )
    .await
    {
        Ok(ticket) => ticket,
        Err(AuthError::Rejected(_)) => return Err(ConnectError::SessionRejected),
        Err(error) => return Err(ConnectError::Failed(error.to_string())),
    };
    let ws_base = session.ws_base.as_deref().unwrap_or(http_base);
    let mut url = socket_url_with(ws_base, &ticket, session.connection_method)?;
    let proof = crate::auth_dpop::upgrade_proof(&session.key, &url, &ticket)
        .map_err(|error| ConnectError::Failed(error.to_string()))?;
    url.query_pairs_mut().append_pair("dpop", &proof);
    Ok(url)
}

async fn connect(
    client: &reqwest::Client,
    http_base: &str,
    credential: &Credential,
    bearer: &mut Option<String>,
) -> Result<Socket, ConnectError> {
    let url = if let Credential::Dpop(session) = credential {
        dpop_socket_url(client, http_base, session).await?
    } else {
        bearer_socket_url(client, http_base, credential, bearer).await?
    };
    // Browsers cap neither frames nor messages, and shell snapshots outgrow tungstenite's 16 MiB default.
    let config = WebSocketConfig::default()
        .max_frame_size(None)
        .max_message_size(None);
    let (socket, _) =
        tokio_tungstenite::connect_async_with_config(url.as_str(), Some(config), false)
            .await
            .map_err(|error| ConnectError::Failed(error.to_string()))?;
    Ok(socket)
}

/// `readCloudLinkState`: the authenticated environment route also used by the web.
async fn fetch_cloud_link_state(http: &EnvironmentHttp) -> Result<serde_json::Value, String> {
    let request = async {
        http.auth
            .get(&http.client, &http.base, "/api/connect/link-state")
            .await
            .map_err(|_| ())?
            .error_for_status()
            .map_err(|_| ())?
            .json::<serde_json::Value>()
            .await
            .map_err(|_| ())
    };
    match tokio::time::timeout(Duration::from_secs(6), request).await {
        Ok(Ok(value)) => Ok(value),
        _ => Err("Could not read environment cloud link state.".to_owned()),
    }
}

const CLOUD_LINK_TIMEOUT: Duration = Duration::from_secs(60);

struct LinkTarget {
    http_base_url: String,
    ws_base_url: String,
    origin_port: u16,
    provider_kind: &'static str,
}

/// The endpoint the environment signs. The origin is this server's loopback port, and
/// `managed_tunnels` is the tunnel intent already in effect, not a change this publish makes.
fn link_target(http_base: &str, managed_tunnels: bool) -> Result<LinkTarget, String> {
    let http_base_url = http_base.trim_end_matches('/').to_owned();
    let url = reqwest::Url::parse(&http_base_url)
        .map_err(|_| "The environment address could not be used to link T3 Connect.".to_owned())?;
    let ws_base_url = http_base_url
        .strip_prefix("http")
        .map(|rest| format!("ws{rest}"))
        .filter(|ws| ws.starts_with("ws://") || ws.starts_with("wss://"))
        .ok_or_else(|| {
            "The environment address could not be used to link T3 Connect.".to_owned()
        })?;
    let origin_port = url
        .port()
        .unwrap_or(if url.scheme() == "https" { 443 } else { 80 });
    Ok(LinkTarget {
        http_base_url,
        ws_base_url,
        origin_port,
        provider_kind: if managed_tunnels {
            "cloudflare_tunnel"
        } else {
            "manual"
        },
    })
}

fn relay_link_error(error: crate::relay::RelayError) -> String {
    match error {
        crate::relay::RelayError::Rejected(_) => {
            "the T3 Connect session ended; sign in again".to_owned()
        }
        crate::relay::RelayError::Failed(message) => message,
    }
}

async fn post_environment_json(
    http: &EnvironmentHttp,
    path: &str,
    body: Option<&serde_json::Value>,
    fallback: &str,
) -> Result<serde_json::Value, String> {
    let request = async {
        let response = http
            .auth
            .post_json(&http.client, &http.base, path, body)
            .await
            .map_err(|_| fallback.to_owned())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("{fallback} (HTTP {status})"));
        }
        response
            .json::<serde_json::Value>()
            .await
            .map_err(|_| fallback.to_owned())
    };
    match tokio::time::timeout(CLOUD_LINK_TIMEOUT, request).await {
        Ok(result) => result,
        Err(_) => Err(format!("{fallback} The request timed out.")),
    }
}

async fn link_environment_for_publish(
    http: &EnvironmentHttp,
    managed_tunnels: bool,
    environment_id: &str,
) -> Result<(), String> {
    let clerk =
        match tokio::time::timeout(CLOUD_LINK_TIMEOUT, crate::cloud::service().relay_jwt()).await {
            Ok(Ok(Some(token))) => token,
            Ok(Ok(None)) => {
                return Err("Sign in to T3 Connect before enabling this.".to_owned());
            }
            Ok(Err(_)) => return Err("Could not sign in to T3 Connect.".to_owned()),
            Err(_) => return Err("The T3 Connect link request timed out.".to_owned()),
        };
    let relay =
        crate::relay::RelayClient::new(crate::relay::DEFAULT_RELAY_URL, crate::cloud::device_key());
    link_environment_with_relay(http, &relay, &clerk, environment_id, managed_tunnels).await
}

async fn unlink_environment_for_publish(
    http: &EnvironmentHttp,
    environment_id: &str,
) -> Result<(), String> {
    post_environment_json(
        http,
        "/api/connect/unlink",
        None,
        "Could not disconnect the environment from T3 Connect.",
    )
    .await?;
    if let Ok(Ok(Some(clerk_token))) =
        tokio::time::timeout(CLOUD_LINK_TIMEOUT, crate::cloud::service().relay_jwt()).await
    {
        let relay = crate::relay::RelayClient::new(
            crate::relay::DEFAULT_RELAY_URL,
            crate::cloud::device_key(),
        );
        relay
            .unlink_environment(&clerk_token, environment_id)
            .await
            .map_err(|_| {
                "Disconnected here, but T3 Connect did not confirm removal. Check your account."
                    .to_owned()
            })?;
    }
    Ok(())
}

async fn link_environment_with_relay(
    http: &EnvironmentHttp,
    relay: &crate::relay::RelayClient,
    clerk_token: &str,
    environment_id: &str,
    managed_tunnels: bool,
) -> Result<(), String> {
    let target = link_target(&http.base, managed_tunnels)?;
    let challenge = relay
        .create_environment_link_challenge(clerk_token, managed_tunnels)
        .await
        .map_err(relay_link_error)?;
    let proof_body = serde_json::json!({
        "challenge": challenge,
        "relayIssuer": relay.relay_url(),
        "endpoint": {
            "httpBaseUrl": target.http_base_url,
            "wsBaseUrl": target.ws_base_url,
            "providerKind": target.provider_kind,
        },
        "origin": {
            "localHttpHost": "127.0.0.1",
            "localHttpPort": target.origin_port,
        },
    });
    let proof = post_environment_json(
        http,
        "/api/connect/link-proof",
        Some(&proof_body),
        "Could not obtain environment link proof.",
    )
    .await?;
    let proof = proof
        .as_str()
        .filter(|proof| !proof.is_empty())
        .ok_or_else(|| "Could not obtain environment link proof.".to_owned())?;
    let link = relay
        .link_environment(clerk_token, proof, managed_tunnels)
        .await
        .map_err(relay_link_error)?;
    if link.environment_id != environment_id {
        return Err("Relay returned credentials for a different environment.".to_owned());
    }
    if link.provider_kind != target.provider_kind {
        return Err("Relay returned credentials for a different endpoint provider.".to_owned());
    }
    let config = serde_json::json!({
        "relayUrl": relay.relay_url(),
        "relayIssuer": link.relay_issuer,
        "cloudUserId": link.cloud_user_id,
        "environmentCredential": link.environment_credential,
        "cloudMintPublicKey": link.cloud_mint_public_key,
        "endpointRuntime": link.endpoint_runtime,
    });
    post_environment_json(
        http,
        "/api/connect/relay-config",
        Some(&config),
        "Could not configure environment relay access.",
    )
    .await?;
    Ok(())
}

/// `environment.pullRequests.diff`: the large patch rides the authenticated HTTP API instead
/// of the RPC socket. The server enforces `orchestration:read` and returns its normal error
/// bodies, which the panel shows.
async fn fetch_pull_request_diff(
    http: &EnvironmentHttp,
    payload: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let request = async {
        let response = http
            .auth
            .post_json(
                &http.client,
                &http.base,
                "/api/pull-requests/diff",
                Some(payload),
            )
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        if !status.is_success() {
            let value = response
                .json::<serde_json::Value>()
                .await
                .unwrap_or(serde_json::Value::Null);
            let message = if value.is_null() {
                "The diff request failed".to_owned()
            } else {
                crate::rpc::error_message(&value)
            };
            return Err(format!("{message} (HTTP {status})"));
        }
        response
            .json::<serde_json::Value>()
            .await
            .map_err(|error| format!("The diff response could not be read: {error}"))
    };
    match tokio::time::timeout(Duration::from_secs(60), request).await {
        Ok(result) => result,
        Err(_) => Err("The diff request timed out.".to_owned()),
    }
}

fn spawn_voice_effect(
    http: Option<EnvironmentHttp>,
    token: u64,
    payload: serde_json::Value,
    status: &StatusSender,
) {
    match http {
        Some(http) => {
            let status = status.clone();
            tokio::spawn(async move {
                let event = match fetch_voice_effect(&http, &payload).await {
                    Ok(value) => CallEvent::Done(value),
                    Err(message) => CallEvent::Failed(message),
                };
                publish(&status, Status::Call { token, event });
            });
        }
        None => publish(
            status,
            Status::Call {
                token,
                event: CallEvent::Failed("The environment is not connected.".to_owned()),
            },
        ),
    }
}

/// One speech-model effect on the environment's own HTTP route (`SpeechService`).
async fn fetch_voice_effect(
    http: &EnvironmentHttp,
    payload: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let kind = payload.get("kind").and_then(serde_json::Value::as_str);
    let openrouter_sign_in = matches!(
        kind,
        Some(
            "openrouter-sign-in-start" | "openrouter-sign-in-status" | "openrouter-sign-in-finish"
        )
    );
    let mut request = crate::settings_voice::voice_http(payload)?;
    let paste_code = if kind == Some("openrouter-sign-in-start") {
        let callback = openrouter_callback_url(&http.base);
        request.body = Some(serde_json::json!({ "callbackUrl": callback.clone() }));
        callback.is_none()
    } else {
        false
    };
    let call = async {
        let response = match request.method {
            "GET" => http.auth.get(&http.client, &http.base, request.path).await,
            "POST" => {
                http.auth
                    .post_json(
                        &http.client,
                        &http.base,
                        request.path,
                        request.body.as_ref(),
                    )
                    .await
            }
            _ => return Err("The transcription model request could not be sent.".to_owned()),
        }
        .map_err(|_| "The transcription model request could not be sent.".to_owned())?;
        let status = response.status();
        let bytes = if openrouter_sign_in {
            if !status.is_success() {
                return Err(format!(
                    "OpenRouter sign-in could not be completed (HTTP {status})."
                ));
            }
            let mut response = response;
            let mut data = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| "The environment's answer could not be read.".to_owned())?
            {
                if data.len() + chunk.len() > 64 * 1024 {
                    return Err("The environment's sign-in answer was too large.".to_owned());
                }
                data.extend_from_slice(&chunk);
            }
            data.into()
        } else {
            response
                .bytes()
                .await
                .map_err(|_| "The environment's answer could not be read.".to_owned())?
        };
        if !status.is_success() {
            let value = serde_json::from_slice::<serde_json::Value>(&bytes)
                .unwrap_or(serde_json::Value::Null);
            let message = value
                .get("message")
                .or_else(|| value.get("reason"))
                .and_then(serde_json::Value::as_str)
                .filter(|message| !message.is_empty())
                .unwrap_or("The transcription model request was refused.");
            return Err(format!("{message} (HTTP {status})"));
        }
        let mut value = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .map_err(|_| "The environment's answer could not be read.".to_owned())?
        };
        if kind == Some("openrouter-sign-in-start") {
            let Some(value) = value.as_object_mut() else {
                return Err("The environment's sign-in answer could not be read.".to_owned());
            };
            value.insert("pasteCode".to_owned(), serde_json::Value::Bool(paste_code));
        }
        if payload.get("kind").and_then(serde_json::Value::as_str) == Some("synthesis-start") {
            let token = value
                .get("token")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| "The environment's answer could not be read.".to_owned())?;
            let query = url::form_urlencoded::byte_serialize(token.as_bytes()).collect::<String>();
            let path = format!("/api/voice/synthesis/audio?token={query}");
            let response = http
                .auth
                .get(&http.client, &http.base, &path)
                .await
                .map_err(|_| "The generated speech could not be read.".to_owned())?;
            if !response.status().is_success() {
                return Err("The generated speech could not be read.".to_owned());
            }
            let audio = response
                .bytes()
                .await
                .map_err(|_| "The generated speech could not be read.".to_owned())?;
            let file = std::env::temp_dir().join(format!(
                "t3-gpui-read-aloud-{}.mp3",
                crate::settings_voice::uuid()
            ));
            std::fs::write(&file, &audio)
                .map_err(|_| "The generated speech could not be saved.".to_owned())?;
            return Ok(serde_json::json!({"path": file.to_string_lossy()}));
        }
        Ok(value)
    };
    tokio::time::timeout(Duration::from_secs(request.timeout_secs), call)
        .await
        .unwrap_or_else(|_| Err("The transcription model request timed out.".to_owned()))
}

/// OpenRouter can return to an HTTPS environment, or to localhost while developing.
fn openrouter_callback_url(base: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(base).ok()?;
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.set_path("/api/voice/cloud/openrouter/callback");
    url.set_query(None);
    url.set_fragment(None);
    let allowed =
        url.scheme() == "https" || (url.scheme() == "http" && url.host_str() == Some("localhost"));
    let callback: String = url.into();
    (allowed && callback.encode_utf16().count() <= 2048).then_some(callback)
}

/// `/ws/voice` on the environment's own origin, with the media ticket in the query.
fn voice_stream_url(http_base: &str, ticket: &str) -> Result<reqwest::Url, String> {
    let ws_base = [
        ("https://", "wss://"),
        ("http://", "ws://"),
        ("wss://", "wss://"),
        ("ws://", "ws://"),
    ]
    .iter()
    .find_map(|(from, to)| {
        http_base
            .strip_prefix(from)
            .map(|rest| format!("{to}{rest}"))
    })
    .ok_or_else(|| format!("unsupported server URL: {http_base}"))?;
    let mut url = reqwest::Url::parse(&ws_base).map_err(|error| error.to_string())?;
    url.set_path("/ws/voice");
    url.set_query(None);
    url.query_pairs_mut().append_pair("wsTicket", ticket);
    Ok(url)
}

async fn voice_stream_endpoint(http: &EnvironmentHttp) -> Result<reqwest::Url, String> {
    match &http.auth {
        ConnectionAuth::Bearer(token) => {
            let ticket = crate::auth::issue_ws_ticket_for(&http.client, &http.base, token, "media")
                .await
                .map_err(|error| error.to_string())?;
            voice_stream_url(&http.base, &ticket)
        }
        ConnectionAuth::Dpop(session) => {
            let ticket = crate::auth_dpop::issue_dpop_ws_ticket_for(
                &http.client,
                &http.base,
                &session.key,
                &session.access_token,
                "media",
            )
            .await
            .map_err(|error| error.to_string())?;
            let ws_base = session.ws_base.as_deref().unwrap_or(&http.base);
            let mut url = voice_stream_url(ws_base, &ticket)?;
            let proof = crate::auth_dpop::upgrade_proof(&session.key, &url, &ticket)
                .map_err(|error| error.to_string())?;
            url.query_pairs_mut().append_pair("dpop", &proof);
            Ok(url)
        }
    }
}

/// One batch local transcription on the environment's `/api/voice/transcribe` route.
async fn transcribe_environment(
    http: &EnvironmentHttp,
    pcm: std::sync::Arc<Vec<u8>>,
    options: serde_json::Value,
) -> Result<serde_json::Value, String> {
    transcribe_on_path(http, "/api/voice/transcribe", pcm, options).await
}

/// One cloud transcription through the environment; the provider key stays on that environment.
async fn transcribe_cloud_environment(
    http: &EnvironmentHttp,
    provider: crate::settings_voice::CloudSpeechProvider,
    model: Option<String>,
    pcm: std::sync::Arc<Vec<u8>>,
    options: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let path = cloud_transcribe_path(provider, model.as_deref());
    transcribe_on_path(http, &path, pcm, options).await
}

fn cloud_transcribe_path(
    provider: crate::settings_voice::CloudSpeechProvider,
    model: Option<&str>,
) -> String {
    let base = match provider {
        crate::settings_voice::CloudSpeechProvider::OpenAi => "/api/voice/cloud/openai/transcribe",
        crate::settings_voice::CloudSpeechProvider::Xai => "/api/voice/cloud/xai/transcribe",
        crate::settings_voice::CloudSpeechProvider::OpenRouter => {
            "/api/voice/cloud/openrouter/transcribe"
        }
        crate::settings_voice::CloudSpeechProvider::ElevenLabs => {
            "/api/voice/cloud/elevenlabs/transcribe"
        }
    };
    match model {
        Some(model) if provider == crate::settings_voice::CloudSpeechProvider::OpenRouter => {
            let query = url::form_urlencoded::byte_serialize(model.as_bytes()).collect::<String>();
            format!("{base}?model={query}")
        }
        _ => base.to_owned(),
    }
}

async fn transcribe_on_path(
    http: &EnvironmentHttp,
    path: &str,
    pcm: std::sync::Arc<Vec<u8>>,
    options: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let body = crate::voice_input::frame_speech_request(pcm.as_slice(), &options);
    let request = async {
        let response = http
            .auth
            .post_bytes(&http.client, &http.base, path, body)
            .await
            .map_err(|_| "The transcription request could not be sent.".to_owned())?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|_| "The environment's answer could not be read.".to_owned())?;
        if !status.is_success() {
            let value = serde_json::from_slice::<serde_json::Value>(&bytes)
                .unwrap_or(serde_json::Value::Null);
            let message = value
                .get("message")
                .or_else(|| value.get("reason"))
                .and_then(serde_json::Value::as_str)
                .filter(|message| !message.is_empty())
                .unwrap_or("The transcription request was refused.");
            return Err(format!("{message} (HTTP {status})"));
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| "The environment's answer could not be read.".to_owned())
    };
    tokio::time::timeout(Duration::from_secs(130), request)
        .await
        .unwrap_or_else(|_| Err("The transcription request timed out.".to_owned()))
}

async fn run_voice_stream(
    http: EnvironmentHttp,
    token: u64,
    options: serde_json::Value,
    mut commands: tokio::sync::mpsc::UnboundedReceiver<VoiceStreamCommand>,
    status: StatusSender,
) {
    let result = run_voice_stream_inner(&http, token, options, &mut commands, &status).await;
    let event = match result {
        Ok(Some(text)) => CallEvent::Done(serde_json::json!({ "text": text })),
        // Cancelling is the user's own action; the UI already left the recording state.
        Ok(None) => return,
        Err(message) => CallEvent::Failed(message),
    };
    publish(&status, Status::Call { token, event });
}

async fn run_voice_stream_inner(
    http: &EnvironmentHttp,
    token: u64,
    options: serde_json::Value,
    commands: &mut tokio::sync::mpsc::UnboundedReceiver<VoiceStreamCommand>,
    status: &StatusSender,
) -> Result<Option<String>, String> {
    let url = voice_stream_endpoint(http).await?;
    let (socket, _) = tokio_tungstenite::connect_async(url.as_str())
        .await
        .map_err(|error| format!("Could not connect to live transcription: {error}"))?;
    let (mut sink, mut stream) = socket.split();
    sink.send(Message::text(
        serde_json::json!({"type": "start", "options": options}).to_string(),
    ))
    .await
    .map_err(|error| format!("Could not start live transcription: {error}"))?;

    let idle = sleep(Duration::from_secs(120));
    tokio::pin!(idle);
    let mut in_flight = 0usize;
    let mut finishing = false;
    let mut finish_sent = false;
    loop {
        if finishing && in_flight == 0 && !finish_sent {
            sink.send(Message::text(
                serde_json::json!({"type": "finish"}).to_string(),
            ))
            .await
            .map_err(|error| format!("Could not finish live transcription: {error}"))?;
            finish_sent = true;
            idle.as_mut()
                .reset(Instant::now() + Duration::from_secs(120));
        }
        tokio::select! {
            _ = &mut idle => return Err("Live transcription stopped responding.".to_owned()),
            command = commands.recv() => match command {
                Some(VoiceStreamCommand::Audio(pcm)) => {
                    if finish_sent {
                        continue;
                    }
                    sink.send(Message::binary(pcm))
                        .await
                        .map_err(|_| "Could not send microphone audio.".to_owned())?;
                    in_flight += 1;
                    idle.as_mut().reset(Instant::now() + Duration::from_secs(120));
                }
                Some(VoiceStreamCommand::Finish) => {
                    finishing = true;
                }
                Some(VoiceStreamCommand::Cancel) => return Ok(None),
                None => {
                    return Err("The voice connection closed. Please record again.".to_owned());
                }
                Some(VoiceStreamCommand::Start { .. }) => {
                    return Err("Live transcription already started.".to_owned());
                }
            },
            frame = stream.next() => {
                idle.as_mut().reset(Instant::now() + Duration::from_secs(120));
                match frame {
                    Some(Ok(Message::Text(text))) => {
                        let value: serde_json::Value = serde_json::from_str(&text)
                            .map_err(|_| "Invalid speech stream response.".to_owned())?;
                        match value.get("type").and_then(serde_json::Value::as_str) {
                            Some("ready") => {}
                            Some("update") => {
                                in_flight = in_flight.saturating_sub(1);
                                if let Some(text) = value.get("text").filter(|value| !value.is_null()) {
                                    let preview = serde_json::json!({
                                        "committed": text.get("committed").and_then(serde_json::Value::as_str).unwrap_or_default(),
                                        "tentative": text.get("tentative").and_then(serde_json::Value::as_str).unwrap_or_default(),
                                    });
                                    publish(status, Status::Call {
                                        token,
                                        event: CallEvent::Progress(preview),
                                    });
                                }
                            }
                            Some("finished") => {
                                return Ok(Some(
                                    value
                                        .get("text")
                                        .and_then(serde_json::Value::as_str)
                                        .unwrap_or_default()
                                        .to_owned(),
                                ));
                            }
                            Some("error") => {
                                return Err(value
                                    .get("message")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or("Live transcription failed.")
                                    .to_owned());
                            }
                            _ => return Err("Invalid speech stream response.".to_owned()),
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        return Err("The voice connection closed. Please record again.".to_owned());
                    }
                    Some(Ok(_)) => {}
                    Some(Err(error)) => {
                        return Err(format!("The voice connection failed: {error}"));
                    }
                }
            }
        }
    }
}

/// Subscribes to the shell stream and keeps the socket alive; returns why it ended.
async fn serve(
    socket: Socket,
    environment: &Environment,
    (uploader, fetcher): (&Uploader, &Fetcher),
    actions: &ActionReceiver,
    (selected, subscriptions, watched, wanted_terminal): (
        &mut Option<String>,
        &mut HashMap<u64, String>,
        &mut Option<String>,
        &mut Vec<Target>,
    ),
    (environment_http, theme_owner): (Option<EnvironmentHttp>, bool),
    status: &StatusSender,
) -> String {
    let (mut sink, mut stream) = socket.split();
    let mut session = Session::new();
    let mut shell = ShellState::default();
    let (shell_request_id, request) =
        match session.request::<SubscribeShell>(&SubscribeShellPayload::default()) {
            Ok(request) => request,
            Err(error) => return error,
        };
    if let Err(error) = sink.send(Message::text(request)).await {
        return error.to_string();
    }
    let mut terminal_metadata = crate::terminal_metadata::State::default();
    let mut terminal_metadata_stream =
        match session.request::<SubscribeTerminalMetadata>(&serde_json::json!({})) {
            Ok((id, request)) => match sink.send(Message::text(request)).await {
                Ok(()) => Some(id),
                Err(error) => return error.to_string(),
            },
            Err(error) => return error,
        };
    let mut config_request = match session.request::<ServerGetConfig>(&serde_json::json!({})) {
        Ok((id, frame)) => match sink.send(Message::text(frame)).await {
            Ok(()) => Some(id),
            Err(error) => return error.to_string(),
        },
        Err(error) => {
            eprintln!("[rpc] could not request the provider config: {error}");
            None
        }
    };
    // Appearance uses the attached server's published themes, as the web uses its theme environment.
    let config_input = if theme_owner {
        serde_json::json!({ "environmentThemes": true })
    } else {
        serde_json::json!({})
    };
    let mut config_stream = match session.request::<SubscribeServerConfig>(&config_input) {
        Ok((id, frame)) => match sink.send(Message::text(frame)).await {
            Ok(()) => Some(id),
            Err(error) => return error.to_string(),
        },
        Err(error) => {
            eprintln!("[rpc] could not subscribe to the server config: {error}");
            None
        }
    };
    let mut lifecycle_stream =
        match session.request::<crate::rpc::SubscribeServerLifecycle>(&serde_json::json!({})) {
            Ok((id, frame)) => match sink.send(Message::text(frame)).await {
                Ok(()) => Some(id),
                Err(error) => return error.to_string(),
            },
            Err(_) => None,
        };
    let mut preview_watches = PreviewWatches::default();
    let mut preview_tasks = tokio::task::JoinSet::new();
    let mut html_assets: HashMap<String, PendingHtmlAsset> = HashMap::new();
    let (html_cancelled, html_cancelled_rx) = async_channel::unbounded::<String>();
    let mut streamed_config = None;
    let mut keybindings_path: Option<String> = None;
    // Whatever was clicked while disconnected is stale by now, except which thread is open.
    while let Ok(action) = actions.try_recv() {
        match action {
            Action::SelectThread(id) => *selected = id,
            Action::SubscribeThread { key, thread_id } => {
                if key == 0 {
                    *selected = thread_id;
                } else if let Some(thread_id) = thread_id {
                    subscriptions.insert(key, thread_id);
                } else {
                    subscriptions.remove(&key);
                }
            }
            Action::WatchVcs(cwd) => *watched = cwd,
            Action::AttachTerminals(targets) => *wanted_terminal = targets,
            _ => {}
        }
    }
    let mut threads = Threads::default();
    if let Err(error) = threads
        .select(0, selected.as_deref(), &mut session, &mut sink)
        .await
    {
        return error;
    }
    for (key, thread_id) in subscriptions.iter() {
        if let Err(error) = threads
            .select(*key, Some(thread_id), &mut session, &mut sink)
            .await
        {
            return error;
        }
    }
    let mut vcs = VcsWatch::default();
    if let Err(error) = vcs
        .select(watched.as_deref(), &mut session, &mut sink)
        .await
    {
        return error;
    }
    let mut terminals = Terminals::default();
    if let Err(error) = terminals
        .select(wanted_terminal, &mut session, &mut sink)
        .await
    {
        return error;
    }
    let mut pending: HashMap<String, &'static str> = HashMap::new();
    // Branch lookups by request id, with the workspace root each was for.
    let mut branches: HashMap<String, String> = HashMap::new();
    // Diff loads by request id, with the directory each was for.
    let mut diffs: HashMap<String, String> = HashMap::new();
    // The card's calls by request id, with the token its answers carry.
    let mut calls: HashMap<String, u64> = HashMap::new();
    // The prepare stream can still send its Exit after the commit RPC starts.
    let mut desktop_commits = HashMap::new();
    // Peer-link calls need their typed error, so their replies are not `Status::Call`.
    let mut peer_calls: HashMap<String, u64> = HashMap::new();
    // Add project requests by request id, with the project id each created.
    let mut adds: HashMap<String, String> = HashMap::new();
    let mut ping = interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut deadline = Instant::now() + PING_TIMEOUT;
    let mut reported_slow = Vec::new();
    let mut voice_streams: HashMap<u64, tokio::sync::mpsc::UnboundedSender<VoiceStreamCommand>> =
        HashMap::new();
    loop {
        let now = std::time::Instant::now();
        let slow = session.slow(now);
        if slow != reported_slow {
            publish(
                status,
                Status::SlowRequests {
                    label: environment.label.clone(),
                    requests: slow.clone(),
                },
            );
            reported_slow = slow;
        }
        // Parked far out when nothing waits; any frame or action wakes the loop anyway.
        let slow_wait = session.next_slow(now).unwrap_or(Duration::from_secs(3600));
        tokio::select! {
            Some(_) = preview_tasks.join_next(), if !preview_tasks.is_empty() => {}
            _ = async {
                if let Some(deadline) = html_assets.values().map(|pending| pending.deadline).min() {
                    sleep_until(deadline).await;
                }
            }, if !html_assets.is_empty() => {
                let now = Instant::now();
                let expired: Vec<_> = html_assets
                    .iter()
                    .filter(|(_, pending)| pending.deadline <= now)
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in expired {
                    if let Some(pending) = html_assets.remove(&id) {
                        pending.reply.finish_none();
                    }
                    if let Err(error) = sink.send(Message::text(session.interrupt(&id))).await {
                        return error.to_string();
                    }
                }
            }
            cancelled = html_cancelled_rx.recv() => {
                if let Ok(id) = cancelled
                    && let Some(pending) = html_assets.remove(&id)
                {
                    pending.reply.finish_none();
                    if let Err(error) = sink.send(Message::text(session.interrupt(&id))).await {
                        return error.to_string();
                    }
                }
            }
            _ = sleep(slow_wait) => {}
            _ = ping.tick() => {
                if let Err(error) = sink.send(Message::text(PING_FRAME)).await {
                    return error.to_string();
                }
            }
            action = actions.recv() => {
                let Ok(action) = action else {
                    return "window closed".to_owned();
                };
                if let Action::VoiceTranscribe { token, pcm, options } = &action {
                    let token = *token;
                    let status = status.clone();
                    match environment_http.clone() {
                        Some(http) => {
                            let pcm = pcm.clone();
                            let options = options.clone();
                            tokio::spawn(async move {
                                let event = match transcribe_environment(&http, pcm, options).await
                                {
                                    Ok(value) => CallEvent::Done(value),
                                    Err(message) => CallEvent::Failed(message),
                                };
                                publish(&status, Status::Call { token, event });
                            });
                        }
                        None => publish(
                            &status,
                            Status::Call {
                                token,
                                event: CallEvent::Failed(
                                    "The environment is not connected.".to_owned(),
                                ),
                            },
                        ),
                    }
                    continue;
                }
                if let Action::VoiceCloudTranscribe {
                    token,
                    provider,
                    model,
                    pcm,
                    options,
                } = &action
                {
                    let token = *token;
                    let provider = *provider;
                    let model = model.clone();
                    let status = status.clone();
                    match environment_http.clone() {
                        Some(http) => {
                            let pcm = pcm.clone();
                            let options = options.clone();
                            tokio::spawn(async move {
                                let event = match transcribe_cloud_environment(
                                    &http, provider, model, pcm, options,
                                )
                                .await
                                {
                                    Ok(value) => CallEvent::Done(value),
                                    Err(message) => CallEvent::Failed(message),
                                };
                                publish(&status, Status::Call { token, event });
                            });
                        }
                        None => publish(
                            &status,
                            Status::Call {
                                token,
                                event: CallEvent::Failed(
                                    "The environment is not connected.".to_owned(),
                                ),
                            },
                        ),
                    }
                    continue;
                }
                if let Action::VoiceStream { token, command } = &action {
                    let token = *token;
                    match command {
                        VoiceStreamCommand::Start { options } => {
                            match environment_http.clone() {
                                Some(http) => {
                                    let (sender, receiver) =
                                        tokio::sync::mpsc::unbounded_channel();
                                    voice_streams.insert(token, sender);
                                    let options = options.clone();
                                    let status = status.clone();
                                    tokio::spawn(async move {
                                        run_voice_stream(
                                            http, token, options, receiver, status,
                                        )
                                        .await;
                                    });
                                }
                                None => publish(
                                    status,
                                    Status::Call {
                                        token,
                                        event: CallEvent::Failed(
                                            "The environment is not connected.".to_owned(),
                                        ),
                                    },
                                ),
                            }
                        }
                        VoiceStreamCommand::Audio(_) | VoiceStreamCommand::Finish => {
                            if voice_streams
                                .get(&token)
                                .is_some_and(|sender| sender.send(command.clone()).is_err())
                            {
                                voice_streams.remove(&token);
                            }
                        }
                        VoiceStreamCommand::Cancel => {
                            if let Some(sender) = voice_streams.remove(&token) {
                                let _ = sender.send(VoiceStreamCommand::Cancel);
                            }
                        }
                    }
                    continue;
                }
                if let Action::AccessMutation { token, mutation } = &action {
                    match &environment_http {
                        Some(http) => http.start(*token, mutation.clone(), status),
                        None => publish(
                            status,
                            Status::AccessMutation {
                                token: *token,
                                result: Err("The environment's connection is unavailable.".to_owned()),
                            },
                        ),
                    }
                    continue;
                }
                if let Action::PairRouteDirect {
                    token,
                    route_id,
                    url,
                } = &action
                {
                    let token = *token;
                    if !environment.supports_direct_pairing() {
                        publish(
                            status,
                            Status::Call {
                                token,
                                event: CallEvent::Failed(
                                    "Update T3 Code on this environment to pair directly."
                                        .to_owned(),
                                ),
                            },
                        );
                        continue;
                    }
                    match environment_http.clone() {
                        Some(http) => {
                            let status = status.clone();
                            let store = crate::environments::services().map(|(store, _)| store);
                            let environment_id = environment.id.clone();
                            let route_id = route_id.clone();
                            let url = url.clone();
                            tokio::spawn(async move {
                                let event = match pair_route_direct(
                                    &http,
                                    store,
                                    &environment_id,
                                    &route_id,
                                    &url,
                                )
                                .await
                                {
                                    Ok(value) => CallEvent::Done(value),
                                    Err(message) => CallEvent::Failed(message),
                                };
                                publish(&status, Status::Call { token, event });
                            });
                        }
                        None => publish(
                            status,
                            Status::Call {
                                token,
                                event: CallEvent::Failed(
                                    "The environment's connection is unavailable.".to_owned(),
                                ),
                            },
                        ),
                    }
                    continue;
                }
                if let Action::Call {
                    token,
                    call: Call::MintPeerLinkCode,
                    payload,
                } = &action
                {
                    let access = payload
                        .get("access")
                        .and_then(serde_json::Value::as_str)
                        .and_then(|access| {
                            serde_json::from_value::<PeerLinkAccess>(serde_json::Value::String(
                                access.to_owned(),
                            ))
                            .ok()
                        });
                    if !environment.peer_link_pairing_codes {
                        publish(status, Status::PeerLinkCall {
                            token: *token,
                            event: LinkCallEvent::Failed {
                                message: "This environment does not support peer-link pairing codes.".to_owned(),
                                error: None,
                            },
                        });
                        continue;
                    }
                    match (environment_http.clone(), access) {
                        (Some(http), Some(access)) => {
                            http.start_peer_link_mint(*token, access, status)
                        }
                        _ => publish(
                            status,
                            Status::PeerLinkCall {
                                token: *token,
                                event: LinkCallEvent::Failed {
                                    message: "The environment's connection is unavailable."
                                        .to_owned(),
                                    error: None,
                                },
                            },
                        ),
                    }
                    continue;
                }
                let call = match &action {
                    Action::Call {
                        token,
                        call: Call::CloudEnvironmentUnlink,
                        ..
                    } => {
                        let token = *token;
                        match &environment_http {
                            Some(http) => http.start_cloud_environment_unlink(
                                token,
                                environment.id.clone(),
                                status,
                            ),
                            None => publish(
                                status,
                                Status::Call {
                                    token,
                                    event: CallEvent::Failed(
                                        "The environment is not connected.".to_owned(),
                                    ),
                                },
                            ),
                        }
                        continue;
                    }
                    Action::Call {
                        token,
                        call: Call::CloudEnvironmentLink,
                        payload,
                    } => {
                        let token = *token;
                        let Some(managed) = payload
                            .get("managedTunnelsEnabled")
                            .and_then(serde_json::Value::as_bool)
                        else {
                            publish(
                                &status,
                                Status::Call {
                                    token,
                                    event: CallEvent::Failed(
                                        "The T3 Connect link request could not be sent.".to_owned(),
                                    ),
                                },
                            );
                            continue;
                        };
                        let environment_id = environment.id.clone();
                        match environment_http.clone() {
                            Some(http) => http.start_cloud_environment_link(
                                token,
                                managed,
                                environment_id,
                                status,
                            ),
                            None => publish(
                                &status,
                                Status::Call {
                                    token,
                                    event: CallEvent::Failed(
                                        "The environment is not connected.".to_owned(),
                                    ),
                                },
                            ),
                        }
                        continue;
                    }
                    Action::Call {
                        token,
                        call: Call::CloudLinkPreferences,
                        payload,
                    } => {
                        let token = *token;
                        match environment_http.clone() {
                            Some(http) => {
                                http.start_cloud_preferences(token, payload.clone(), status);
                            }
                            None => publish(
                                &status,
                                Status::Call {
                                    token,
                                    event: CallEvent::Failed(
                                        "The environment is not connected.".to_owned(),
                                    ),
                                },
                            ),
                        }
                        continue;
                    }
                    Action::Call {
                        token,
                        call: Call::CloudLinkState,
                        ..
                    } => {
                        let token = *token;
                        let status = status.clone();
                        match environment_http.clone() {
                            Some(http) => {
                                tokio::spawn(async move {
                                    let event = match fetch_cloud_link_state(&http).await {
                                        Ok(value) => CallEvent::Done(value),
                                        Err(message) => CallEvent::Failed(message),
                                    };
                                    publish(&status, Status::Call { token, event });
                                });
                            }
                            None => publish(
                                &status,
                                Status::Call {
                                    token,
                                    event: CallEvent::Failed(
                                        "The environment is not connected.".to_owned(),
                                    ),
                                },
                            ),
                        }
                        continue;
                    }
                    Action::Call {
                        token,
                        call: Call::PullRequestsDiff,
                        payload,
                    } => {
                        let token = *token;
                        let status = status.clone();
                        match environment_http.clone() {
                            Some(http) => {
                                let payload = payload.clone();
                                tokio::spawn(async move {
                                    let event = match fetch_pull_request_diff(&http, &payload).await
                                    {
                                        Ok(value) => CallEvent::Done(value),
                                        Err(message) => CallEvent::Failed(message),
                                    };
                                    publish(&status, Status::Call { token, event });
                                });
                            }
                            None => publish(
                                &status,
                                Status::Call {
                                    token,
                                    event: CallEvent::Failed(
                                        "The environment is not connected.".to_owned(),
                                    ),
                                },
                            ),
                        }
                        continue;
                    }
                    Action::Call {
                        token,
                        call: Call::VoiceEffect,
                        payload,
                    } => {
                        spawn_voice_effect(
                            environment_http.clone(),
                            *token,
                            payload.clone(),
                            status,
                        );
                        continue;
                    }
                    Action::OpenRouterSignIn { token, request } => {
                        spawn_voice_effect(
                            environment_http.clone(),
                            *token,
                            request.payload(),
                            status,
                        );
                        continue;
                    }
                    Action::Call { token, call, payload } => {
                        Some((*token, call.is_peer_link(), call.request(&mut session, payload)))
                    }
                    Action::CompleteMcpSignIn { token, input } => {
                        Some((
                            *token,
                            false,
                            session.request::<McpGatewaySignInComplete>(input),
                        ))
                    }
                    _ => None,
                };
                if let Some((token, peer, request)) = call {
                    match request {
                        Ok((id, frame)) => {
                            if peer {
                                peer_calls.insert(id, token);
                            } else {
                                calls.insert(id, token);
                            }
                            if matches!(&action, Action::Call {
                                call: Call::UpdateServer | Call::UpdateServerWithProgress, ..
                            }) {
                                tokio::spawn(async move {
                                    tokio::time::sleep(Duration::from_secs(32 * 60)).await;
                                    crate::server_maintenance::on_update_timeout(token);
                                });
                            }
                            if let Err(error) = sink.send(Message::text(frame)).await {
                                return error.to_string();
                            }
                        }
                        Err(error) => {
                            if peer {
                                publish(
                                    status,
                                    Status::PeerLinkCall {
                                        token,
                                        event: LinkCallEvent::Failed {
                                            message: error,
                                            error: None,
                                        },
                                    },
                                );
                            } else {
                                publish(
                                    status,
                                    Status::Call {
                                        token,
                                        event: CallEvent::Failed(error),
                                    },
                                );
                            }
                        }
                    }
                    continue;
                }
                if let Action::EndCall { token } = &action {
                    let id = calls
                        .iter()
                        .chain(peer_calls.iter())
                        .find_map(|(id, owner)| (owner == token).then(|| id.clone()));
                    if let Some(id) = id {
                        calls.remove(&id);
                        peer_calls.remove(&id);
                        let frame = session.interrupt(&id);
                        if let Err(error) = sink.send(Message::text(frame)).await {
                            return error.to_string();
                        }
                    }
                    continue;
                }
                let request = match &action {
                    Action::VoiceTranscribe { .. }
                    | Action::VoiceCloudTranscribe { .. }
                    | Action::VoiceStream { .. } => continue,
                    Action::Upload { token, relative_url, path, mime } => {
                        uploader.start(*token, relative_url, path.clone(), mime.clone(), status);
                        continue;
                    }
                    Action::Fetch { token, relative_url } => {
                        fetcher.start(*token, relative_url, status);
                        continue;
                    }
                    Action::ViewBrowserPreview { environment_id, thread_id, tab_id, interactive, feed } => {
                        if environment_id == &environment.id
                            && let Some(http) = &environment_http
                        {
                            preview_tasks.spawn(crate::preview_stream::view(
                                http.base.clone(), http.auth.clone(), thread_id.clone(),
                                tab_id.clone(), *interactive, feed.clone(),
                            ));
                        }
                        continue;
                    }
                    #[cfg(unix)]
                    Action::ViewTunneledPreview { environment_id, thread_id, tab_id, page, feed } => {
                        if environment_id == &environment.id && selected.as_ref() == Some(thread_id)
                            && let Some(http) = &environment_http
                        {
                            feed.bind_tab(tab_id);
                            preview_tasks.spawn(crate::preview_stream::chromium::view(
                                http.base.clone(), http.auth.clone(), page.clone(), feed.clone(),
                            ));
                        }
                        continue;
                    }
                    Action::ViewDevicePreview { environment_id, host_id, device_id, platform, feed } => {
                        if environment_id == &environment.id
                            && let Some(http) = &environment_http
                        {
                            preview_tasks.spawn(crate::preview_stream::device(
                                http.base.clone(),
                                http.auth.clone(),
                                host_id.clone(),
                                device_id.clone(),
                                platform.clone(),
                                feed.clone(),
                            ));
                        }
                        continue;
                    }
                    Action::FetchHtmlSource { environment_id, thread_id, attachment_id, reply } => {
                        if reply.is_closed() {
                            continue;
                        }
                        if environment_id != &environment.id || selected.as_ref() != Some(thread_id) {
                            reply.clone().finish(None);
                            continue;
                        }
                        let payload = serde_json::json!({"resource": {
                            "_tag": "attachment",
                            "attachmentId": attachment_id.as_ref(),
                            "fileName": "page.html",
                            "mimeType": "text/html",
                            "disposition": "inline",
                        }});
                        match session.request::<AssetsCreateUrl>(&payload) {
                            Ok((id, frame)) => {
                                let reply = HtmlAssetReply::Source(reply.clone());
                                let cancel_reply = reply.clone();
                                let cancel_tx = html_cancelled.clone();
                                let cancel_id = id.clone();
                                preview_tasks.spawn(async move {
                                    cancel_reply.closed().await;
                                    let _ = cancel_tx.send(cancel_id).await;
                                });
                                html_assets.insert(
                                    id,
                                    PendingHtmlAsset {
                                        reply,
                                        deadline: Instant::now() + PING_TIMEOUT,
                                    },
                                );
                                if let Err(error) = sink.send(Message::text(frame)).await {
                                    return error.to_string();
                                }
                            }
                            Err(_) => reply.clone().finish(None),
                        }
                        continue;
                    }
                    Action::FetchHtmlArtifact { environment_id, thread_id, attachment_id, reply } => {
                        if reply.is_closed() {
                            continue;
                        }
                        if environment_id != &environment.id || selected.as_ref() != Some(thread_id) {
                            reply.clone().finish(None);
                            continue;
                        }
                        let payload = serde_json::json!({"resource": {
                            "_tag": "attachment",
                            "attachmentId": attachment_id.as_ref(),
                            "fileName": "page.html",
                            "mimeType": "text/html",
                            "disposition": "inline",
                        }});
                        match session.request::<AssetsCreateUrl>(&payload) {
                            Ok((id, frame)) => {
                                let reply = HtmlAssetReply::Artifact(reply.clone());
                                let cancel_reply = reply.clone();
                                let cancel_tx = html_cancelled.clone();
                                let cancel_id = id.clone();
                                preview_tasks.spawn(async move {
                                    cancel_reply.closed().await;
                                    let _ = cancel_tx.send(cancel_id).await;
                                });
                                html_assets.insert(
                                    id,
                                    PendingHtmlAsset {
                                        reply,
                                        deadline: Instant::now() + PING_TIMEOUT,
                                    },
                                );
                                if let Err(error) = sink.send(Message::text(frame)).await {
                                    return error.to_string();
                                }
                            }
                            Err(_) => reply.clone().finish(None),
                        }
                        continue;
                    }
                    Action::SelectThread(id) => {
                        let changed = *selected != *id;
                        *selected = id.clone();
                        if let Err(error) =
                            threads.select(0, id.as_deref(), &mut session, &mut sink).await
                        {
                            return error;
                        }
                        if changed
                            && let Err(error) = preview_watches
                                .list(id.as_deref(), &mut session, &mut sink).await
                        {
                            return error;
                        }
                        continue;
                    }
                    Action::WatchThread { thread_id, watch } => {
                        if let Err(error) = threads
                            .watch(thread_id, *watch, &mut session, &mut sink)
                            .await
                        {
                            return error;
                        }
                        continue;
                    }
                    Action::SubscribeThread { key, thread_id } => {
                        if *key == 0 {
                            let changed = *selected != *thread_id;
                            *selected = thread_id.clone();
                            if let Err(error) = threads
                                .select(0, thread_id.as_deref(), &mut session, &mut sink)
                                .await
                            {
                                return error;
                            }
                            if changed
                                && let Err(error) = preview_watches
                                    .list(thread_id.as_deref(), &mut session, &mut sink)
                                    .await
                            {
                                return error;
                            }
                        } else {
                            if let Some(thread_id) = thread_id {
                                subscriptions.insert(*key, thread_id.clone());
                            } else {
                                subscriptions.remove(key);
                            }
                            if let Err(error) = threads
                                .select(*key, thread_id.as_deref(), &mut session, &mut sink)
                                .await
                            {
                                return error;
                            }
                        }
                        continue;
                    }
                    Action::WatchVcs(cwd) => {
                        *watched = cwd.clone();
                        if let Err(error) =
                            vcs.select(cwd.as_deref(), &mut session, &mut sink).await
                        {
                            return error;
                        }
                        continue;
                    }
                    Action::AttachTerminals(targets) => {
                        *wanted_terminal = targets.clone();
                        if let Err(error) = terminals
                            .select(targets, &mut session, &mut sink)
                            .await
                        {
                            return error;
                        }
                        continue;
                    }
                    Action::TerminalWrite {
                        thread_id,
                        terminal_id,
                        data,
                    } => session
                        .request::<TerminalWrite>(&terminal::write_payload(
                            thread_id,
                            terminal_id,
                            data,
                        ))
                        .map(|(id, frame)| (id, frame, None)),
                    Action::TerminalResize {
                        thread_id,
                        terminal_id,
                        grid,
                    } => session
                        .request::<TerminalResize>(&terminal::resize_payload(
                            thread_id,
                            terminal_id,
                            *grid,
                        ))
                        .map(|(id, frame)| (id, frame, None)),
                    Action::TerminalClose {
                        thread_id,
                        terminal_id,
                    } => session
                        .request::<TerminalClose>(&terminal::close_payload(thread_id, terminal_id))
                        .map(|(id, frame)| (id, frame, None)),
                    Action::LoadDiff { cwd } => {
                        match session.request::<ReviewGetDiffPreview>(&diff_query(cwd)) {
                            Ok((id, frame)) => {
                                diffs.insert(id, cwd.clone());
                                if let Err(error) = sink.send(Message::text(frame)).await {
                                    return error.to_string();
                                }
                            }
                            Err(error) => eprintln!("[rpc] could not {}: {error}", action.describe()),
                        }
                        continue;
                    }
                    Action::OpenInEditor { cwd, editor, token } => {
                        match session.request::<ShellOpenInEditor>(&serde_json::json!({
                            "cwd": cwd,
                            "editor": editor,
                        })) {
                            Ok((id, frame)) => {
                                if let Some(token) = token {
                                    calls.insert(id, *token);
                                } else {
                                    pending.insert(id, action.describe());
                                }
                                if let Err(error) = sink.send(Message::text(frame)).await {
                                    return error.to_string();
                                }
                            }
                            Err(error) => {
                                if let Some(token) = token {
                                    publish(
                                        status,
                                        Status::Call {
                                            token: *token,
                                            event: CallEvent::Failed(error),
                                        },
                                    );
                                } else {
                                    eprintln!("[rpc] could not {}: {error}", action.describe());
                                }
                            }
                        }
                        continue;
                    }
                    Action::SetProjectPinned { project_id, pinned } => session
                        .request::<ProjectsMutate>(&pin_mutation(project_id, *pinned, command_id()))
                        .map(|(id, frame)| (id, frame, None)),
                    Action::AddProject {
                        project_id,
                        title,
                        workspace_root,
                    } => {
                        let mutation =
                            create_mutation(project_id, title, workspace_root, command_id());
                        match session.request::<ProjectsMutate>(&mutation) {
                            Ok((id, frame)) => {
                                adds.insert(id, project_id.clone());
                                if let Err(error) = sink.send(Message::text(frame)).await {
                                    return error.to_string();
                                }
                            }
                            Err(error) => publish(status, Status::ProjectFailed(error)),
                        }
                        continue;
                    }
                    Action::LoadBranch { root } => session
                        .request::<VcsListRefs>(&refs_query(root))
                        .map(|(id, frame)| (id, frame, Some(root.clone()))),
                    Action::Call { .. }
                    | Action::AccessMutation { .. }
                    | Action::PairRouteDirect { .. }
                    | Action::CompleteMcpSignIn { .. }
                    | Action::OpenRouterSignIn { .. }
                    | Action::EndCall { .. } => continue,
                };
                match request {
                    Ok((id, frame, root)) => {
                        if let Some(root) = root {
                            branches.insert(id, root);
                        } else {
                            pending.insert(id, action.describe());
                        }
                        if let Err(error) = sink.send(Message::text(frame)).await {
                            return error.to_string();
                        }
                    }
                    Err(error) => eprintln!("[rpc] could not {}: {error}", action.describe()),
                }
            }
            _ = sleep_until(deadline) => {
                return format!("server stopped responding for {}s", PING_TIMEOUT.as_secs());
            }
            frame = stream.next() => match frame {
                None => return "connection closed".to_owned(),
                Some(Err(error)) => return error.to_string(),
                Some(Ok(Message::Close(frame))) => {
                    return frame
                        .map(|frame| format!("connection closed: {}", frame.reason))
                        .unwrap_or_else(|| "connection closed".to_owned());
                }
                Some(Ok(Message::Text(text))) => {
                    // Any frame, Pong included, proves the server is alive.
                    deadline = Instant::now() + PING_TIMEOUT;
                    let reaction = session.react(text.as_str());
                    for reply in reaction.send {
                        if let Err(error) = sink.send(Message::text(reply)).await {
                            return error.to_string();
                        }
                    }
                    for event in reaction.events {
                        let html_request = request_id(&event).map(str::to_owned);
                        if let Some(id) = html_request
                            && let Some(pending) = html_assets.remove(&id)
                        {
                            match pending.reply {
                                HtmlAssetReply::Source(reply) => {
                                    if let Event::Done { value, .. } = event
                                        && let Some(url) = value.get("relativeUrl").and_then(serde_json::Value::as_str)
                                        && !reply.is_closed()
                                    {
                                        let fetch = fetcher.html_source(url);
                                        preview_tasks.spawn(async move {
                                            tokio::select! {
                                                biased;
                                                () = reply.closed() => {}
                                                source = fetch => reply.finish(source),
                                            }
                                        });
                                    } else {
                                        reply.finish(None);
                                    }
                                }
                                HtmlAssetReply::Artifact(reply) => {
                                    if let Event::Done { value, .. } = event
                                        && let Some(url) = value.get("relativeUrl").and_then(serde_json::Value::as_str)
                                        && !reply.is_closed()
                                    {
                                        let fetch = fetcher.html_artifact(url);
                                        preview_tasks.spawn(async move {
                                            tokio::select! {
                                                biased;
                                                () = reply.closed() => {}
                                                artifact = fetch => reply.finish(artifact),
                                            }
                                        });
                                    } else {
                                        reply.finish(None);
                                    }
                                }
                            }
                            continue;
                        }
                        let Some(event) =
                            route_peer_call(&mut peer_calls, event, status)
                        else {
                            continue;
                        };
                        let Some(event) = threads.route(event, status) else {
                            continue;
                        };
                        let Some(event) = vcs.route(event, status) else {
                            continue;
                        };
                        let Some(event) = terminals.route(event, status) else {
                            continue;
                        };
                        if preview_watches.route(&event, &environment.id, status) {
                            continue;
                        }
                        if lifecycle_stream.as_ref().is_some_and(|id| owns(&event, id)) {
                            match event {
                                Event::Item { value, .. } => {
                                    crate::server_maintenance::on_lifecycle_event(&environment.id, &value);
                                }
                                Event::Done { .. } | Event::Failed { .. } => lifecycle_stream = None,
                                _ => {}
                            }
                            continue;
                        }
                        if let Some(id) = &config_stream {
                            match &event {
                                Event::Item { request_id, value } if request_id == id => {
                                    if let Some(found) = Keybindings::from_event(
                                        value,
                                        keybindings_path.as_deref(),
                                    ) {
                                        keybindings_path = found.path.clone();
                                        publish(status, Status::Keybindings(Box::new(found)));
                                    }
                                    if theme_owner && let Some(themes) = environment_themes_from_config(value) {
                                        publish(status, Status::EnvironmentThemes {
                                            environment: environment.id.clone(),
                                            themes,
                                        });
                                    }
                                    if let Some(config) = project_server_config(&mut streamed_config, value) {
                                        publish_catalog(config.clone(), status);
                                        if let Err(error) = preview_watches.configure(
                                            config, selected.as_deref(), &mut session, &mut sink,
                                            &environment.id, status,
                                        ).await {
                                            return error;
                                        }
                                    }
                                    continue;
                                }
                                Event::Failed {
                                    request_id,
                                    message,
                                    ..
                                } if request_id == id => {
                                    eprintln!("[rpc] the server config stream failed: {message}");
                                    config_stream = None;
                                    continue;
                                }
                                Event::Done { request_id, .. } if request_id == id => {
                                    config_stream = None;
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        if let Some(id) = &terminal_metadata_stream
                            && request_id(&event) == Some(id.as_str())
                        {
                            match event {
                                Event::Item { value, .. } => {
                                    if let Ok(event) =
                                        serde_json::from_value::<crate::terminal_metadata::Event>(
                                            value,
                                        )
                                    {
                                        terminal_metadata.apply(event);
                                        publish(
                                            status,
                                            Status::TerminalMetadata {
                                                environment: environment.id.clone(),
                                                running_by_thread: terminal_metadata
                                                    .running_by_thread(),
                                            },
                                        );
                                    }
                                }
                                Event::Done { .. } | Event::Failed { .. } => {
                                    terminal_metadata_stream = None;
                                    terminal_metadata = Default::default();
                                    publish(
                                        status,
                                        Status::TerminalMetadata {
                                            environment: environment.id.clone(),
                                            running_by_thread: Default::default(),
                                        },
                                    );
                                }
                                _ => {}
                            }
                            continue;
                        }
                        if config_request.as_ref().is_some_and(|id| request_id(&event) == Some(id)) {
                            config_request = None;
                            match event {
                                Event::Done { value, .. } if streamed_config.is_none() => {
                                    if let Err(error) = preview_watches.configure(
                                        &value, selected.as_deref(), &mut session, &mut sink,
                                        &environment.id, status,
                                    ).await {
                                        return error;
                                    }
                                    publish_catalog(value, status);
                                }
                                Event::Failed { message, .. } => {
                                    eprintln!("[rpc] could not load providers: {message}");
                                }
                                _ => {}
                            }
                            continue;
                        }
                        if let Some(cwd) = request_id(&event).and_then(|id| diffs.remove(id)) {
                            publish_diff(cwd, event, status);
                            continue;
                        }
                        let event = match route_call(&mut calls, &mut desktop_commits, event, status) {
                            RoutedCall::Other(event) => event,
                            RoutedCall::Handled => continue,
                            RoutedCall::CommitDesktopUpdate { token, request_id } => {
                                let payload = ServerCommitDesktopUpdatePayload { request_id };
                                match session.request::<ServerCommitDesktopUpdate>(&payload) {
                                    Ok((id, frame)) => {
                                        desktop_commits.insert(id, token);
                                        if let Err(error) = sink.send(Message::text(frame)).await {
                                            return error.to_string();
                                        }
                                    }
                                    Err(error) => {
                                        crate::server_maintenance::on_desktop_commit_failure(token, error);
                                    }
                                }
                                continue;
                            }
                        };
                        if let Some(root) = request_id(&event).and_then(|id| branches.remove(id)) {
                            publish_branch(root, event, status);
                            continue;
                        }
                        if route_add(&mut adds, &event, status) {
                            continue;
                        }
                        if settle(&mut pending, &event) {
                            continue;
                        }
                        if let Some(reason) = handle(event, &shell_request_id, &mut shell, environment, status) {
                            return reason;
                        }
                    }
                }
                Some(Ok(_)) => deadline = Instant::now() + PING_TIMEOUT,
            }
        }
    }
}

type Sink = SplitSink<Socket, Message>;

#[derive(Default)]
struct PreviewWatches {
    browser_stream: Option<String>,
    device_stream: Option<String>,
    browser_enabled: Option<bool>,
    device_enabled: Option<bool>,
    lists: HashMap<String, PendingBrowserList>,
    listed_threads: HashSet<String>,
    last_devices: Option<DeviceSnapshot>,
}

struct PendingBrowserList {
    thread_id: String,
    events: Vec<BrowserEvent>,
}

impl PreviewWatches {
    async fn configure(
        &mut self,
        config: &serde_json::Value,
        selected: Option<&str>,
        session: &mut Session,
        sink: &mut Sink,
        environment: &str,
        status: &StatusSender,
    ) -> Result<(), String> {
        let browser =
            config["environment"]["capabilities"]["serverBrowser"].as_bool() == Some(true);
        if self.browser_enabled != Some(browser) {
            self.browser_enabled = Some(browser);
            Self::publish(environment, preview::Update::BrowserReset, status);
            if browser {
                self.browser_stream =
                    Some(Self::subscribe::<preview::SubscribeBrowser>(session, sink).await?);
                self.list(selected, session, sink).await?;
            } else {
                self.lists.clear();
                self.listed_threads.clear();
                Self::stop(self.browser_stream.take(), session, sink).await?;
            }
        }
        let settings = &config["settings"];
        let device = settings["enableDeviceSupport"].as_bool() == Some(true)
            && settings["enableAgentDeviceAccess"].as_bool() == Some(true);
        if self.device_enabled != Some(device) {
            self.device_enabled = Some(device);
            self.last_devices = None;
            Self::publish(environment, preview::Update::DeviceReset, status);
            if device {
                self.device_stream =
                    Some(Self::subscribe::<SubscribeDeviceState>(session, sink).await?);
            } else {
                Self::stop(self.device_stream.take(), session, sink).await?;
            }
        }
        Ok(())
    }

    async fn subscribe<M: crate::rpc::Method<Payload = serde_json::Value>>(
        session: &mut Session,
        sink: &mut Sink,
    ) -> Result<String, String> {
        let (id, frame) = session.request::<M>(&serde_json::json!({}))?;
        sink.send(Message::text(frame))
            .await
            .map_err(|error| error.to_string())?;
        Ok(id)
    }

    async fn stop(
        id: Option<String>,
        session: &mut Session,
        sink: &mut Sink,
    ) -> Result<(), String> {
        if let Some(id) = id {
            sink.send(Message::text(session.interrupt(&id)))
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    async fn list(
        &mut self,
        thread_id: Option<&str>,
        session: &mut Session,
        sink: &mut Sink,
    ) -> Result<(), String> {
        let Some(thread_id) = thread_id.filter(|_| self.browser_stream.is_some()) else {
            return Ok(());
        };
        if self.listed_threads.contains(thread_id)
            || self.lists.values().any(|list| list.thread_id == thread_id)
        {
            return Ok(());
        }
        let (id, frame) = session
            .request::<preview::ListBrowsers>(&serde_json::json!({"threadId": thread_id}))?;
        sink.send(Message::text(frame))
            .await
            .map_err(|error| error.to_string())?;
        self.lists.insert(
            id,
            PendingBrowserList {
                thread_id: thread_id.to_owned(),
                events: Vec::new(),
            },
        );
        Ok(())
    }

    fn route(&mut self, event: &Event, environment: &str, status: &StatusSender) -> bool {
        let stream_id = match event {
            Event::Item { request_id, .. } => Some(request_id.as_str()),
            _ => request_id(event),
        };
        if self
            .browser_stream
            .as_deref()
            .is_some_and(|id| stream_id == Some(id))
        {
            match event {
                Event::Item { value, .. } => {
                    if let Ok(event) = serde_json::from_value::<BrowserEvent>(value.clone()) {
                        if let Some(list) = self
                            .lists
                            .values_mut()
                            .find(|list| list.thread_id == event.thread_id)
                        {
                            list.events.push(event);
                        } else {
                            Self::publish(
                                environment,
                                preview::Update::BrowserEvent(event),
                                status,
                            );
                        }
                    }
                }
                Event::Failed { .. } | Event::Done { .. } => {
                    self.browser_stream = None;
                    self.lists.clear();
                    self.listed_threads.clear();
                    Self::publish(environment, preview::Update::BrowserReset, status);
                }
                _ => {}
            }
            return true;
        }
        if self
            .device_stream
            .as_deref()
            .is_some_and(|id| stream_id == Some(id))
        {
            match event {
                Event::Item { value, .. } => {
                    if let Ok(snapshot) = serde_json::from_value::<DeviceSnapshot>(value.clone())
                        && self.last_devices.as_ref() != Some(&snapshot)
                    {
                        self.last_devices = Some(snapshot.clone());
                        Self::publish(environment, preview::Update::Devices(snapshot), status);
                    }
                }
                Event::Failed { .. } | Event::Done { .. } => {
                    self.device_stream = None;
                    self.last_devices = None;
                    Self::publish(environment, preview::Update::DeviceReset, status);
                }
                _ => {}
            }
            return true;
        }
        let Some(pending) = request_id(event).and_then(|id| self.lists.remove(id)) else {
            return false;
        };
        let mut events = pending.events;
        if let Event::Done { value, .. } = event
            && let Ok(list) = serde_json::from_value::<BrowserList>(value.clone())
        {
            self.listed_threads.insert(pending.thread_id.clone());
            // The list already represents earlier events, including tabs dismissed before reconnect.
            events.retain(|event| {
                event.server_epoch == list.server_epoch && event.revision > list.revision
            });
            Self::publish(
                environment,
                preview::Update::BrowserList {
                    thread_id: pending.thread_id,
                    list,
                },
                status,
            );
        }
        for event in events {
            Self::publish(environment, preview::Update::BrowserEvent(event), status);
        }
        true
    }

    fn publish(environment: &str, update: preview::Update, status: &StatusSender) {
        publish(
            status,
            Status::Preview {
                environment: environment.to_owned(),
                update: Box::new(update),
            },
        );
    }
}

/// The open thread subscriptions, and the interrupted ones whose last frames still arrive.
#[derive(Default)]
struct Threads {
    open: HashMap<u64, OpenThread>,
    /// Secondary subscriptions for attached side-panel threads.
    extra: HashMap<String, OpenThread>,
    stale: HashSet<String>,
}

struct OpenThread {
    thread_id: String,
    request_id: String,
    state: ThreadState,
}

impl Threads {
    /// Switches one subscription to `wanted`, interrupting its previous one.
    async fn select(
        &mut self,
        key: u64,
        wanted: Option<&str>,
        session: &mut Session,
        sink: &mut Sink,
    ) -> Result<(), String> {
        if self.open.get(&key).map(|open| open.thread_id.as_str()) == wanted {
            return Ok(());
        }
        if let Some(open) = self.open.remove(&key) {
            let frame = session.interrupt(&open.request_id);
            self.stale.insert(open.request_id);
            sink.send(Message::text(frame))
                .await
                .map_err(|error| error.to_string())?;
        }
        let Some(thread_id) = wanted else {
            return Ok(());
        };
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
            thread_id: thread_id.to_owned(),
        };
        let (request_id, frame) = session.request::<SubscribeThread>(&payload)?;
        self.open.insert(
            key,
            OpenThread {
                thread_id: thread_id.to_owned(),
                request_id,
                state: ThreadState::default(),
            },
        );
        sink.send(Message::text(frame))
            .await
            .map_err(|error| error.to_string())
    }

    /// Adds or removes a secondary subscription without disturbing the main thread.
    async fn watch(
        &mut self,
        thread_id: &str,
        watch: bool,
        session: &mut Session,
        sink: &mut Sink,
    ) -> Result<(), String> {
        if !watch {
            if let Some(open) = self.extra.remove(thread_id) {
                let frame = session.interrupt(&open.request_id);
                self.stale.insert(open.request_id);
                sink.send(Message::text(frame))
                    .await
                    .map_err(|error| error.to_string())?;
            }
            return Ok(());
        }
        if self.extra.contains_key(thread_id) {
            return Ok(());
        }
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
            thread_id: thread_id.to_owned(),
        };
        let (request_id, frame) = session.request::<SubscribeThread>(&payload)?;
        self.extra.insert(
            thread_id.to_owned(),
            OpenThread {
                thread_id: thread_id.to_owned(),
                request_id,
                state: ThreadState::default(),
            },
        );
        sink.send(Message::text(frame))
            .await
            .map_err(|error| error.to_string())
    }

    /// Consumes the events of thread requests, publishing the transcript; hands back the rest.
    fn route(&mut self, event: Event, status: &StatusSender) -> Option<Event> {
        let id = match &event {
            Event::Item { request_id, .. }
            | Event::Done { request_id, .. }
            | Event::Failed { request_id, .. } => request_id.clone(),
            _ => return Some(event),
        };
        if self.stale.contains(&id) {
            if !matches!(event, Event::Item { .. }) {
                self.stale.remove(&id);
            }
            return None;
        }
        if let Some(open) = self.extra.values_mut().find(|open| open.request_id == id) {
            let thread_id = open.thread_id.clone();
            let mut remove = false;
            match event {
                Event::Item { value, .. } => {
                    if open.state.apply(&value) && open.state.is_seeded() {
                        publish(
                            status,
                            Status::ThreadWatch {
                                id: thread_id.clone(),
                                transcript: Ok(open.state.entries()),
                            },
                        );
                    }
                }
                Event::Failed { message, .. } => {
                    remove = true;
                    publish(
                        status,
                        Status::ThreadWatch {
                            id: thread_id.clone(),
                            transcript: Err(message),
                        },
                    );
                }
                _ => remove = true,
            }
            if remove {
                self.extra.remove(&thread_id);
            }
            return None;
        }
        let Some(key) = self
            .open
            .iter()
            .find(|(_, open)| open.request_id == id)
            .map(|(key, _)| *key)
        else {
            return Some(event);
        };
        let thread_id = self
            .open
            .get(&key)
            .expect("the open subscription")
            .thread_id
            .clone();
        match event {
            Event::Item { value, .. } => {
                let open = self.open.get_mut(&key).expect("the open subscription");
                let seeded = open.state.is_seeded();
                let revision = open.state.details_revision();
                let entries_changed = open.state.apply(&value);
                if open.state.is_seeded() {
                    if entries_changed {
                        publish(
                            status,
                            Status::Thread {
                                key,
                                id: thread_id.clone(),
                                transcript: Ok(open.state.entries()),
                            },
                        );
                    }
                    if !seeded || open.state.details_revision() != revision {
                        publish(
                            status,
                            Status::ThreadDetails {
                                key,
                                id: thread_id,
                                details: open.state.details().clone(),
                            },
                        );
                    }
                }
            }
            Event::Failed { message, .. } => {
                self.open.remove(&key);
                publish(
                    status,
                    Status::Thread {
                        key,
                        id: thread_id,
                        transcript: Err(message),
                    },
                );
            }
            _ => {
                self.open.remove(&key);
            }
        }
        None
    }
}

/// The open version control subscription, and the interrupted ones whose last frames still arrive.
#[derive(Default)]
struct VcsWatch {
    open: Option<OpenVcs>,
    stale: HashSet<String>,
}

struct OpenVcs {
    cwd: String,
    request_id: String,
    status: Option<VcsStatus>,
}

impl VcsWatch {
    /// Switches the subscription to `wanted`, interrupting the previous one.
    async fn select(
        &mut self,
        wanted: Option<&str>,
        session: &mut Session,
        sink: &mut Sink,
    ) -> Result<(), String> {
        if self.open.as_ref().map(|open| open.cwd.as_str()) == wanted {
            return Ok(());
        }
        if let Some(open) = self.open.take() {
            let frame = session.interrupt(&open.request_id);
            self.stale.insert(open.request_id);
            sink.send(Message::text(frame))
                .await
                .map_err(|error| error.to_string())?;
        }
        let Some(cwd) = wanted else {
            return Ok(());
        };
        let (request_id, frame) =
            session.request::<SubscribeVcsStatus>(&serde_json::json!({ "cwd": cwd }))?;
        self.open = Some(OpenVcs {
            cwd: cwd.to_owned(),
            request_id,
            status: None,
        });
        sink.send(Message::text(frame))
            .await
            .map_err(|error| error.to_string())
    }

    /// Consumes the events of status requests, publishing the merged status; hands back the rest.
    fn route(&mut self, event: Event, status: &StatusSender) -> Option<Event> {
        let id = match &event {
            Event::Item { request_id, .. }
            | Event::Done { request_id, .. }
            | Event::Failed { request_id, .. } => request_id.clone(),
            _ => return Some(event),
        };
        if self.stale.contains(&id) {
            if !matches!(event, Event::Item { .. }) {
                self.stale.remove(&id);
            }
            return None;
        }
        let Some(open) = self.open.as_mut().filter(|open| open.request_id == id) else {
            return Some(event);
        };
        let cwd = open.cwd.clone();
        match event {
            Event::Item { value, .. } => {
                if let Some(next) = VcsStatus::apply(open.status.as_ref(), &value) {
                    open.status = Some(next.clone());
                    publish(
                        status,
                        Status::Vcs {
                            cwd,
                            status: Some(next),
                        },
                    );
                }
            }
            Event::Failed { message, .. } => {
                eprintln!("[rpc] could not watch the status of {cwd}: {message}");
                self.open = None;
                publish(status, Status::Vcs { cwd, status: None });
            }
            _ => {
                self.open = None;
                publish(status, Status::Vcs { cwd, status: None });
            }
        }
        None
    }
}

/// The open terminal attachments, and the interrupted ones whose last frames still arrive.
#[derive(Default)]
struct Terminals {
    open: Vec<OpenTerminal>,
    stale: HashSet<String>,
}

struct OpenTerminal {
    target: Target,
    request_id: String,
}

impl Terminals {
    /// Attaches exactly `wanted`, interrupting the rest. Detaching leaves a shell running on the
    /// server; attaching to a target again replays its history.
    async fn select(
        &mut self,
        wanted: &[Target],
        session: &mut Session,
        sink: &mut Sink,
    ) -> Result<(), String> {
        let (keep, dropped): (Vec<_>, Vec<_>) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|open| wanted.contains(&open.target));
        self.open = keep;
        for open in dropped {
            let frame = session.interrupt(&open.request_id);
            self.stale.insert(open.request_id);
            sink.send(Message::text(frame))
                .await
                .map_err(|error| error.to_string())?;
        }
        for target in wanted {
            if self.open.iter().any(|open| &open.target == target) {
                continue;
            }
            let (request_id, frame) =
                session.request::<TerminalAttach>(&target.attach_payload())?;
            self.open.push(OpenTerminal {
                target: target.clone(),
                request_id,
            });
            sink.send(Message::text(frame))
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// Consumes the events of the attach requests, publishing each; hands back the rest.
    fn route(&mut self, event: Event, status: &StatusSender) -> Option<Event> {
        let id = match &event {
            Event::Item { request_id, .. }
            | Event::Done { request_id, .. }
            | Event::Failed { request_id, .. } => request_id.clone(),
            _ => return Some(event),
        };
        if self.stale.contains(&id) {
            if !matches!(event, Event::Item { .. }) {
                self.stale.remove(&id);
            }
            return None;
        }
        let Some(index) = self.open.iter().position(|open| open.request_id == id) else {
            return Some(event);
        };
        let target = self.open[index].target.clone();
        let event = match event {
            Event::Item { value, .. } => terminal::decode_event(&value)?,
            Event::Failed { message, .. } => {
                self.open.remove(index);
                terminal::Event::Error(message)
            }
            _ => {
                self.open.remove(index);
                terminal::Event::Closed
            }
        };
        publish(
            status,
            Status::Terminal {
                thread_id: target.thread_id,
                terminal_id: target.terminal_id,
                event,
            },
        );
        None
    }
}

/// A project id in the UUID v4 text form the web mints.
pub fn new_project_id() -> String {
    let mut bytes = [0u8; 16];
    // A failed read leaves zeros, and the server rejects an id that is already a project.
    let _ = getrandom::fill(&mut bytes);
    uuid_v4(bytes)
}

fn uuid_v4(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

pub fn command_id() -> String {
    let mut bytes = [0u8; 8];
    // A failed read leaves zeros, and the server rejects a repeated command id rather than applying it twice.
    let _ = getrandom::fill(&mut bytes);
    format!("gpui-{}", hex::encode(bytes))
}

fn request_id(event: &Event) -> Option<&str> {
    match event {
        Event::Done { request_id, .. } | Event::Failed { request_id, .. } => Some(request_id),
        _ => None,
    }
}

fn owns(event: &Event, id: &str) -> bool {
    match event {
        Event::Item { request_id, .. } => request_id == id,
        _ => request_id(event) == Some(id),
    }
}

enum RoutedCall {
    Handled,
    Other(Event),
    CommitDesktopUpdate { token: u64, request_id: String },
}

/// A desktop preparation hands the commit back to the same socket.
fn route_call(
    calls: &mut HashMap<String, u64>,
    desktop_commits: &mut HashMap<String, u64>,
    event: Event,
    status: &StatusSender,
) -> RoutedCall {
    let (id, answer) = match event {
        Event::Item { request_id, value } => (request_id, CallEvent::Progress(value)),
        Event::Done { request_id, value } => (request_id, CallEvent::Done(value)),
        Event::Failed {
            request_id,
            message,
            ..
        } => (request_id, CallEvent::Failed(message)),
        other => return RoutedCall::Other(other),
    };
    if let Some(&token) = desktop_commits.get(&id) {
        if !matches!(answer, CallEvent::Progress(_)) {
            desktop_commits.remove(&id);
        }
        if let CallEvent::Failed(message) = answer {
            crate::server_maintenance::on_desktop_commit_failure(token, message);
        }
        return RoutedCall::Handled;
    }
    let Some(token) = calls.get(&id).copied() else {
        return RoutedCall::Other(match answer {
            CallEvent::Progress(value) => Event::Item {
                request_id: id,
                value,
            },
            CallEvent::Done(value) => Event::Done {
                request_id: id,
                value,
            },
            CallEvent::Failed(message) => Event::Failed {
                request_id: id,
                message,
                error: None,
            },
        });
    };
    if !matches!(answer, CallEvent::Progress(_)) {
        calls.remove(&id);
    }
    if crate::server_maintenance::owns(token) {
        if let Some(request_id) = crate::server_maintenance::on_call(token, answer) {
            return RoutedCall::CommitDesktopUpdate { token, request_id };
        }
        return RoutedCall::Handled;
    }
    publish(
        status,
        Status::Call {
            token,
            event: answer,
        },
    );
    RoutedCall::Handled
}

/// The peer-link twin of `route_call`: it keeps the typed error the batch outcomes classify.
fn route_peer_call(
    calls: &mut HashMap<String, u64>,
    event: Event,
    status: &StatusSender,
) -> Option<Event> {
    let (id, event) = match event {
        Event::Done { request_id, value } => (request_id, LinkCallEvent::Done(value)),
        Event::Failed {
            request_id,
            message,
            error,
        } => (request_id, LinkCallEvent::Failed { message, error }),
        other => return Some(other),
    };
    let Some(token) = calls.remove(&id) else {
        return Some(match event {
            LinkCallEvent::Done(value) => Event::Done {
                request_id: id,
                value,
            },
            LinkCallEvent::Failed { message, error } => Event::Failed {
                request_id: id,
                message,
                error,
            },
        });
    };
    publish(status, Status::PeerLinkCall { token, event });
    None
}

/// Publishes the branch of a workspace root; a failure leaves the strip without git controls.
fn publish_branch(root: String, event: Event, status: &StatusSender) {
    let branch = match event {
        Event::Done { value, .. } => Branch::decode(&value),
        Event::Failed { message, .. } => {
            eprintln!("[rpc] could not load the branch of {root}: {message}");
            None
        }
        _ => return,
    };
    publish(status, Status::Branch { root, branch });
}

/// The web's `branchDiffPreviewInput` for the unstaged scope.
fn diff_query(cwd: &str) -> serde_json::Value {
    serde_json::json!({
        "cwd": cwd,
        "sourceKind": "working-tree",
        "ignoreWhitespace": false,
    })
}

/// Publishes a directory's diff, or the reason it could not be loaded.
fn publish_diff(cwd: String, event: Event, status: &StatusSender) {
    let diff = match event {
        Event::Done { value, .. } => {
            diff::Preview::decode(&value).ok_or_else(|| "The server sent no diff.".to_owned())
        }
        Event::Failed { message, .. } => Err(message),
        _ => return,
    };
    publish(status, Status::Diff { cwd, diff });
}

fn environment_themes_from_config(
    event: &serde_json::Value,
) -> Option<Vec<crate::settings_themes::ThemeDefinition>> {
    let themes = match event["type"].as_str()? {
        "environmentThemesUpdated" => event["payload"]["themes"].as_array()?,
        "snapshot" => {
            let config = event["config"].as_object()?;
            if let Some(themes) = config
                .get("environmentThemes")
                .and_then(|value| value.as_array())
            {
                themes
            } else if event["config"]["environment"]["capabilities"]["environmentThemes"] == true {
                // A capable server delivers its authoritative catalog after the snapshot.
                return None;
            } else {
                return Some(Vec::new());
            }
        }
        _ => return None,
    };
    Some(
        themes
            .iter()
            .filter_map(|theme| crate::settings_themes::parse_environment_theme(theme).ok())
            .collect(),
    )
}

fn project_server_config<'a>(
    current: &'a mut Option<serde_json::Value>,
    event: &serde_json::Value,
) -> Option<&'a serde_json::Value> {
    let field = match event["type"].as_str()? {
        "snapshot" => {
            let config = event.get("config")?.as_object()?;
            *current = Some(serde_json::Value::Object(config.clone()));
            return current.as_ref();
        }
        "providerStatuses" => "providers",
        "settingsUpdated" => "settings",
        _ => return None,
    };
    let next = event.get("payload")?.get(field)?;
    let config = current.as_mut()?;
    if config.get(field) == Some(next) {
        return None;
    }
    config[field] = next.clone();
    Some(config)
}

fn publish_catalog(value: serde_json::Value, status: &StatusSender) {
    match Catalog::decode(value) {
        Ok(catalog) => publish(status, Status::Providers(Box::new(catalog))),
        Err(error) => eprintln!("[rpc] unreadable provider config: {error}"),
    }
}

/// Publishes the outcome of an add project request; true when `event` was one.
fn route_add(adds: &mut HashMap<String, String>, event: &Event, status: &StatusSender) -> bool {
    match event {
        Event::Done { request_id, .. } => adds.remove(request_id).is_some_and(|project_id| {
            publish(status, Status::ProjectAdded(project_id));
            true
        }),
        Event::Failed {
            request_id,
            message,
            ..
        } => adds.remove(request_id).is_some_and(|_| {
            publish(status, Status::ProjectFailed(message.clone()));
            true
        }),
        _ => false,
    }
}

/// Consumes the outcome of an action's request, logging a failure; true when `event` was one.
fn settle(pending: &mut HashMap<String, &'static str>, event: &Event) -> bool {
    match event {
        Event::Done { request_id, .. } => pending.remove(request_id).is_some(),
        Event::Failed {
            request_id,
            message,
            ..
        } => pending.remove(request_id).is_some_and(|what| {
            eprintln!("[rpc] could not {what}: {message}");
            true
        }),
        _ => false,
    }
}

/// Applies one event; `Some(reason)` means the subscription is over and the socket should reopen.
fn handle(
    event: Event,
    shell_request_id: &str,
    shell: &mut ShellState,
    environment: &Environment,
    status: &StatusSender,
) -> Option<String> {
    if !owns(&event, shell_request_id) && !matches!(&event, Event::Defect(_)) {
        return None;
    }
    match event {
        Event::Item { value, .. } => match serde_json::from_value::<ShellItem>(value) {
            Ok(item) => {
                let change = shell.archive_change(&item);
                if shell.apply(item) && shell.is_seeded() {
                    if let Some(change) = change {
                        publish(
                            status,
                            Status::ArchiveChanged {
                                environment: None,
                                change,
                            },
                        );
                    }
                    publish(
                        status,
                        Status::Connected {
                            label: environment.label.clone(),
                            machine: environment.machine,
                            can_pin: environment.project_organization,
                            environment_id: environment.id.clone(),
                            shell: Some(shell.view()),
                        },
                    );
                }
                None
            }
            Err(error) => Some(format!("unreadable shell item: {error}")),
        },
        Event::Done { .. } => Some("shell stream ended".to_owned()),
        Event::Failed { message, .. } => Some(format!("shell stream failed: {message}")),
        Event::Defect(message) => Some(format!("server defect: {message}")),
        Event::Pong | Event::Ignored => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::credentials::CredentialStore;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct DirectPairingStub {
        base: String,
        token_hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        stop: std::sync::mpsc::Sender<()>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for DirectPairingStub {
        fn drop(&mut self) {
            let _ = self.stop.send(());
            let _ = std::net::TcpStream::connect(self.base.trim_start_matches("http://"));
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn direct_pairing_stub(environment_id: &str, label: &str) -> DirectPairingStub {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("addr"));
        let token_hits = std::sync::Arc::new(AtomicUsize::new(0));
        let hits = token_hits.clone();
        let (stop, stop_rx) = std::sync::mpsc::channel();
        let environment_id = environment_id.to_owned();
        let label = label.to_owned();
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_rx.try_recv().is_ok() {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let request = String::from_utf8_lossy(&buf);
                let body = if request.starts_with("GET /.well-known/t3/environment") {
                    format!(r#"{{"environmentId":"{environment_id}","label":"{label}"}}"#)
                } else if request.starts_with("POST /api/auth/pairing-token") {
                    r#"{"id":"code-id","credential":"one-time","expiresAt":"2099-01-01T00:00:00Z"}"#
                        .to_owned()
                } else if request.starts_with("POST /oauth/token") {
                    hits.fetch_add(1, Ordering::SeqCst);
                    r#"{"access_token":"dpop-token","expires_in":3600}"#.to_owned()
                } else {
                    let body = "not found";
                    let response = format!(
                        "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                    continue;
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                if stop_rx.try_recv().is_ok() {
                    break;
                }
            }
        });
        DirectPairingStub {
            base,
            token_hits,
            stop,
            thread: Some(thread),
        }
    }

    #[tokio::test]
    async fn direct_pairing_mints_redeems_and_saves_a_dpop_session() {
        let stub = direct_pairing_stub("env-direct", "Direct");
        let store = std::sync::Arc::new(crate::credentials::MemoryStore::default());
        let http = EnvironmentHttp {
            client: auth::http_client(),
            base: stub.base.clone(),
            auth: ConnectionAuth::Bearer("live-session".into()),
        };
        let key = std::sync::Arc::new(crate::dpop::DpopKey::generate().expect("key"));
        let value = pair_route_direct_with_key(
            &http,
            Some(store.clone()),
            "env-direct",
            "learned:env-direct:https://box.example",
            &stub.base,
            key,
        )
        .await
        .expect("paired");
        assert_eq!(value["environmentId"], "env-direct");
        assert_eq!(stub.token_hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        let saved = store.load("env-direct").expect("load").expect("saved");
        let dpop = saved.dpop.expect("dpop");
        assert_eq!(dpop.access_token, "dpop-token");
        assert!(dpop.expires_at_ms.is_some());
        assert_eq!(saved.http_base, stub.base);
        assert!(saved.token.is_empty());
    }

    #[tokio::test]
    async fn direct_pairing_checks_the_machine_before_redeeming_the_code() {
        let stub = direct_pairing_stub("other", "Other");
        let store = std::sync::Arc::new(crate::credentials::MemoryStore::default());
        let http = EnvironmentHttp {
            client: auth::http_client(),
            base: stub.base.clone(),
            auth: ConnectionAuth::Bearer("live-session".into()),
        };
        let key = std::sync::Arc::new(crate::dpop::DpopKey::generate().expect("key"));
        let error = pair_route_direct_with_key(
            &http,
            Some(store.clone()),
            "env-direct",
            "learned:env-direct:https://box.example",
            &stub.base,
            key,
        )
        .await
        .expect_err("different machine");
        assert_eq!(
            error,
            "That address reaches Other, a different machine. Add it as its own environment instead."
        );
        assert_eq!(stub.token_hits.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(store.load("env-direct").expect("load").is_none());
    }

    #[test]
    fn lifecycle_events_do_not_end_the_shell_subscription() {
        let mut session = Session::new();
        let (shell_id, _) = session
            .request::<SubscribeShell>(&SubscribeShellPayload::default())
            .unwrap();
        let (lifecycle_id, _) = session
            .request::<crate::rpc::SubscribeServerLifecycle>(&json!({}))
            .unwrap();
        let lifecycle_chunk = json!({
            "_tag": "Chunk", "requestId": lifecycle_id,
            "values": [{"version": 1, "sequence": 1, "type": "hello", "payload": {}}],
        });
        let lifecycle = session
            .react(&lifecycle_chunk.to_string())
            .events
            .pop()
            .unwrap();
        assert!(owns(&lifecycle, &lifecycle_id));
        let mut shell = ShellState::default();
        let (status, updates) = async_channel::unbounded();
        let environment = Environment {
            id: "environment".into(),
            label: "Local".into(),
            machine: MachineKind::Desktop,
            detected_machine: None,
            environment_name: false,
            environment_icon: false,
            project_organization: false,
            peer_link_pairing_codes: false,
            session_key_pairing: false,
            access_token_renewal: false,
        };
        assert!(handle(lifecycle, &shell_id, &mut shell, &environment, &status).is_none());
        assert!(updates.is_empty());
        let shell_chunk = json!({
            "_tag": "Chunk", "requestId": shell_id,
            "values": [{"kind": "snapshot", "snapshot": {
                "schemaVersion": 2, "snapshotSequence": 0,
                "projects": [], "threads": [], "archivedThreads": []
            }}],
        });
        let snapshot = session
            .react(&shell_chunk.to_string())
            .events
            .pop()
            .unwrap();
        assert!(handle(snapshot, &shell_id, &mut shell, &environment, &status).is_none());
        assert!(matches!(
            updates.try_recv(),
            Ok(Status::Connected { shell: Some(_), .. })
        ));
    }

    #[test]
    fn preview_watches_route_rpc_frames_and_reconcile_the_first_browser_list() {
        let mut session = Session::new();
        let (browser_stream, frame) = session
            .request::<preview::SubscribeBrowser>(&json!({}))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&frame).unwrap()["tag"],
            "subscribePreviewEvents"
        );
        let (request_id, frame) = session
            .request::<preview::ListBrowsers>(&json!({"threadId": "thread-1"}))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&frame).unwrap()["tag"],
            "preview.list"
        );
        let (device_stream, frame) = session.request::<SubscribeDeviceState>(&json!({})).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&frame).unwrap()["tag"],
            "subscribeDeviceState"
        );
        let mut watches = PreviewWatches {
            browser_stream: Some(browser_stream.clone()),
            device_stream: Some(device_stream.clone()),
            lists: HashMap::from([(
                request_id.clone(),
                PendingBrowserList {
                    thread_id: "thread-1".into(),
                    events: Vec::new(),
                },
            )]),
            ..PreviewWatches::default()
        };
        let (sender, updates) = async_channel::unbounded();
        let chunk = |revision| {
            json!({
                "_tag": "Chunk", "requestId": browser_stream,
                "values": [{
                    "type": "closed", "threadId": "thread-1", "tabId": "tab-1", "revision": revision, "serverEpoch": "epoch"
                }],
            })
        };
        let route =
            |session: &mut Session, watches: &mut PreviewWatches, frame: serde_json::Value| {
                for event in session.react(&frame.to_string()).events {
                    assert!(watches.route(&event, "linked", &sender));
                }
            };
        route(&mut session, &mut watches, chunk(3));
        route(&mut session, &mut watches, chunk(4));
        assert!(updates.is_empty());
        route(
            &mut session,
            &mut watches,
            json!({
                "_tag": "Exit", "requestId": request_id, "exit": { "_tag": "Success",
                    "value": {"serverEpoch": "epoch", "revision": 3, "sessions": []}
                },
            }),
        );
        let Status::Preview {
            environment,
            update,
        } = updates.try_recv().unwrap()
        else {
            panic!("preview list status");
        };
        assert_eq!(environment, "linked");
        assert!(
            matches!(*update, preview::Update::BrowserList { ref thread_id, ref list }
            if thread_id == "thread-1" && list.revision == 3)
        );
        let Status::Preview { update, .. } = updates.try_recv().unwrap() else {
            panic!("browser event status");
        };
        assert!(matches!(*update, preview::Update::BrowserEvent(ref event) if event.revision == 4));
        assert!(updates.is_empty());

        let device_snapshot = json!({
            "_tag": "Chunk", "requestId": device_stream, "values": [{"devices": [], "sessions": []}],
        });
        route(&mut session, &mut watches, device_snapshot.clone());
        route(&mut session, &mut watches, device_snapshot);
        assert!(
            matches!(updates.try_recv().unwrap(), Status::Preview { update, .. }
            if matches!(*update, preview::Update::Devices(_)))
        );
        assert!(updates.is_empty());
    }

    pub(crate) async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
        let mut data = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let count = socket.read(&mut buffer).await.expect("read request");
            if count == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..count]);
            let Some(header_end) = data.windows(4).position(|window| window == b"\r\n\r\n") else {
                continue;
            };
            let headers = String::from_utf8_lossy(&data[..header_end]).to_ascii_lowercase();
            let length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if data.len() >= header_end + 4 + length {
                break;
            }
        }
        String::from_utf8(data).expect("utf-8 request")
    }

    pub(crate) async fn write_http_response(
        socket: &mut tokio::net::TcpStream,
        status: u16,
        body: &str,
    ) {
        let reason = if status == 200 { "OK" } else { "Forbidden" };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket
            .write_all(response.as_bytes())
            .await
            .expect("write response");
    }

    #[tokio::test]
    async fn pull_request_diff_uses_the_authenticated_http_route() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let request = read_http_request(&mut socket).await;
            write_http_response(
                &mut socket,
                200,
                &json!({
                    "patch": "",
                    "truncated": false,
                    "nextCursor": null,
                    "generatedPaths": ["gen.ts"],
                })
                .to_string(),
            )
            .await;
            request
        });
        let http = EnvironmentHttp {
            client: auth::http_client(),
            base: format!("http://{address}"),
            auth: ConnectionAuth::Bearer("test-token".to_owned()),
        };
        let value = fetch_pull_request_diff(
            &http,
            &json!({"projectId": "project-1", "repository": "owner/repo", "number": 1}),
        )
        .await
        .expect("diff");
        assert_eq!(value["generatedPaths"][0], "gen.ts");
        let request = server.await.expect("server");
        assert!(request.starts_with("POST /api/pull-requests/diff HTTP/1.1"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer test-token")
        );
        assert!(request.contains("\"projectId\":\"project-1\""));
        assert!(request.contains("\"repository\":\"owner/repo\""));
    }

    #[tokio::test]
    async fn pull_request_diff_surfaces_the_permission_error() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let _ = read_http_request(&mut socket).await;
            write_http_response(
                &mut socket,
                403,
                &json!({
                    "_tag": "EnvironmentScopeRequiredError",
                    "code": "insufficient_scope",
                    "requiredScope": "orchestration:read",
                    "traceId": "trace",
                })
                .to_string(),
            )
            .await;
        });
        let http = EnvironmentHttp {
            client: auth::http_client(),
            base: format!("http://{address}"),
            auth: ConnectionAuth::Bearer("test-token".to_owned()),
        };
        let error = fetch_pull_request_diff(
            &http,
            &json!({"projectId": "project-1", "repository": "owner/repo", "number": 1}),
        )
        .await
        .expect_err("permission failure");
        server.await.expect("server");
        assert!(error.contains("orchestration:read"));
        assert!(error.contains("403"));
    }

    #[test]
    fn link_target_keeps_the_managed_tunnel_intent() {
        let publish = link_target("http://127.0.0.1:3773/", false).expect("publish target");
        assert_eq!(publish.provider_kind, "manual");
        assert_eq!(publish.http_base_url, "http://127.0.0.1:3773");
        assert_eq!(publish.ws_base_url, "ws://127.0.0.1:3773");
        assert_eq!(publish.origin_port, 3773);
        let managed = link_target("https://[::1]/", true).expect("managed target");
        assert_eq!(managed.provider_kind, "cloudflare_tunnel");
        assert_eq!(managed.ws_base_url, "wss://[::1]");
        assert_eq!(managed.origin_port, 443);
    }

    fn http_json(raw: &str) -> serde_json::Value {
        serde_json::from_str(raw.split("\r\n\r\n").nth(1).unwrap_or(""))
            .unwrap_or(serde_json::Value::Null)
    }

    async fn exercise_publish_link(
        managed: bool,
        response_environment: &str,
        response_kind: &str,
    ) -> (Result<(), String>, Vec<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let address = listener.local_addr().expect("address");
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let store = recorded.clone();
        let response_environment = response_environment.to_owned();
        let response_kind = response_kind.to_owned();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let request = read_http_request(&mut socket).await;
                if let Ok(mut recorded) = store.lock() {
                    recorded.push(request.clone());
                }
                let start = request.lines().next().unwrap_or("");
                let body = if start.contains("environment-link-challenges") {
                    json!({"challenge": "challenge-marker", "expiresAt": "2099-01-01T00:00:00Z"})
                        .to_string()
                } else if start.contains("/api/connect/link-proof") {
                    json!("proof-marker").to_string()
                } else if start.contains("/v1/client/environment-links") {
                    json!({
                        "ok": true,
                        "cloudUserId": "user-1",
                        "environmentId": response_environment,
                        "endpoint": {
                            "httpBaseUrl": "http://127.0.0.1",
                            "wsBaseUrl": "ws://127.0.0.1",
                            "providerKind": response_kind,
                        },
                        "endpointRuntime": null,
                        "relayIssuer": "https://relay.example",
                        "environmentCredential": "cred-marker",
                        "cloudMintPublicKey": "mint-key",
                    })
                    .to_string()
                } else if start.contains("/api/connect/relay-config") {
                    json!({"ok": true}).to_string()
                } else {
                    json!({"message": "unexpected"}).to_string()
                };
                let status = if body.contains("unexpected") {
                    404
                } else {
                    200
                };
                write_http_response(&mut socket, status, &body).await;
            }
        });
        let base = format!("http://{address}");
        let http = EnvironmentHttp {
            client: auth::http_client(),
            base: base.clone(),
            auth: ConnectionAuth::Bearer("env-token".to_owned()),
        };
        let relay = crate::relay::RelayClient::new(
            &base,
            Arc::new(crate::dpop::DpopKey::generate().expect("device key")),
        );
        let result =
            link_environment_with_relay(&http, &relay, "clerk-marker", "env-1", managed).await;
        server.abort();
        let recorded = recorded.lock().expect("recorded").clone();
        (result, recorded)
    }

    #[tokio::test]
    async fn publish_link_keeps_tunnel_intent_and_withholds_a_mismatched_credential() {
        let (linked, requests) = exercise_publish_link(false, "env-1", "manual").await;
        linked.expect("publish-only link");
        assert_eq!(requests.len(), 4);
        assert_eq!(http_json(&requests[0])["managedTunnelsEnabled"], false);
        assert_eq!(
            http_json(&requests[1])["endpoint"]["providerKind"],
            "manual"
        );
        assert_eq!(
            http_json(&requests[1])["origin"]["localHttpHost"],
            "127.0.0.1"
        );
        assert_eq!(http_json(&requests[2])["proof"], "proof-marker");
        assert_eq!(http_json(&requests[2])["managedTunnelsEnabled"], false);
        assert_eq!(
            http_json(&requests[3])["environmentCredential"],
            "cred-marker"
        );
        assert_eq!(
            http_json(&requests[3])["relayIssuer"],
            "https://relay.example"
        );
        assert!(
            requests
                .iter()
                .filter(|request| request.starts_with("POST /api/connect/"))
                .all(|request| !request.to_ascii_lowercase().contains("clerk-marker"))
        );

        let (managed, requests) = exercise_publish_link(true, "env-1", "cloudflare_tunnel").await;
        managed.expect("managed relink");
        assert_eq!(http_json(&requests[0])["managedTunnelsEnabled"], true);
        assert_eq!(
            http_json(&requests[1])["endpoint"]["providerKind"],
            "cloudflare_tunnel"
        );

        let (mismatched, requests) = exercise_publish_link(false, "other-env", "manual").await;
        let error = mismatched.expect_err("different environment");
        assert_eq!(
            error,
            "Relay returned credentials for a different environment."
        );
        assert!(!error.contains("cred-marker"));
        assert!(
            requests
                .iter()
                .all(|request| !request.contains("/api/connect/relay-config"))
        );

        let (provider, requests) = exercise_publish_link(false, "env-1", "cloudflare_tunnel").await;
        let error = provider.expect_err("different provider");
        assert_eq!(
            error,
            "Relay returned credentials for a different endpoint provider."
        );
        assert!(
            requests
                .iter()
                .all(|request| !request.contains("/api/connect/relay-config"))
        );
    }

    #[tokio::test]
    async fn retry_now_wakes_the_backoff_wait() {
        let signal = retry_signal("connection-retry-test");
        let waiter = tokio::spawn(async move {
            signal.notified().await;
        });
        retry_now("connection-retry-test");
        tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
            .await
            .expect("retry wakes the waiter")
            .expect("waiter task");
    }

    #[tokio::test]
    async fn connecting_status_precedes_the_new_permission_generation() {
        let (_actions, requests) = async_channel::unbounded();
        let (status, events) = async_channel::unbounded();
        let connection = tokio::spawn(async move {
            run(
                "http://",
                &Credential::Bearer("test session".to_owned()),
                &Environment {
                    id: "linked".to_owned(),
                    label: "Linked environment".to_owned(),
                    machine: MachineKind::Server,
                    detected_machine: Some(MachineKind::Server),
                    environment_name: false,
                    environment_icon: false,
                    project_organization: false,
                    peer_link_pairing_codes: false,
                    session_key_pairing: false,
                    access_token_renewal: false,
                },
                None,
                &requests,
                &status,
            )
            .await
        });

        let connecting = events.recv().await.unwrap();
        let permission = events.recv().await.unwrap();
        connection.abort();
        assert!(matches!(connecting, Status::Connecting));
        assert!(matches!(
            permission,
            Status::Permissions {
                environment_id,
                state: PermissionState::Unknown,
                ..
            } if environment_id == "linked"
        ));
    }

    #[test]
    fn config_stream_publishes_authoritative_theme_catalogs() {
        let capable = serde_json::json!({
            "type": "snapshot",
            "config": { "environment": { "capabilities": { "environmentThemes": true } } }
        });
        assert!(environment_themes_from_config(&capable).is_none());
        let legacy = serde_json::json!({ "type": "snapshot", "config": {} });
        assert_eq!(environment_themes_from_config(&legacy), Some(Vec::new()));
        let update = serde_json::json!({
            "type": "environmentThemesUpdated",
            "payload": { "themes": [
                {"id": "iris", "name": "Shadowed", "appearance": "dark", "colors": {"canvas": "#112"}},
                {"id": "midnight", "name": "Midnight", "appearance": "dark", "colors": {"canvas": "#123"}}
            ]}
        });
        let themes = environment_themes_from_config(&update).unwrap();
        assert_eq!(
            themes
                .iter()
                .map(|theme| theme.id.as_str())
                .collect::<Vec<_>>(),
            ["midnight"]
        );
        let clear =
            serde_json::json!({ "type": "environmentThemesUpdated", "payload": { "themes": [] } });
        assert_eq!(environment_themes_from_config(&clear), Some(Vec::new()));
    }

    #[test]
    fn config_stream_keeps_model_preferences_and_provider_catalog_current() {
        use serde_json::json;

        let mut config = None;
        project_server_config(
            &mut config,
            &json!({"type": "snapshot", "config": {
                "providers": [{"instanceId": "codex"}],
                "settings": {},
                "availableEditors": ["zed"]
            }}),
        );
        let settings = json!({"providerModelPreferences": {"codex": {"hiddenModels": ["a"]}}});
        assert!(
            project_server_config(
                &mut config,
                &json!({"type": "settingsUpdated", "payload": {"settings": settings}}),
            )
            .is_some()
        );
        let next_providers = json!([{"instanceId": "codex", "models": [{"slug": "b"}]}]);
        let projected = project_server_config(
            &mut config,
            &json!({"type": "providerStatuses", "payload": {"providers": next_providers}}),
        )
        .unwrap();
        assert_eq!(projected["providers"], next_providers);
        assert_eq!(projected["settings"], settings);
        assert_eq!(projected["availableEditors"], json!(["zed"]));
    }

    #[test]
    fn gateway_config_updates_keep_labs_and_tools_in_sync() {
        use crate::settings_labs::ServerKey;
        use serde_json::json;

        let mut config = None;
        project_server_config(
            &mut config,
            &json!({"type": "snapshot", "config": {"settings": {}}}),
        );
        for enabled in [true, false] {
            let projected = project_server_config(
                &mut config,
                &json!({"type": "settingsUpdated", "payload": {
                    "settings": {"mcpGatewayEnabled": enabled}
                }}),
            )
            .unwrap();
            let catalog = Catalog::decode(projected.clone()).unwrap();
            assert_eq!(catalog.labs_flags().get(ServerKey::McpGateway), enabled);
            assert_eq!(catalog.tools().mcp_gateway_enabled, enabled);
        }
    }

    #[test]
    fn mcp_gateway_rpc_uses_only_the_supplied_connection() {
        let (primary, primary_calls) = async_channel::unbounded();
        let (linked, linked_calls) = async_channel::unbounded();
        let primary = McpGatewayRpc::new(primary);
        let linked = McpGatewayRpc::new(linked);

        let start = linked.start("linear").expect("start token");
        assert!(primary_calls.try_recv().is_err());
        let Action::Call {
            token,
            call,
            payload,
        } = linked_calls.try_recv().expect("start action")
        else {
            panic!("expected a call");
        };
        assert_eq!(token, start);
        assert_eq!(call, Call::McpGatewaySignInStart);
        assert_eq!(payload, serde_json::json!({"server": "linear"}));

        let complete = linked
            .complete("linear", "https://localhost/callback?code=test-code")
            .expect("complete token");
        let completion = linked_calls.try_recv().expect("complete action");
        assert!(!format!("{completion:?}").contains("test-code"));
        let Action::CompleteMcpSignIn { token, input } = completion else {
            panic!("expected a call");
        };
        assert_eq!(token, complete);
        assert_eq!(input.server, "linear");
        assert_eq!(
            input.callback_url,
            "https://localhost/callback?code=test-code"
        );

        let sign_out = linked.sign_out("linear").expect("sign-out token");
        let Action::Call {
            token,
            call,
            payload,
        } = linked_calls.try_recv().expect("sign-out action")
        else {
            panic!("expected a call");
        };
        assert_eq!(token, sign_out);
        assert_eq!(call, Call::McpGatewaySignOut);
        assert_eq!(payload, serde_json::json!({"server": "linear"}));
        drop(primary);
    }

    #[test]
    fn mcp_gateway_call_variants_name_the_exact_methods() {
        let mut session = Session::new();
        let cases = [
            (
                Call::McpGatewaySignInStart,
                "mcpGateway.signIn.start",
                serde_json::json!({"server": "linear"}),
            ),
            (
                Call::McpGatewaySignOut,
                "mcpGateway.signOut",
                serde_json::json!({"server": "linear"}),
            ),
        ];
        for (index, (call, tag, payload)) in cases.into_iter().enumerate() {
            let (_, frame) = call.request(&mut session, &payload).expect("frame");
            let frame: serde_json::Value = serde_json::from_str(&frame).expect("json");
            assert_eq!(frame["tag"], tag);
            assert_eq!(frame["id"], index.to_string());
        }
    }

    #[test]
    fn labs_config_updates_keep_skipped_runs_prompt_suggestions_and_agent_feedback() {
        use crate::settings_labs::{AgentFeedbackMode, ServerKey};
        use serde_json::json;

        let mut config = None;
        project_server_config(
            &mut config,
            &json!({"type": "snapshot", "config": {"settings": {}}}),
        );
        let projected = project_server_config(
            &mut config,
            &json!({"type": "settingsUpdated", "payload": {"settings": {
                "workflowSkippedRunsKept": 12,
                "promptSuggestionsEnabled": true,
                "agentFeedback": {"mode": "on-request"}
            }}}),
        )
        .unwrap();
        let flags = Catalog::decode(projected.clone()).unwrap().labs_flags();
        assert_eq!(flags.workflow_skipped_runs_kept, 12);
        assert!(flags.get(ServerKey::PromptSuggestions));
        assert_eq!(flags.agent_feedback_mode, AgentFeedbackMode::OnRequest);
    }

    #[test]
    fn backoff_doubles_to_a_cap_and_resets() {
        let mut backoff = Backoff::new();
        let delays: Vec<_> = (0..7).map(|_| backoff.next_delay().as_millis()).collect();
        assert_eq!(delays, vec![500, 1000, 2000, 4000, 8000, 10_000, 10_000]);
        backoff.reset();
        assert_eq!(backoff.next_delay().as_millis(), 500);
    }

    #[test]
    fn project_ids_have_the_uuid_v4_shape() {
        assert_eq!(uuid_v4([0xff; 16]), "ffffffff-ffff-4fff-bfff-ffffffffffff");
    }

    #[test]
    fn add_action_builds_a_project_create_mutation() {
        let value = serde_json::to_value(create_mutation(
            "p1",
            "t3code",
            "/work/t3code",
            "c1".to_owned(),
        ))
        .expect("json");
        assert_eq!(
            value,
            serde_json::json!({
                "commandId": "c1",
                "createWorkspaceRootIfMissing": true,
                "projectId": "p1",
                "title": "t3code",
                "type": "project.create",
                "workspaceRoot": "/work/t3code",
            })
        );
    }

    #[test]
    fn route_add_consumes_only_the_outcome_of_an_add() {
        let (status, receiver) = async_channel::unbounded();
        let mut adds = HashMap::from([("7".to_owned(), "p1".to_owned())]);
        let done = Event::Done {
            request_id: "7".to_owned(),
            value: serde_json::Value::Null,
        };
        let failed = |id: &str| Event::Failed {
            request_id: id.to_owned(),
            message: "boom".to_owned(),
            error: None,
        };
        assert!(!route_add(&mut adds, &failed("0"), &status));
        assert!(route_add(&mut adds, &done, &status));
        assert_eq!(
            receiver.try_recv().ok(),
            Some(Status::ProjectAdded("p1".to_owned()))
        );
        adds.insert("8".to_owned(), "p2".to_owned());
        assert!(route_add(&mut adds, &failed("8"), &status));
        assert_eq!(
            receiver.try_recv().ok(),
            Some(Status::ProjectFailed("boom".to_owned()))
        );
        assert!(adds.is_empty());
    }

    #[test]
    fn pin_action_builds_a_project_update_mutation() {
        let value = serde_json::to_value(pin_mutation("p1", true, "c1".to_owned())).expect("json");
        assert_eq!(
            value,
            serde_json::json!({
                "type": "project.update",
                "commandId": "c1",
                "projectId": "p1",
                "pinned": true,
            })
        );
        let value = serde_json::to_value(pin_mutation("p1", false, "c2".to_owned())).expect("json");
        assert_eq!(value["pinned"], false);
    }

    #[test]
    fn settle_consumes_only_the_outcome_of_a_pending_action() {
        let mut pending = HashMap::from([("7".to_owned(), "pin project")]);
        let failed = |id: &str| Event::Failed {
            request_id: id.to_owned(),
            message: "no".to_owned(),
            error: None,
        };
        assert!(!settle(&mut pending, &failed("0")));
        assert!(settle(&mut pending, &failed("7")));
        assert!(pending.is_empty());
        assert!(!settle(&mut pending, &failed("7")));
    }

    #[test]
    fn call_events_carry_their_token_and_others_pass_through() {
        let (status, published) = async_channel::unbounded();
        let mut calls = HashMap::from([("4".to_owned(), 9u64)]);
        let mut desktop_commits = HashMap::new();
        let item = Event::Item {
            request_id: "4".to_owned(),
            value: serde_json::json!({"type": "phase_started"}),
        };
        assert!(matches!(
            route_call(&mut calls, &mut desktop_commits, item, &status),
            RoutedCall::Handled
        ));
        assert!(calls.contains_key("4"));
        let done = Event::Done {
            request_id: "4".to_owned(),
            value: serde_json::Value::Null,
        };
        assert!(matches!(
            route_call(&mut calls, &mut desktop_commits, done, &status),
            RoutedCall::Handled
        ));
        assert!(calls.is_empty());
        let other = Event::Failed {
            request_id: "5".to_owned(),
            message: "no".to_owned(),
            error: None,
        };
        assert!(matches!(
            route_call(&mut calls, &mut desktop_commits, other, &status),
            RoutedCall::Other(_)
        ));
        assert!(matches!(
            published.try_recv(),
            Ok(Status::Call {
                token: 9,
                event: CallEvent::Progress(_)
            })
        ));
        assert!(matches!(
            published.try_recv(),
            Ok(Status::Call {
                token: 9,
                event: CallEvent::Done(_)
            })
        ));
        assert!(published.try_recv().is_err());
    }

    #[test]
    fn desktop_update_routes_both_prepare_dialects_to_the_owning_socket() {
        use crate::server_maintenance::{
            self, Descriptor, SelfUpdateCapability, UpdateChannel, UpdateRequest, UpdateState,
        };

        for progress in [false, true] {
            let environment = if progress {
                "desktop-stream"
            } else {
                "desktop-unary"
            };
            let from = "1.0.0";
            let target = "2.0.0-nightly.20261202.1";
            let descriptor = Descriptor {
                server_version: Some(from.to_owned()),
                self_update: Some(SelfUpdateCapability::DesktopManaged),
                self_update_progress: progress,
                desktop_app_update: true,
                desktop_app_channel_switch: true,
                database_migration: Some(4),
                platform_os: Some("linux".to_owned()),
                ..Default::default()
            };
            server_maintenance::upsert_descriptor(environment, "Desktop", true, descriptor.clone());
            server_maintenance::set_maintain(environment, true);
            let ready = |at, version| {
                json!({
                    "type": "ready",
                    "payload": {"at": at, "environment": {"serverVersion": version}}
                })
            };
            server_maintenance::on_lifecycle_event(environment, &ready("before", from));

            let (sender, actions) = async_channel::unbounded();
            server_maintenance::start_update(
                UpdateRequest {
                    environment_id: environment.to_owned(),
                    target_version: target.to_owned(),
                    channel: Some(UpdateChannel::Nightly),
                    target_database_migration: Some(5),
                    allow_track_crossing: true,
                },
                sender,
            )
            .unwrap();
            let Action::Call {
                token,
                call,
                payload,
            } = actions.try_recv().unwrap()
            else {
                panic!("expected a desktop preparation");
            };
            assert_eq!(
                call,
                if progress {
                    Call::UpdateServerWithProgress
                } else {
                    Call::UpdateServer
                }
            );
            assert_eq!(
                payload,
                json!({"channel": "nightly", "targetVersion": target, "targetDatabaseMigration": 5})
            );

            let (status, _) = async_channel::unbounded();
            let mut session = Session::new();
            let (prepare_id, _) = call.request(&mut session, &payload).unwrap();
            let mut calls = HashMap::from([(prepare_id.clone(), token)]);
            let mut commits = HashMap::new();
            let mut other_socket = HashMap::new();
            let result = json!({"method": "desktop-app", "targetVersion": target, "desktopUpdateToken": "prepared"});
            let reply = || {
                if progress {
                    Event::Item {
                        request_id: prepare_id.clone(),
                        value: json!({"type": "complete", "result": result}),
                    }
                } else {
                    Event::Done {
                        request_id: prepare_id.clone(),
                        value: result.clone(),
                    }
                }
            };
            assert!(matches!(
                route_call(&mut other_socket, &mut commits, reply(), &status),
                RoutedCall::Other(_)
            ));
            let RoutedCall::CommitDesktopUpdate {
                token: owner,
                request_id,
            } = route_call(&mut calls, &mut commits, reply(), &status)
            else {
                panic!("the preparing socket should commit");
            };
            assert_eq!(owner, token);
            let (commit_id, frame) = session
                .request::<ServerCommitDesktopUpdate>(&ServerCommitDesktopUpdatePayload {
                    request_id,
                })
                .unwrap();
            let frame: serde_json::Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(frame["tag"], "server.commitDesktopUpdate");
            assert_eq!(frame["payload"], json!({"requestId": "prepared"}));
            assert_ne!(commit_id, prepare_id);
            commits.insert(commit_id.clone(), token);
            if progress {
                assert!(matches!(
                    route_call(
                        &mut calls,
                        &mut commits,
                        Event::Done {
                            request_id: prepare_id,
                            value: serde_json::Value::Null
                        },
                        &status
                    ),
                    RoutedCall::Handled
                ));
            }
            assert!(calls.is_empty());
            assert!(actions.is_empty());

            server_maintenance::upsert_descriptor(
                environment,
                "Desktop",
                true,
                Descriptor {
                    server_version: Some(target.to_owned()),
                    ..descriptor
                },
            );
            server_maintenance::on_lifecycle_event(environment, &ready("before", target));
            assert!(
                server_maintenance::get(environment)
                    .unwrap()
                    .update
                    .is_running()
            );
            server_maintenance::on_transport_loss(environment, "socket closed");
            server_maintenance::on_lifecycle_event(environment, &ready("before", target));
            assert!(
                server_maintenance::get(environment)
                    .unwrap()
                    .update
                    .is_running()
            );
            server_maintenance::on_lifecycle_event("desktop-unrelated", &ready("after", target));
            assert!(
                server_maintenance::get(environment)
                    .unwrap()
                    .update
                    .is_running()
            );
            let resumed_version = if progress { target } else { from };
            server_maintenance::on_lifecycle_event(environment, &ready("after", resumed_version));
            let update = server_maintenance::get(environment).unwrap().update;
            if progress {
                assert_eq!(update, UpdateState::Idle);
            } else {
                assert!(matches!(update, UpdateState::Failed { message, .. }
                    if message.contains("without reaching the prepared version")));
            }
            server_maintenance::remove(environment);
        }
        server_maintenance::remove("desktop-unrelated");
    }

    #[test]
    fn thread_events_are_routed_and_interrupted_ones_swallowed() {
        let (status, published) = async_channel::unbounded();
        let item = |id: &str, value: serde_json::Value| Event::Item {
            request_id: id.to_owned(),
            value,
        };
        let snapshot = serde_json::json!({
            "kind": "snapshot",
            "snapshotSequence": 1,
            "projection": {"visibleTurnItems": [{
                "visibility": "local",
                "item": {"id": "u", "ordinal": 1, "type": "user_message", "text": "hi"},
            }]},
        });
        let mut threads = Threads {
            open: HashMap::from([(
                0,
                OpenThread {
                    thread_id: "t1".to_owned(),
                    request_id: "5".to_owned(),
                    state: ThreadState::default(),
                },
            )]),
            extra: HashMap::new(),
            stale: HashSet::from(["4".to_owned()]),
        };
        // Other requests pass through, and a stale stream's frames never reach the shell.
        assert!(
            threads
                .route(item("9", snapshot.clone()), &status)
                .is_some()
        );
        assert!(
            threads
                .route(item("4", snapshot.clone()), &status)
                .is_none()
        );
        let done = Event::Done {
            request_id: "4".to_owned(),
            value: serde_json::Value::Null,
        };
        assert!(threads.route(done, &status).is_none());
        assert!(threads.stale.is_empty());
        assert!(published.try_recv().is_err());
        assert!(threads.route(item("5", snapshot), &status).is_none());
        let Ok(Status::Thread { id, transcript, .. }) = published.try_recv() else {
            panic!("the open thread publishes its transcript");
        };
        assert_eq!(
            (id.as_str(), transcript.map(|rows| rows.len())),
            ("t1", Ok(1))
        );
        let Ok(Status::ThreadDetails { id, details, .. }) = published.try_recv() else {
            panic!("the first snapshot also publishes empty details");
        };
        assert_eq!(id, "t1");
        assert_eq!(details, crate::thread::ThreadDetails::default());
        let failed = Event::Failed {
            request_id: "5".to_owned(),
            message: "gone".to_owned(),
            error: None,
        };
        assert!(threads.route(failed, &status).is_none());
        assert!(threads.open.is_empty());
        assert!(matches!(
            published.try_recv(),
            Ok(Status::Thread {
                transcript: Err(_),
                ..
            })
        ));
    }

    #[test]
    fn status_events_merge_and_the_stream_ending_clears_it() {
        let (status, published) = async_channel::unbounded();
        let item = |id: &str, value: serde_json::Value| Event::Item {
            request_id: id.to_owned(),
            value,
        };
        let snapshot = serde_json::json!({
            "_tag": "snapshot",
            "local": {"isRepo": true, "refName": "main", "workingTree": {"insertions": 1, "deletions": 0}},
            "remote": null,
        });
        let mut watch = VcsWatch {
            open: Some(OpenVcs {
                cwd: "/repo".to_owned(),
                request_id: "3".to_owned(),
                status: None,
            }),
            stale: HashSet::from(["2".to_owned()]),
        };
        assert!(watch.route(item("9", snapshot.clone()), &status).is_some());
        assert!(watch.route(item("2", snapshot.clone()), &status).is_none());
        assert!(published.try_recv().is_err());
        assert!(watch.route(item("3", snapshot), &status).is_none());
        let Ok(Status::Vcs {
            cwd,
            status: Some(merged),
        }) = published.try_recv()
        else {
            panic!("the open watch publishes its status");
        };
        assert_eq!(
            (cwd.as_str(), merged.local.working_tree.insertions),
            ("/repo", 1)
        );
        let done = Event::Done {
            request_id: "3".to_owned(),
            value: serde_json::Value::Null,
        };
        assert!(watch.route(done, &status).is_none());
        assert!(watch.open.is_none());
        assert!(matches!(
            published.try_recv(),
            Ok(Status::Vcs { status: None, .. })
        ));
    }

    #[test]
    fn socket_url_carries_protocol_and_escaped_ticket() {
        let url = socket_url("http://127.0.0.1:13773", "a b&c").expect("url");
        assert_eq!(url.scheme(), "ws");
        assert_eq!(url.path(), "/ws");
        let remote = socket_url("https://host.example/", "t").expect("url");
        assert_eq!(remote.scheme(), "wss");
        assert_eq!(remote.path(), "/ws");
        let pairs: Vec<_> = url.query_pairs().into_owned().collect();
        assert!(pairs.contains(&("orchestrationProtocol".into(), "2".into())));
        assert!(pairs.contains(&("wsTicket".into(), "a b&c".into())));
        assert!(pairs.contains(&(
            "clientCapabilities".into(),
            "settingsSecretReferences,httpUsageLimitSources".into()
        )));
    }

    #[test]
    fn voice_stream_urls_use_the_environment_origin_and_media_ticket() {
        let url = voice_stream_url("http://127.0.0.1:3773", "a b&c").expect("url");
        assert_eq!(url.scheme(), "ws");
        assert_eq!(url.path(), "/ws/voice");
        assert_eq!(
            url.query_pairs().into_owned().collect::<Vec<_>>(),
            vec![("wsTicket".to_owned(), "a b&c".to_owned())]
        );
        let relay = voice_stream_url("wss://env.relay.example/base?x=1", "t").expect("url");
        assert_eq!(relay.scheme(), "wss");
        assert_eq!(relay.path(), "/ws/voice");
        assert_eq!(
            relay.query_pairs().into_owned().collect::<Vec<_>>(),
            vec![("wsTicket".to_owned(), "t".to_owned())]
        );
        assert!(voice_stream_url("ftp://host", "t").is_err());
    }

    #[test]
    fn relay_sockets_keep_a_ws_base_path_and_name_the_method() {
        let url = socket_url_with("wss://env.relay.example", "t", "relay").expect("url");
        assert_eq!(url.scheme(), "wss");
        assert_eq!(url.path(), "/ws");
        assert!(
            url.query_pairs()
                .any(|(k, v)| k == "connectionMethod" && v == "relay")
        );
        let custom = socket_url_with("wss://h.example/socket", "t", "relay").expect("url");
        assert_eq!(custom.path(), "/socket");
        assert!(socket_url_with("ftp://h", "t", "relay").is_err());
    }

    #[test]
    fn cloud_transcription_routes_cover_every_supported_provider() {
        use crate::settings_voice::CloudSpeechProvider;

        for (provider, path) in [
            (
                CloudSpeechProvider::OpenAi,
                "/api/voice/cloud/openai/transcribe",
            ),
            (CloudSpeechProvider::Xai, "/api/voice/cloud/xai/transcribe"),
            (
                CloudSpeechProvider::OpenRouter,
                "/api/voice/cloud/openrouter/transcribe",
            ),
            (
                CloudSpeechProvider::ElevenLabs,
                "/api/voice/cloud/elevenlabs/transcribe",
            ),
        ] {
            assert_eq!(cloud_transcribe_path(provider, None), path);
        }
        assert_eq!(
            cloud_transcribe_path(
                CloudSpeechProvider::OpenRouter,
                Some("openai/whisper-large-v3-turbo")
            ),
            "/api/voice/cloud/openrouter/transcribe?model=openai%2Fwhisper-large-v3-turbo"
        );
    }

    #[test]
    fn openrouter_callbacks_follow_the_environment_origin() {
        assert_eq!(
            openrouter_callback_url("https://environment.example/base?old=1").as_deref(),
            Some("https://environment.example/api/voice/cloud/openrouter/callback")
        );
        assert_eq!(
            openrouter_callback_url("http://localhost:3773").as_deref(),
            Some("http://localhost:3773/api/voice/cloud/openrouter/callback")
        );
        assert!(openrouter_callback_url("http://127.0.0.1:3773").is_none());
        assert!(openrouter_callback_url("https://person@localhost").is_none());
        assert!(openrouter_callback_url("not a URL").is_none());
    }

    #[test]
    fn openrouter_sign_in_debug_redacts_state_and_code() {
        let action = Action::OpenRouterSignIn {
            token: 7,
            request: OpenRouterSignInRequest::Finish {
                state: "synthetic-state".to_owned(),
                code: "synthetic-code".to_owned(),
            },
        };
        let debug = format!("{action:?}");
        assert!(!debug.contains("synthetic-state"));
        assert!(!debug.contains("synthetic-code"));
    }
}
