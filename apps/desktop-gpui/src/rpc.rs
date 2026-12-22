//! Effect RPC over the WebSocket in its JSON serialization: request, ack, and response frames.
//! Shapes follow effect's `RpcMessage` (`FromClientEncoded`, `FromServerEncoded`).

use crate::slow_request_tracker::{SlowRequest, Tracker};
use crate::wire;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime};

/// RpcMessage.constPing in the JSON serialization.
pub const PING_FRAME: &str = r#"{"_tag":"Ping"}"#;

/// One RPC method: its tag and the generated wire types for its payload and success.
pub trait Method {
    const TAG: &'static str;
    /// The call lives as long as its subscription, so it is never a slow request.
    const STREAMING: bool = false;
    type Payload: Serialize;
    type Success: DeserializeOwned;
}

/// `orchestration.subscribeShell`, a stream of shell snapshot and delta items.
pub struct SubscribeShell;

impl Method for SubscribeShell {
    const TAG: &'static str = "orchestration.subscribeShell";
    const STREAMING: bool = true;
    type Payload = wire::SubscribeShellPayload;
    type Success = wire::ShellItem;
}

/// `orchestration.subscribeThread`, a stream of one thread's snapshot and events. The success
/// type is opaque in the schema; `thread::ThreadState` reads the items.
pub struct SubscribeThread;

impl Method for SubscribeThread {
    const TAG: &'static str = "orchestration.subscribeThread";
    const STREAMING: bool = true;
    type Payload = wire::SubscribeThreadPayload;
    type Success = Value;
}

/// `projects.mutate`, which carries `project.update` among its mutations.
pub struct ProjectsMutate;

impl Method for ProjectsMutate {
    const TAG: &'static str = "projects.mutate";
    type Payload = wire::ProjectMutation;
    type Success = wire::ProjectsMutateSuccess;
}

/// `projects.mutate` with a payload the caller builds, for the settings tab.
pub struct ProjectsMutateJson;

impl Method for ProjectsMutateJson {
    const TAG: &'static str = "projects.mutate";
    type Payload = Value;
    type Success = Value;
}

/// `agentSessions.scan`, the onboarding scan of agent session candidates per project.
pub struct AgentSessionsScan;

impl Method for AgentSessionsScan {
    const TAG: &'static str = "agentSessions.scan";
    type Payload = Value;
    type Success = Value;
}

/// `agentSessions.import`, importing one candidate's sessions into the named project.
pub struct AgentSessionsImport;

impl Method for AgentSessionsImport {
    const TAG: &'static str = "agentSessions.import";
    type Payload = Value;
    type Success = Value;
}

/// `orchestration.launchThread`, a unary call that creates a thread and starts its first turn.
pub struct OrchestrationLaunchThread;

impl Method for OrchestrationLaunchThread {
    const TAG: &'static str = "orchestration.launchThread";
    type Payload = Value;
    type Success = Value;
}

/// `orchestration.dispatchCommand`, a unary call that carries one thread command.
pub struct OrchestrationDispatchCommand;

impl Method for OrchestrationDispatchCommand {
    const TAG: &'static str = "orchestration.dispatchCommand";
    type Payload = Value;
    type Success = Value;
}

/// `orchestration.openProjectCoordinator`, which finds or creates one checkout's coordinator.
pub struct OrchestrationOpenProjectCoordinator;

impl Method for OrchestrationOpenProjectCoordinator {
    const TAG: &'static str = "orchestration.openProjectCoordinator";
    type Payload = Value;
    type Success = Value;
}

pub struct OrchestrationGetArchivedShellSnapshot;

impl Method for OrchestrationGetArchivedShellSnapshot {
    const TAG: &'static str = "orchestration.getArchivedShellSnapshot";
    type Payload = wire::generated::OrchestrationGetArchivedShellSnapshotPayload;
    type Success = wire::generated::OrchestrationGetArchivedShellSnapshotSuccess;
}

/// `server.updateSettings`, a unary call that carries a settings patch.
pub struct ServerUpdateSettings;

impl Method for ServerUpdateSettings {
    const TAG: &'static str = "server.updateSettings";
    type Payload = Value;
    type Success = Value;
}

/// `server.getNpmRelease`, the configured registry's release for a dist-tag or version.
pub struct ServerGetNpmRelease;

impl Method for ServerGetNpmRelease {
    const TAG: &'static str = "server.getNpmRelease";
    type Payload = Value;
    type Success = Value;
}

/// `server.updateServer`, a unary self-update.
pub struct ServerUpdateServer;

impl Method for ServerUpdateServer {
    const TAG: &'static str = "server.updateServer";
    type Payload = Value;
    type Success = Value;
}

/// `server.updateServerWithProgress`, the same update with download/install progress.
pub struct ServerUpdateServerWithProgress;

impl Method for ServerUpdateServerWithProgress {
    const TAG: &'static str = "server.updateServerWithProgress";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

pub struct ServerCommitDesktopUpdate;

impl Method for ServerCommitDesktopUpdate {
    const TAG: &'static str = "server.commitDesktopUpdate";
    type Payload = wire::generated::ServerCommitDesktopUpdatePayload;
    type Success = wire::generated::ServerCommitDesktopUpdateSuccess;
}

pub struct SubscribeServerLifecycle;

impl Method for SubscribeServerLifecycle {
    const TAG: &'static str = "subscribeServerLifecycle";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `server.checkOtlpEndpoint`, a unary connectivity check for one OTLP signal.
pub struct ServerCheckOtlpEndpoint;

impl Method for ServerCheckOtlpEndpoint {
    const TAG: &'static str = "server.checkOtlpEndpoint";
    type Payload = wire::generated::ServerCheckOtlpEndpointPayload;
    type Success = wire::generated::ServerCheckOtlpEndpointSuccess;
}

/// `mcpGateway.servers`, the environment's MCP inventory and its Labs switch.
pub struct McpGatewayServers;

impl Method for McpGatewayServers {
    const TAG: &'static str = "mcpGateway.servers";
    type Payload = Value;
    type Success = Value;
}

/// `McpGatewayServerInput`: the environment-owned server a gateway call names.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct McpGatewayServerInput {
    pub server: String,
}

/// `McpGatewaySignInStartResult`. The URL is shown only through explicit copy/open actions.
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewaySignInStartResult {
    pub authorization_url: String,
}

impl std::fmt::Debug for McpGatewaySignInStartResult {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("McpGatewaySignInStartResult(<redacted>)")
    }
}

/// `McpGatewaySignInCompleteInput`. The callback can carry an OAuth code, so its debug form is
/// redacted and it is never retained after the request is sent.
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewaySignInCompleteInput {
    pub server: String,
    pub callback_url: String,
}

impl std::fmt::Debug for McpGatewaySignInCompleteInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpGatewaySignInCompleteInput")
            .field("server", &self.server)
            .field("callback_url", &"<redacted>")
            .finish()
    }
}

/// `ProviderMcpSignInCompleteResult`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMcpSignInCompleteResult {
    pub signed_in_at: String,
}

/// `mcpGateway.signIn.start`: begins T3's OAuth sign-in for an environment-owned server.
pub struct McpGatewaySignInStart;

impl Method for McpGatewaySignInStart {
    const TAG: &'static str = "mcpGateway.signIn.start";
    type Payload = McpGatewayServerInput;
    type Success = McpGatewaySignInStartResult;
}

/// `mcpGateway.signIn.complete`: exchanges the pasted callback for the server's sign-in.
pub struct McpGatewaySignInComplete;

impl Method for McpGatewaySignInComplete {
    const TAG: &'static str = "mcpGateway.signIn.complete";
    type Payload = McpGatewaySignInCompleteInput;
    type Success = ProviderMcpSignInCompleteResult;
}

/// `mcpGateway.signOut`: forgets T3's sign-in for an environment-owned server.
pub struct McpGatewaySignOut;

impl Method for McpGatewaySignOut {
    const TAG: &'static str = "mcpGateway.signOut";
    type Payload = McpGatewayServerInput;
    type Success = ();
}

/// `tools.agentMcpServers`, the servers the environment's agents configure themselves.
pub struct ToolsAgentMcpServers;

impl Method for ToolsAgentMcpServers {
    const TAG: &'static str = "tools.agentMcpServers";
    type Payload = Value;
    type Success = Value;
}

/// `preview.clearProfile`, which deletes a browser profile's cookies and cache on the server.
pub struct PreviewClearProfile;

impl Method for PreviewClearProfile {
    const TAG: &'static str = "preview.clearProfile";
    type Payload = Value;
    type Success = Value;
}

/// `device.list`, the Device panel's host and platform state.
pub struct DeviceList;

impl Method for DeviceList {
    const TAG: &'static str = "device.list";
    type Payload = Value;
    type Success = Value;
}

/// `subscribeDeviceState`, the environment's device hosts and platform state. The server sends
/// the current snapshot first, then every change.
pub struct SubscribeDeviceState;

impl Method for SubscribeDeviceState {
    const TAG: &'static str = "subscribeDeviceState";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `server.discoverSourceControl`, the version control tools and hosting integrations on the server.
pub struct ServerDiscoverSourceControl;

impl Method for ServerDiscoverSourceControl {
    const TAG: &'static str = "server.discoverSourceControl";
    type Payload = Value;
    type Success = Value;
}

/// `issueTrackers.list`: every standalone tracker account and project binding.
pub struct IssueTrackersList;

impl Method for IssueTrackersList {
    const TAG: &'static str = "issueTrackers.list";
    type Payload = wire::generated::AgentSessionsScanPayload;
    type Success = wire::generated::IssueTrackersListSuccess;
}

/// Starts the GitHub App device flow on the selected server.
pub struct SourceControlSignInStart;

impl Method for SourceControlSignInStart {
    const TAG: &'static str = "sourceControl.signInStart";
    type Payload = wire::generated::SourceControlSignInCancelPayload;
    type Success = wire::generated::SourceControlSignInStartSuccess;
}

pub struct SourceControlSignInWait;

impl Method for SourceControlSignInWait {
    const TAG: &'static str = "sourceControl.signInWait";
    type Payload = wire::generated::SourceControlSignInCancelPayload;
    type Success = wire::generated::SourceControlSignInWaitSuccess;
}

pub struct SourceControlSignInCancel;

impl Method for SourceControlSignInCancel {
    const TAG: &'static str = "sourceControl.signInCancel";
    type Payload = wire::generated::SourceControlSignInCancelPayload;
    type Success = wire::generated::AgentFeedbackAnswerRequestSuccess;
}

/// `issueTrackers.connect`: verifies and stores one tracker account credential.
pub struct IssueTrackersConnect;

impl Method for IssueTrackersConnect {
    const TAG: &'static str = "issueTrackers.connect";
    type Payload = wire::generated::IssueTrackersConnectPayload;
    type Success = wire::generated::IssueTrackersConnectSuccess;
}

/// `issueTrackers.bindProject`: binds one project to one of an account's scopes.
pub struct IssueTrackersBindProject;

impl Method for IssueTrackersBindProject {
    const TAG: &'static str = "issueTrackers.bindProject";
    type Payload = wire::generated::IssueTrackersBindProjectPayload;
    type Success = wire::generated::AgentFeedbackAnswerRequestSuccess;
}

/// `server.checkSecretSource`, resolving a secret reference on the server.
pub struct ServerCheckSecretSource;

impl Method for ServerCheckSecretSource {
    const TAG: &'static str = "server.checkSecretSource";
    type Payload = Value;
    type Success = Value;
}

/// `server.listTextGeneratorModels`, the models a text generator lists, or a test of one.
pub struct ServerListTextGeneratorModels;

impl Method for ServerListTextGeneratorModels {
    const TAG: &'static str = "server.listTextGeneratorModels";
    type Payload = Value;
    type Success = Value;
}

/// `server.listOnePasswordAccounts`, the accounts the server's `op` CLI is signed into.
pub struct ServerListOnePasswordAccounts;

impl Method for ServerListOnePasswordAccounts {
    const TAG: &'static str = "server.listOnePasswordAccounts";
    type Payload = Value;
    type Success = Value;
}

/// `device.configure`, the hub and agent-access switches.
pub struct DeviceConfigure;

impl Method for DeviceConfigure {
    const TAG: &'static str = "device.configure";
    type Payload = Value;
    type Success = Value;
}

/// `device.testHost`, a connection check of an SSH host.
pub struct DeviceTestHost;

impl Method for DeviceTestHost {
    const TAG: &'static str = "device.testHost";
    type Payload = Value;
    type Success = Value;
}

/// `device.easAccount`, the Expo account behind an EAS host.
pub struct DeviceEasAccount;

impl Method for DeviceEasAccount {
    const TAG: &'static str = "device.easAccount";
    type Payload = Value;
    type Success = Value;
}

/// `device.simlockIdentity`, who a Simlock gateway says a token is.
pub struct DeviceSimlockIdentity;

impl Method for DeviceSimlockIdentity {
    const TAG: &'static str = "device.simlockIdentity";
    type Payload = Value;
    type Success = Value;
}

/// `assets.createUrl`, which mints the signed URL of an asset such as a project's favicon.
pub struct AssetsCreateUrl;

impl Method for AssetsCreateUrl {
    const TAG: &'static str = "assets.createUrl";
    type Payload = Value;
    type Success = Value;
}

/// `attachments.createUploadUrl`, which mints the signed URL an attachment is posted to.
pub struct AttachmentsCreateUploadUrl;

impl Method for AttachmentsCreateUploadUrl {
    const TAG: &'static str = "attachments.createUploadUrl";
    type Payload = Value;
    type Success = Value;
}

/// `attachments.delete`, which discards an uploaded attachment that no message took.
pub struct AttachmentsDelete;

impl Method for AttachmentsDelete {
    const TAG: &'static str = "attachments.delete";
    type Payload = Value;
    type Success = Value;
}

/// `server.getConfig`, a unary call. The wire types are not generated; `providers::Catalog` decodes it.
pub struct ServerGetConfig;

impl Method for ServerGetConfig {
    const TAG: &'static str = "server.getConfig";
    type Payload = Value;
    type Success = Value;
}

/// `server.getTraceDiagnostics`, a unary diagnostics read.
pub struct ServerGetTraceDiagnostics;

impl Method for ServerGetTraceDiagnostics {
    const TAG: &'static str = "server.getTraceDiagnostics";
    type Payload = Value;
    type Success = Value;
}

/// `server.getTraceDiagnostics`' sibling for the resource monitor's retained window.
pub struct ServerGetResourceTelemetryHistory;

impl Method for ServerGetResourceTelemetryHistory {
    const TAG: &'static str = "server.getResourceTelemetryHistory";
    type Payload = Value;
    type Success = Value;
}

/// `server.getProcessDiagnostics`, a unary diagnostics read.
pub struct ServerGetProcessDiagnostics;

impl Method for ServerGetProcessDiagnostics {
    const TAG: &'static str = "server.getProcessDiagnostics";
    type Payload = Value;
    type Success = Value;
}

/// `server.retryResourceTelemetry`, which restarts a failed native collector.
pub struct ServerRetryResourceTelemetry;

impl Method for ServerRetryResourceTelemetry {
    const TAG: &'static str = "server.retryResourceTelemetry";
    type Payload = Value;
    type Success = Value;
}

/// `server.getProcessResourceHistory`, a unary diagnostics read.
pub struct ServerGetProcessResourceHistory;

impl Method for ServerGetProcessResourceHistory {
    const TAG: &'static str = "server.getProcessResourceHistory";
    type Payload = Value;
    type Success = Value;
}

/// `subscribeResourceTelemetry`, a stream of native snapshots.
pub struct SubscribeResourceTelemetry;

impl Method for SubscribeResourceTelemetry {
    const TAG: &'static str = "subscribeResourceTelemetry";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `server.getHostResources`, the CPU, memory and disk sample behind Machine load.
pub struct ServerGetHostResources;

impl Method for ServerGetHostResources {
    const TAG: &'static str = "server.getHostResources";
    type Payload = Value;
    type Success = Value;
}

/// `subscribeDiscoveredLocalServers`, a stream of local dev servers.
pub struct SubscribeDiscoveredLocalServers;

impl Method for SubscribeDiscoveredLocalServers {
    const TAG: &'static str = "subscribeDiscoveredLocalServers";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `preview.stopLocalServer`, which stops a server the thread's terminal or agent started.
pub struct PreviewStopLocalServer;

impl Method for PreviewStopLocalServer {
    const TAG: &'static str = "preview.stopLocalServer";
    type Payload = Value;
    type Success = Value;
}

/// `preview.open`, which opens a browser tab on the environment's server browser.
pub struct PreviewOpen;

impl Method for PreviewOpen {
    const TAG: &'static str = "preview.open";
    type Payload = Value;
    type Success = Value;
}

/// `server.signalProcess`, the same identity-checked process action as the web.
pub struct ServerSignalProcess;

impl Method for ServerSignalProcess {
    const TAG: &'static str = "server.signalProcess";
    type Payload = Value;
    type Success = Value;
}

/// `server.getSandboxInventory`, a unary call. The wire types are not generated; the
/// Sandboxes tab decodes its contract directly from the JSON.
pub struct ServerGetSandboxInventory;

impl Method for ServerGetSandboxInventory {
    const TAG: &'static str = "server.getSandboxInventory";
    type Payload = Value;
    type Success = Value;
}

/// `server.getStorageCleanupReport`: the latest cleanup report, then its changes.
pub struct ServerGetStorageCleanupReport;

impl Method for ServerGetStorageCleanupReport {
    const TAG: &'static str = "server.getStorageCleanupReport";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `server.runStorageCleanup`: one manual cleanup pass.
pub struct ServerRunStorageCleanup;

impl Method for ServerRunStorageCleanup {
    const TAG: &'static str = "server.runStorageCleanup";
    type Payload = Value;
    type Success = Value;
}

/// `server.getDatabaseStorage`: the database size and reclaim state, then its changes.
pub struct ServerGetDatabaseStorage;

impl Method for ServerGetDatabaseStorage {
    const TAG: &'static str = "server.getDatabaseStorage";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `server.reclaimDatabaseSpace`: restarts the environment and compacts its database.
pub struct ServerReclaimDatabaseSpace;

impl Method for ServerReclaimDatabaseSpace {
    const TAG: &'static str = "server.reclaimDatabaseSpace";
    type Payload = Value;
    type Success = Value;
}

/// `subscribeAuthAccess`, the pairing links and authorized clients of the caller's session.
pub struct SubscribeAuthAccess;

impl Method for SubscribeAuthAccess {
    const TAG: &'static str = "subscribeAuthAccess";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `sandboxes.list`, the broker-managed resources this environment owns.
pub struct SandboxesList;

impl Method for SandboxesList {
    const TAG: &'static str = "sandboxes.list";
    type Payload = Value;
    type Success = Value;
}

/// `sandboxes.create`, which creates one broker-managed resource.
pub struct SandboxesCreate;

impl Method for SandboxesCreate {
    const TAG: &'static str = "sandboxes.create";
    type Payload = Value;
    type Success = Value;
}

/// `sandboxes.listConversations`, one bounded page of conversation history.
pub struct SandboxesListConversations;

impl Method for SandboxesListConversations {
    const TAG: &'static str = "sandboxes.listConversations";
    type Payload = Value;
    type Success = Value;
}

/// `sandboxes.startConversation`, which attaches a new thread to a running sandbox.
pub struct SandboxesStartConversation;

impl Method for SandboxesStartConversation {
    const TAG: &'static str = "sandboxes.startConversation";
    type Payload = Value;
    type Success = Value;
}

/// `vcs.listRefs`, a unary call. The wire types are not generated; `strip::Branch` decodes it.
pub struct VcsListRefs;

impl Method for VcsListRefs {
    const TAG: &'static str = "vcs.listRefs";
    type Payload = Value;
    type Success = Value;
}

/// `shell.openInEditor`, a unary call that launches an editor on the server's machine.
pub struct ShellOpenInEditor;

impl Method for ShellOpenInEditor {
    const TAG: &'static str = "shell.openInEditor";
    type Payload = Value;
    type Success = Value;
}

/// `review.getDiffPreview`, a unary call. The wire types are not generated; `diff::Preview` decodes it.
pub struct ReviewGetDiffPreview;

impl Method for ReviewGetDiffPreview {
    const TAG: &'static str = "review.getDiffPreview";
    type Payload = Value;
    type Success = Value;
}

/// `subscribeVcsStatus`, a stream of snapshot and update events; `details::VcsStatus` reads them.
pub struct SubscribeVcsStatus;

impl Method for SubscribeVcsStatus {
    const TAG: &'static str = "subscribeVcsStatus";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `subscribeTerminalMetadata`, a stream of terminal summary snapshots and changes.
pub struct SubscribeTerminalMetadata;

impl Method for SubscribeTerminalMetadata {
    const TAG: &'static str = "subscribeTerminalMetadata";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `terminal.attach`, a stream that opens the session when the server has none and then carries
/// its snapshot and output. The wire types are not generated; `terminal::decode_event` reads it.
pub struct TerminalAttach;

impl Method for TerminalAttach {
    const TAG: &'static str = "terminal.attach";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `terminal.write`, a unary call that types into the shell.
pub struct TerminalWrite;

impl Method for TerminalWrite {
    const TAG: &'static str = "terminal.write";
    type Payload = Value;
    type Success = Value;
}

/// `terminal.resize`, a unary call that sets the session's shared grid.
pub struct TerminalResize;

impl Method for TerminalResize {
    const TAG: &'static str = "terminal.resize";
    type Payload = Value;
    type Success = Value;
}

/// `terminal.close`, a unary call that ends the session.
pub struct TerminalClose;

impl Method for TerminalClose {
    const TAG: &'static str = "terminal.close";
    type Payload = Value;
    type Success = Value;
}
macro_rules! untyped_method {
    ($(#[$doc:meta])* $name:ident, $tag:literal) => {
        $(#[$doc])*
        pub struct $name;

        impl Method for $name {
            const TAG: &'static str = $tag;
            type Payload = Value;
            type Success = Value;
        }
    };
}

untyped_method!(
    /// `workspace.listFolders`: a project's tracked folders with their state on disk.
    WorkspaceListFolders,
    "workspace.listFolders"
);
untyped_method!(
    /// `workspace.scanFolders`: the folders a workspace file and the project folder offer.
    WorkspaceScanFolders,
    "workspace.scanFolders"
);
untyped_method!(
    /// `workspace.layoutCommands`: a project's `worktreeLayout` commands and approvals.
    WorkspaceLayoutCommands,
    "workspace.layoutCommands"
);
untyped_method!(
    /// `workspace.approveLayoutCommands`: approves or revokes the shown command text.
    WorkspaceApproveLayoutCommands,
    "workspace.approveLayoutCommands"
);
untyped_method!(
    /// `filesystem.browse`: the directories under a path, for the Add folder dialog.
    FilesystemBrowse,
    "filesystem.browse"
);
untyped_method!(
    /// `peerLinks.list`: the environment's linked machines and their health.
    PeerLinksList,
    "peerLinks.list"
);
untyped_method!(
    /// `peerLinks.link`: link this environment to another with a one-use pairing code.
    PeerLinksLink,
    "peerLinks.link"
);
untyped_method!(
    /// `peerLinks.unlink`: forget one link, ending its session there when it answers.
    PeerLinksUnlink,
    "peerLinks.unlink"
);
untyped_method!(
    /// `peerLinks.pairLink`: ask a linked environment for a code to link another one there.
    PeerLinksPairLink,
    "peerLinks.pairLink"
);

untyped_method!(
    /// `vcs.switchRef`: checks out a ref in `cwd`.
    VcsSwitchRef,
    "vcs.switchRef"
);
untyped_method!(
    /// `vcs.createRef`: creates a branch and, with `switchRef`, checks it out.
    VcsCreateRef,
    "vcs.createRef"
);
untyped_method!(
    /// `vcs.pull`: pulls the current branch from its upstream.
    VcsPull,
    "vcs.pull"
);
untyped_method!(
    /// `vcs.refreshStatus`: re-reads the status the card watches.
    VcsRefreshStatus,
    "vcs.refreshStatus"
);
untyped_method!(
    /// `server.upsertKeybinding`: writes one keybinding rule; replies `{keybindings, issues}`.
    ServerUpsertKeybinding,
    "server.upsertKeybinding"
);
untyped_method!(
    /// `server.removeKeybinding`: removes one keybinding rule; replies `{keybindings, issues}`.
    ServerRemoveKeybinding,
    "server.removeKeybinding"
);
untyped_method!(
    /// `server.getUsageSummary`: token and cost buckets for a day window.
    ServerGetUsageSummary,
    "server.getUsageSummary"
);
untyped_method!(
    /// `server.refreshUsageRates`: refetches the price table.
    ServerRefreshUsageRates,
    "server.refreshUsageRates"
);
untyped_method!(
    /// `server.refreshProviders`: re-probes the providers and replies `{providers}`.
    ServerRefreshProviders,
    "server.refreshProviders"
);
untyped_method!(
    /// `server.updateProvider`: runs one provider's installer; replies `{providers}`.
    ServerUpdateProvider,
    "server.updateProvider"
);
untyped_method!(
    /// `server.listAcpRegistrySessions`: lists an ACP agent's native sessions for a project.
    ServerListAcpRegistrySessions,
    "server.listAcpRegistrySessions"
);
untyped_method!(
    /// `server.importAcpRegistrySession`: imports one native session into a T3 thread.
    ServerImportAcpRegistrySession,
    "server.importAcpRegistrySession"
);
untyped_method!(
    /// `server.deleteAcpRegistrySession`: permanently deletes an unimported native session.
    ServerDeleteAcpRegistrySession,
    "server.deleteAcpRegistrySession"
);
untyped_method!(
    /// `server.listAcpRegistryProviders`: lists the agent's configurable model providers.
    ServerListAcpRegistryProviders,
    "server.listAcpRegistryProviders"
);
untyped_method!(
    /// `server.setAcpRegistryProvider`: writes non-secret routing and optional write-only headers.
    ServerSetAcpRegistryProvider,
    "server.setAcpRegistryProvider"
);
untyped_method!(
    /// `server.disableAcpRegistryProvider`: disables one configurable model provider.
    ServerDisableAcpRegistryProvider,
    "server.disableAcpRegistryProvider"
);
untyped_method!(
    /// `server.logoutAcpRegistry`: signs out of the ACP agent.
    ServerLogoutAcpRegistry,
    "server.logoutAcpRegistry"
);
untyped_method!(
    /// `server.searchAcpRegistry`: the compatible agents in the official registry.
    ServerSearchAcpRegistry,
    "server.searchAcpRegistry"
);
untyped_method!(
    /// `server.prepareAcpRegistryAgent`: downloads a registry agent before an instance uses it.
    ServerPrepareAcpRegistryAgent,
    "server.prepareAcpRegistryAgent"
);
untyped_method!(
    /// `provider.auth.start`: begins the selected account flow for one instance.
    ProviderAuthStart,
    "provider.auth.start"
);
untyped_method!(
    /// `provider.auth.respond`: answers a browser, terminal, or credentials interaction.
    ProviderAuthRespond,
    "provider.auth.respond"
);
untyped_method!(
    /// `provider.auth.complete`: hands a pasted callback URL to the provider.
    ProviderAuthComplete,
    "provider.auth.complete"
);
untyped_method!(
    /// `provider.auth.cancel`: stops the active account flow.
    ProviderAuthCancel,
    "provider.auth.cancel"
);
untyped_method!(
    /// `provider.auth.logout`: signs the instance out.
    ProviderAuthLogout,
    "provider.auth.logout"
);
untyped_method!(
    /// `provider.auth.removeMethod`: removes one incomplete saved account connection.
    ProviderAuthRemoveMethod,
    "provider.auth.removeMethod"
);
untyped_method!(
    /// `provider.chatgpt.reconnect-profile`: exports a saved registration for handoff.
    ChatGptReconnectProfile,
    "provider.chatgpt.reconnect-profile"
);
untyped_method!(
    /// `provider.chatgpt.import-profile`: imports a finished handoff profile.
    ChatGptImportProfile,
    "provider.chatgpt.import-profile"
);
untyped_method!(
    /// `provider.install.start`: installs or updates a provider runtime.
    ProviderInstallStart,
    "provider.install.start"
);
untyped_method!(
    /// `provider.install.cancel`: stops the active runtime install.
    ProviderInstallCancel,
    "provider.install.cancel"
);
untyped_method!(
    /// `provider.install.remove`: removes a managed runtime.
    ProviderInstallRemove,
    "provider.install.remove"
);

/// `provider.auth.subscribe`: the current auth state, then every change for one instance.
pub struct ProviderAuthSubscribe;

impl Method for ProviderAuthSubscribe {
    const TAG: &'static str = "provider.auth.subscribe";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `provider.install.subscribe`: the current install state, then every change for one instance.
pub struct ProviderInstallSubscribe;

impl Method for ProviderInstallSubscribe {
    const TAG: &'static str = "provider.install.subscribe";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// `provider.chatgpt.handoff.subscribe`: runs a ChatGPT sign-in on the primary environment.
pub struct ChatGptHandoffSubscribe;

impl Method for ChatGptHandoffSubscribe {
    const TAG: &'static str = "provider.chatgpt.handoff.subscribe";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

untyped_method!(
    /// `server.acceptAcpRegistryUrlAuth`: consents to the pending ACP browser sign-in.
    ServerAcceptAcpRegistryUrlAuth,
    "server.acceptAcpRegistryUrlAuth"
);
untyped_method!(
    /// `provider.consumeResetCredit`: spends one reset credit of an instance.
    ProviderConsumeResetCredit,
    "provider.consumeResetCredit"
);
untyped_method!(
    /// `projects.listIgnoredFiles`: the files git ignores in a project, for the clone dialog.
    ProjectsListIgnoredFiles,
    "projects.listIgnoredFiles"
);
untyped_method!(
    /// `projects.readFile`: a workspace file's text.
    ProjectsReadFile,
    "projects.readFile"
);
untyped_method!(
    /// `projects.searchEntries`: workspace paths matching a query. `imageOnly` keeps image files.
    ProjectsSearchEntries,
    "projects.searchEntries"
);
untyped_method!(
    /// `filesystem.getMetadata`: kind, size, and type for absolute host paths.
    FilesystemGetMetadata,
    "filesystem.getMetadata"
);
untyped_method!(
    /// `projects.writeFile`: writes a workspace file.
    ProjectsWriteFile,
    "projects.writeFile"
);
untyped_method!(
    /// Publishes the checkout through the selected hosting provider.
    SourceControlPublishRepository,
    "sourceControl.publishRepository"
);
untyped_method!(
    /// `projectClone.start`: begins a clone and adds the project once it lands.
    ProjectCloneStart,
    "projectClone.start"
);
untyped_method!(
    /// Retries a failed tracked clone for its existing project.
    ProjectCloneRetry,
    "projectClone.retry"
);
untyped_method!(
    /// `pullRequests.list`: the pull requests of the projects on the environment.
    PullRequestsList,
    "pullRequests.list"
);
untyped_method!(
    /// `issues.list`: the issues of the projects on the environment.
    IssuesList,
    "issues.list"
);
untyped_method!(
    /// `issues.detail`: one issue, read through the project that serves its scope.
    IssuesDetail,
    "issues.detail"
);
untyped_method!(
    /// `pullRequests.listStats`: the list's counts per state.
    PullRequestsListStats,
    "pullRequests.listStats"
);
untyped_method!(
    /// `pullRequests.filterOptions`: the authors and labels the list can filter by.
    PullRequestsFilterOptions,
    "pullRequests.filterOptions"
);
untyped_method!(
    /// `pullRequests.summary`: one pull request's row.
    PullRequestsSummary,
    "pullRequests.summary"
);
untyped_method!(
    /// `pullRequests.routing`: the account and host a pull request is read through.
    PullRequestsRouting,
    "pullRequests.routing"
);
untyped_method!(
    /// `pullRequests.stack`: the stack a pull request belongs to, or null.
    PullRequestsStack,
    "pullRequests.stack"
);
untyped_method!(
    /// `pullRequests.linkedThreads`: the threads linked to a pull request.
    PullRequestsLinkedThreads,
    "pullRequests.linkedThreads"
);
untyped_method!(
    /// `pullRequests.detail`: a pull request's detail.
    PullRequestsDetail,
    "pullRequests.detail"
);
untyped_method!(
    /// `pullRequests.activity`: a pull request's timeline.
    PullRequestsActivity,
    "pullRequests.activity"
);
untyped_method!(
    /// `pullRequests.checks`: a pull request's checks, or null.
    PullRequestsChecks,
    "pullRequests.checks"
);
untyped_method!(
    /// `pullRequests.changeBreakdown`: a pull request's files and commits.
    PullRequestsChangeBreakdown,
    "pullRequests.changeBreakdown"
);
untyped_method!(
    /// `pullRequests.invalidate`: drops the server's cached read so the next one hits the host.
    PullRequestsInvalidate,
    "pullRequests.invalidate"
);
untyped_method!(
    /// `pullRequests.runAction`: merge, close, reopen, draft and the other actions.
    PullRequestsRunAction,
    "pullRequests.runAction"
);
untyped_method!(
    /// `pullRequests.comment`: posts a comment.
    PullRequestsComment,
    "pullRequests.comment"
);
/// `subscribeProjectClones`, a stream of the clone list that stays open until interrupted.
pub struct SubscribeProjectClones;

impl Method for SubscribeProjectClones {
    const TAG: &'static str = "subscribeProjectClones";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}
/// `scheduledTasks.subscribe`, a stream of the task list that stays open until interrupted.
pub struct SubscribeScheduledTasks;

impl Method for SubscribeScheduledTasks {
    const TAG: &'static str = "scheduledTasks.subscribe";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}
untyped_method!(
    /// `scheduledTasks.setEnabled`: pauses or resumes a task.
    ScheduledTasksSetEnabled,
    "scheduledTasks.setEnabled"
);
untyped_method!(
    /// `scheduledTasks.runNow`: starts a run of a task immediately.
    ScheduledTasksRunNow,
    "scheduledTasks.runNow"
);
untyped_method!(
    /// `scheduledTasks.upsert`: creates a task, or replaces the one `id` names.
    ScheduledTasksUpsert,
    "scheduledTasks.upsert"
);
untyped_method!(
    /// `scheduledTasks.rotateWebhookToken`: issues a new webhook URL, which ends the old one.
    ScheduledTasksRotateWebhookToken,
    "scheduledTasks.rotateWebhookToken"
);
untyped_method!(
    /// `scheduledTasks.delete`: removes a task.
    ScheduledTasksDelete,
    "scheduledTasks.delete"
);
untyped_method!(
    /// `scheduledTasks.listWebhookDeliveries`: the task's recent webhook requests.
    ScheduledTasksListWebhookDeliveries,
    "scheduledTasks.listWebhookDeliveries"
);
untyped_method!(
    /// `scheduledTasks.getWebhookDelivery`: one webhook request as the server stored it.
    ScheduledTasksGetWebhookDelivery,
    "scheduledTasks.getWebhookDelivery"
);
/// `subscribeServerConfig`: a snapshot of the server config, then its changes.
pub struct SubscribeServerConfig;

impl Method for SubscribeServerConfig {
    const TAG: &'static str = "subscribeServerConfig";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}
/// `git.runStackedAction`, a stream of progress events ending with the action's result.
pub struct GitRunStackedAction;

impl Method for GitRunStackedAction {
    const TAG: &'static str = "git.runStackedAction";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

/// Request ids are bigints on the wire, so they travel as strings.
fn id_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::String(text) => Ok(text),
        Value::Number(number) => Ok(number.to_string()),
        other => Err(serde::de::Error::custom(format!("bad request id: {other}"))),
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "_tag")]
enum ServerFrame {
    Pong,
    Chunk {
        #[serde(rename = "requestId", deserialize_with = "id_text")]
        request_id: String,
        values: Vec<Value>,
    },
    Exit {
        #[serde(rename = "requestId", deserialize_with = "id_text")]
        request_id: String,
        exit: ExitFrame,
    },
    Defect {
        defect: Value,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "_tag")]
enum ExitFrame {
    Success { value: Value },
    Failure { cause: Vec<CauseFrame> },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "_tag")]
enum CauseFrame {
    Fail { error: Value },
    Die { defect: Value },
    Interrupt,
}

/// What a server frame means to the caller.
#[derive(Debug, PartialEq)]
pub enum Event {
    Pong,
    /// One element of a stream. The element is already acknowledged in `Reaction::send`.
    Item {
        request_id: String,
        value: Value,
    },
    /// The request finished successfully (a stream ended, or a unary call returned `value`).
    Done {
        request_id: String,
        value: Value,
    },
    /// The request failed with a typed error, a defect, or an interrupt.
    Failed {
        request_id: String,
        message: String,
        /// The typed error, so peer-link callers can classify it without parsing its message.
        error: Option<Value>,
    },
    /// A defect not tied to one request.
    Defect(String),
    /// Frame this client does not understand; ignored but proves the server is alive.
    Ignored,
}

#[derive(Debug, Default, PartialEq)]
pub struct Reaction {
    /// Frames to write back (an Ack per Chunk).
    pub send: Vec<String>,
    pub events: Vec<Event>,
}

/// Request id bookkeeping for one socket. Create a new one per connection.
#[derive(Default)]
pub struct Session {
    next_id: u64,
    open: HashSet<String>,
    slow: Tracker,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the request id and the frame to send.
    pub fn request<M: Method>(&mut self, payload: &M::Payload) -> Result<(String, String), String> {
        let id = self.next_id.to_string();
        self.next_id += 1;
        let frame = json!({
            "_tag": "Request",
            "id": id,
            "tag": M::TAG,
            "payload": serde_json::to_value(payload).map_err(|error| error.to_string())?,
            "headers": [],
        });
        self.open.insert(id.clone());
        if !M::STREAMING {
            self.slow
                .start(&id, M::TAG, Instant::now(), SystemTime::now());
        }
        Ok((id, frame.to_string()))
    }

    /// The unary requests still waiting past their threshold, in the order they turned slow.
    pub fn slow(&self, now: Instant) -> Vec<SlowRequest> {
        self.slow.slow(now)
    }

    /// When the next waiting request turns slow.
    pub fn next_slow(&self, now: Instant) -> Option<Duration> {
        self.slow.next_slow(now)
    }

    /// The frame that stops a stream, as `Fiber.interrupt` does on the web client.
    pub fn interrupt(&mut self, id: &str) -> String {
        self.open.remove(id);
        self.slow.finish(id);
        json!({ "_tag": "Interrupt", "requestId": id }).to_string()
    }

    pub fn react(&mut self, text: &str) -> Reaction {
        let mut reaction = Reaction::default();
        let Ok(frame) = serde_json::from_str::<ServerFrame>(text) else {
            reaction.events.push(Event::Ignored);
            return reaction;
        };
        match frame {
            ServerFrame::Pong => reaction.events.push(Event::Pong),
            ServerFrame::Chunk { request_id, values } => {
                // The server holds the next chunk until the previous one is acked.
                reaction
                    .send
                    .push(json!({ "_tag": "Ack", "requestId": request_id }).to_string());
                for value in values {
                    reaction.events.push(Event::Item {
                        request_id: request_id.clone(),
                        value,
                    });
                }
            }
            ServerFrame::Exit { request_id, exit } => {
                self.open.remove(&request_id);
                self.slow.finish(&request_id);
                reaction.events.push(match exit {
                    ExitFrame::Success { value } => Event::Done { request_id, value },
                    ExitFrame::Failure { cause } => {
                        let (message, error) = describe_cause(&cause);
                        Event::Failed {
                            request_id,
                            message,
                            error,
                        }
                    }
                });
            }
            ServerFrame::Defect { defect } => {
                reaction.events.push(Event::Defect(defect.to_string()))
            }
            ServerFrame::Unknown => reaction.events.push(Event::Ignored),
        }
        reaction
    }
}

// Mirrors the web's `Cause.squash(cause).message`: the first failure wins, then the first defect.
// Contract errors compute `message` from a getter that is not on the wire, so fall back to the
// fields those getters usually return.
fn describe_cause(cause: &[CauseFrame]) -> (String, Option<Value>) {
    let squashed = cause
        .iter()
        .find_map(|entry| match entry {
            CauseFrame::Fail { error } => Some(error),
            _ => None,
        })
        .or_else(|| {
            cause.iter().find_map(|entry| match entry {
                CauseFrame::Die { defect } => Some(defect),
                _ => None,
            })
        });
    let message = match squashed {
        Some(error) => error_message(error),
        None if cause.is_empty() => "request failed".to_owned(),
        None => "interrupted".to_owned(),
    };
    let error = cause.iter().find_map(|entry| match entry {
        CauseFrame::Fail { error } => Some(error.clone()),
        _ => None,
    });
    (message, error)
}

/// Leads the message of a pull request failure the host reported as not found, so the panel can
/// title it as the web does; `split_not_found` removes it.
pub const NOT_FOUND_MARK: &str = "\u{1f}not-found\u{1f}";

/// The message and whether it carries `NOT_FOUND_MARK`.
pub fn split_not_found(message: &str) -> (&str, bool) {
    match message.strip_prefix(NOT_FOUND_MARK) {
        Some(rest) => (rest, true),
        None => (message, false),
    }
}

/// `PullRequestUnavailableError.message` and `PullRequestOperationError.message`, which are
/// getters and so are not on the wire.
fn pull_request_message(error: &Value) -> Option<String> {
    let field = |key: &str| {
        error
            .get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
    };
    match error.get("_tag").and_then(Value::as_str)? {
        "PullRequestOperationError" => {
            let text = format!(
                "Pull request operation {} failed: {}",
                field("operation")?,
                field("detail")?
            );
            Some(if field("reason") == Some("not-found") {
                format!("{NOT_FOUND_MARK}{text}")
            } else {
                text
            })
        }
        "PullRequestUnavailableError" => Some(
            match field("reason")? {
                "cli-missing" => field("requirement")
                    .unwrap_or("The tool this host is read through is not installed or set up."),
                "cli-unauthenticated" => {
                    field("requirement").unwrap_or("This host has no working credentials.")
                }
                "provider-unsupported" => {
                    "Change requests cannot be browsed for this project's host yet."
                }
                "repository-without-project" => {
                    if let Some(host) = field("host") {
                        return Some(format!(
                            "No project in T3 Code is on {host}. Add any {host} project to read its change requests."
                        ));
                    }
                    return Some(format!(
                        "{} is not a project in T3 Code. Add it as a project to read its change requests.",
                        field("repository").unwrap_or("This repository")
                    ));
                }
                _ => return None,
            }
            .to_owned(),
        ),
        "EnvironmentScopeRequiredError" => {
            let scope = field("requiredPermission").or_else(|| field("requiredScope"))?;
            Some(format!(
                "This request needs the {scope} scope, which this client does not have."
            ))
        }
        "EnvironmentAuthInvalidError" => {
            let reason = field("credentialFailureReason").or_else(|| field("reason"))?;
            Some(format!(
                "The environment rejected this client's credentials ({reason})."
            ))
        }
        "EnvironmentRequestInvalidError" => Some(format!(
            "The environment rejected the request ({}).",
            field("reason")?
        )),
        "EnvironmentOperationForbiddenError" => Some(format!(
            "The environment refused this operation ({}).",
            field("reason")?
        )),
        "EnvironmentInternalError" => Some(format!(
            "The environment failed to answer this request ({}).",
            field("reason")?
        )),
        "EnvironmentResourceNotFoundError" => Some(format!(
            "The environment could not find what this request named ({}).",
            field("reason")?
        )),
        _ => None,
    }
}

/// `ServerSettingsError.message` is computed by the contract and is not on the wire.
fn server_settings_message(error: &Value) -> Option<String> {
    if error["_tag"] != "ServerSettingsError" || error["message"].is_string() {
        return None;
    }
    let field = |key: &str| error[key].as_str();
    let operation = field("operation")?;
    Some(match operation {
        "write-managed-setting" => format!(
            "{} is managed by {} and cannot be changed.",
            field("managedSetting").unwrap_or("This setting"),
            field("managedBy").unwrap_or("your organization")
        ),
        "use-disallowed-provider" => format!(
            "{} policy does not allow the {} provider.",
            field("managedBy").map_or("Your organization's".into(), |name| format!("{name}'s")),
            field("providerLabel")
                .or_else(|| field("providerInstanceId"))
                .unwrap_or("this")
        ),
        _ => {
            let provider = field("providerInstanceId")
                .map(|id| format!(" for provider {id}"))
                .unwrap_or_default();
            let variable = field("environmentVariable")
                .map(|name| format!(" and environment variable {name}"))
                .unwrap_or_default();
            format!(
                "Server settings {operation} failed{provider}{variable} at {}.",
                field("settingsPath")?
            )
        }
    })
}

pub(crate) fn error_message(error: &Value) -> String {
    if let Some(text) = error.as_str() {
        return text.to_owned();
    }
    if let Some(text) = pull_request_message(error) {
        return text;
    }
    if error["_tag"] == "SourceControlSignInError"
        && let Some(detail) = error["detail"].as_str().filter(|detail| !detail.is_empty())
    {
        return detail.to_owned();
    }
    if let Some(text) = server_settings_message(error) {
        return text;
    }
    ["message", "reason", "detail", "_tag"]
        .iter()
        .find_map(|key| error.get(key).and_then(Value::as_str))
        .filter(|text| !text.is_empty())
        .map_or_else(|| error.to_string(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_control_sign_in_failure_uses_the_server_detail() {
        assert_eq!(
            error_message(&json!({
                "_tag": "SourceControlSignInError",
                "reason": "expired",
                "detail": "The device code expired. Start again."
            })),
            "The device code expired. Start again."
        );
    }

    #[test]
    fn pull_request_failures_read_as_the_web_message() {
        let operation = json!({
            "_tag": "PullRequestOperationError",
            "operation": "detail",
            "detail": "requests are paused",
        });
        assert_eq!(
            error_message(&operation),
            "Pull request operation detail failed: requests are paused"
        );
        let missing = json!({
            "_tag": "PullRequestOperationError",
            "operation": "detail",
            "detail": "no such pull request",
            "reason": "not-found",
        });
        let message = error_message(&missing);
        let (text, not_found) = split_not_found(&message);
        assert!(not_found);
        assert_eq!(
            text,
            "Pull request operation detail failed: no such pull request"
        );
        assert_eq!(split_not_found("plain"), ("plain", false));
        let unavailable = json!({
            "_tag": "PullRequestUnavailableError",
            "reason": "cli-unauthenticated",
            "requirement": "Run gh auth login.",
        });
        assert_eq!(error_message(&unavailable), "Run gh auth login.");
        assert_eq!(
            error_message(&json!({"_tag": "PullRequestUnavailableError", "reason": "cli-missing"})),
            "The tool this host is read through is not installed or set up."
        );
        let scope = json!({
            "_tag": "EnvironmentScopeRequiredError",
            "code": "insufficient_scope",
            "requiredScope": "orchestration:read",
            "traceId": "trace",
        });
        assert_eq!(
            error_message(&scope),
            "This request needs the orchestration:read scope, which this client does not have."
        );
        let auth = json!({
            "_tag": "EnvironmentAuthInvalidError",
            "code": "auth_invalid",
            "reason": "expired",
            "credentialFailureReason": "session_expired",
            "traceId": "trace",
        });
        assert_eq!(
            error_message(&auth),
            "The environment rejected this client's credentials (session_expired)."
        );
        let unattached = json!({
            "_tag": "PullRequestUnavailableError",
            "reason": "repository-without-project",
            "host": "github.com",
        });
        assert_eq!(
            error_message(&unattached),
            "No project in T3 Code is on github.com. Add any github.com project to read its change requests."
        );
    }

    #[test]
    fn request_frame_matches_the_effect_envelope() {
        let mut session = Session::new();
        let payload = wire::SubscribeShellPayload {
            request_completion_marker: Some(true),
            ..Default::default()
        };
        let (id, frame) = session.request::<SubscribeShell>(&payload).expect("frame");
        let value: Value = serde_json::from_str(&frame).expect("json");
        assert_eq!(id, "0");
        assert_eq!(
            value,
            json!({
                "_tag": "Request",
                "id": "0",
                "tag": "orchestration.subscribeShell",
                "payload": { "requestCompletionMarker": true },
                "headers": [],
            })
        );
        let (second, _) = session.request::<SubscribeShell>(&payload).expect("frame");
        assert_eq!(second, "1");
    }

    #[test]
    fn mcp_gateway_sign_in_frames_match_the_contract() {
        let mut session = Session::new();

        let (_, start) = session
            .request::<McpGatewaySignInStart>(&McpGatewayServerInput {
                server: "linear".to_owned(),
            })
            .expect("start frame");
        assert_eq!(
            serde_json::from_str::<Value>(&start).expect("json"),
            json!({
                "_tag": "Request",
                "id": "0",
                "tag": "mcpGateway.signIn.start",
                "payload": { "server": "linear" },
                "headers": [],
            })
        );

        let complete = McpGatewaySignInCompleteInput {
            server: "linear".to_owned(),
            callback_url: "https://localhost/callback?code=test-code".to_owned(),
        };
        assert!(!format!("{complete:?}").contains("test-code"));
        let (_, complete) = session
            .request::<McpGatewaySignInComplete>(&complete)
            .expect("complete frame");
        assert_eq!(
            serde_json::from_str::<Value>(&complete).expect("json"),
            json!({
                "_tag": "Request",
                "id": "1",
                "tag": "mcpGateway.signIn.complete",
                "payload": {
                    "server": "linear",
                    "callbackUrl": "https://localhost/callback?code=test-code",
                },
                "headers": [],
            })
        );

        let (_, sign_out) = session
            .request::<McpGatewaySignOut>(&McpGatewayServerInput {
                server: "linear".to_owned(),
            })
            .expect("sign-out frame");
        assert_eq!(
            serde_json::from_str::<Value>(&sign_out).expect("json"),
            json!({
                "_tag": "Request",
                "id": "2",
                "tag": "mcpGateway.signOut",
                "payload": { "server": "linear" },
                "headers": [],
            })
        );
    }

    #[test]
    fn broker_sandbox_methods_use_the_existing_contract_tags() {
        let mut session = Session::new();
        let (_, frame) = session
            .request::<SandboxesList>(&json!({}))
            .expect("list frame");
        let value: Value = serde_json::from_str(&frame).expect("json");
        assert_eq!(value["tag"], "sandboxes.list");
        assert_eq!(value["payload"], json!({}));

        let payload = json!({
            "requestId": "command-1",
            "name": "review-sandbox",
            "timeoutMs": 900_000
        });
        let (_, frame) = session
            .request::<SandboxesCreate>(&payload)
            .expect("create frame");
        let value: Value = serde_json::from_str(&frame).expect("json");
        assert_eq!(value["tag"], "sandboxes.create");
        assert_eq!(value["payload"], payload);

        let payload = json!({"id": "resource-1", "limit": 20});
        let (_, frame) = session
            .request::<SandboxesListConversations>(&payload)
            .expect("conversation list frame");
        let value: Value = serde_json::from_str(&frame).expect("json");
        assert_eq!(value["tag"], "sandboxes.listConversations");
        assert_eq!(value["payload"], payload);

        let payload = json!({"id": "resource-1", "requestId": "command-2"});
        let (_, frame) = session
            .request::<SandboxesStartConversation>(&payload)
            .expect("start conversation frame");
        let value: Value = serde_json::from_str(&frame).expect("json");
        assert_eq!(value["tag"], "sandboxes.startConversation");
        assert_eq!(value["payload"], payload);
    }

    #[test]
    fn interrupt_frame_names_the_request() {
        assert_eq!(
            Session::new().interrupt("4"),
            r#"{"_tag":"Interrupt","requestId":"4"}"#
        );
    }

    #[test]
    fn chunk_is_acked_once_and_yields_each_value() {
        let mut session = Session::new();
        let reaction =
            session.react(r#"{"_tag":"Chunk","requestId":"3","values":[{"a":1},{"a":2}]}"#);
        assert_eq!(
            reaction.send,
            vec![r#"{"_tag":"Ack","requestId":"3"}"#.to_owned()]
        );
        assert_eq!(
            reaction.events,
            vec![
                Event::Item {
                    request_id: "3".into(),
                    value: json!({"a":1})
                },
                Event::Item {
                    request_id: "3".into(),
                    value: json!({"a":2})
                },
            ]
        );
    }

    #[test]
    fn numeric_request_ids_are_accepted() {
        let reaction = Session::new().react(r#"{"_tag":"Chunk","requestId":7,"values":[1]}"#);
        assert_eq!(
            reaction.send,
            vec![r#"{"_tag":"Ack","requestId":"7"}"#.to_owned()]
        );
    }

    #[test]
    fn exit_success_failure_defect_and_pong() {
        let mut session = Session::new();
        assert_eq!(
            session
                .react(r#"{"_tag":"Exit","requestId":"1","exit":{"_tag":"Success","value":null}}"#)
                .events,
            vec![Event::Done {
                request_id: "1".into(),
                value: Value::Null
            }]
        );
        let failed = session.react(
            r#"{"_tag":"Exit","requestId":"2","exit":{"_tag":"Failure","cause":[{"_tag":"Fail","error":{"_tag":"Nope"}},{"_tag":"Interrupt","fiberId":1}]}}"#,
        );
        assert_eq!(
            failed.events,
            vec![Event::Failed {
                request_id: "2".into(),
                message: "Nope".into(),
                error: Some(serde_json::json!({"_tag": "Nope"})),
            }]
        );
        let reasoned = session.react(
            r#"{"_tag":"Exit","requestId":"3","exit":{"_tag":"Failure","cause":[{"_tag":"Die","defect":"boom"},{"_tag":"Fail","error":{"_tag":"DeviceEasAccountError","reason":"No Expo credential"}}]}}"#,
        );
        assert_eq!(
            reasoned.events,
            vec![Event::Failed {
                request_id: "3".into(),
                message: "No Expo credential".into(),
                error: Some(serde_json::json!({
                    "_tag": "DeviceEasAccountError",
                    "reason": "No Expo credential"
                })),
            }]
        );
        assert!(matches!(
            session.react(r#"{"_tag":"Defect","defect":"boom"}"#).events[0],
            Event::Defect(_)
        ));
        assert_eq!(
            session.react(r#"{"_tag":"Pong"}"#).events,
            vec![Event::Pong]
        );
        assert_eq!(session.react("not json").events, vec![Event::Ignored]);
        assert_eq!(
            session.react(r#"{"_tag":"Mystery"}"#).events,
            vec![Event::Ignored]
        );
    }
}
