//! Settings > Environments linked machines (`LinkedEnvironmentsSettings.tsx`,
//! `LinkSeveralEnvironments.tsx`): the peer-link wire contracts, what a link's health and a
//! machine's eligibility mean, and the batch outcomes. The panel and dialogs only draw this.

use crate::permissions::PermissionState;
use crate::projects::MachineKind;
use crate::usage::parse_timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The outcome of one peer-link RPC or pairing-code mint. The typed error stays available for
/// batch classification; `Done` carries the method's success value.
#[derive(Clone, PartialEq, Eq)]
pub enum LinkCallEvent {
    Done(Value),
    Failed {
        message: String,
        error: Option<Value>,
    },
}

impl std::fmt::Debug for LinkCallEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Done(_) => f.debug_struct("Done").finish_non_exhaustive(),
            Self::Failed { .. } => f.debug_struct("Failed").finish_non_exhaustive(),
        }
    }
}

/// `AuthMcpClientAccess` from packages/contracts/src/auth.ts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PeerLinkAccess {
    ReadOnly,
    ApprovalRequired,
    AutoAcceptEdits,
    Auto,
    FullAccess,
}

impl PeerLinkAccess {
    pub const ALL: [Self; 5] = [
        Self::ReadOnly,
        Self::ApprovalRequired,
        Self::AutoAcceptEdits,
        Self::Auto,
        Self::FullAccess,
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::ApprovalRequired => "approval-required",
            Self::AutoAcceptEdits => "auto-accept-edits",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
        }
    }

    /// `accessConfig` / `runtimeModeConfig` in the web pickers.
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read only",
            Self::ApprovalRequired => "Supervised",
            Self::AutoAcceptEdits => "Auto-accept edits",
            Self::Auto => "Auto",
            Self::FullAccess => "Full access",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ReadOnly => {
                "Read projects and threads. Cannot start, message or change anything."
            }
            Self::ApprovalRequired => "Ask before commands and file changes.",
            Self::AutoAcceptEdits => "Auto-approve edits, ask before other actions.",
            Self::Auto => "Supported providers approve routine actions; others still ask.",
            Self::FullAccess => "Allow commands and edits without prompts.",
        }
    }
}

/// `mcpClientScopes`: the scopes a link at `access` needs on the session that creates its code.
pub fn mcp_client_scopes(access: PeerLinkAccess) -> &'static [&'static str] {
    match access {
        PeerLinkAccess::ReadOnly => &["orchestration:read"],
        PeerLinkAccess::FullAccess => &[
            "orchestration:read",
            "orchestration:operate",
            "settings:write",
            "source-control:write",
        ],
        _ => &["orchestration:read", "orchestration:operate"],
    }
}

/// Whether a session may mint a peer-link code or pair through at `access`.
pub fn may_mint(permission: &PermissionState) -> bool {
    permission.grants(crate::permissions::ScopeRequirement::AccessWrite)
}

/// `clientRpcRequiredScopes` for `peerLinks.pairLink`: access plus the link's own scopes.
pub fn may_pair_through(permission: &PermissionState, access: PeerLinkAccess) -> bool {
    may_mint(permission)
        && mcp_client_scopes(access)
            .iter()
            .all(|scope| permission.grants_named(scope))
}

/// `PeerLinkStatus`: whether the peer answered when the list was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PeerLinkStatus {
    Reachable,
    Unreachable,
    Expired,
}

/// `PeerLinkSummary` from packages/contracts/src/peerLink.ts.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerLinkSummary {
    pub environment_id: String,
    pub label: String,
    #[serde(default)]
    pub urls: Vec<String>,
    pub access: PeerLinkAccess,
    pub linked_at: String,
    pub expires_at: String,
    pub last_reached_at: Option<String>,
    pub last_error: Option<String>,
    pub status: PeerLinkStatus,
}

/// The successful `peerLinks.link` answer; the row uses its name.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedPeer {
    pub environment_id: String,
    pub label: String,
}

/// `PeerLinkCreateInput`. `Debug` redacts the one-time pairing code.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkCreate {
    pub url: String,
    pub alternate_urls: Vec<String>,
    pub pairing_code: String,
    pub access: PeerLinkAccess,
    pub expected_environment_id: Option<String>,
    pub expected_label: Option<String>,
}

impl std::fmt::Debug for LinkCreate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LinkCreate")
            .field("url", &self.url)
            .field("alternate_urls", &self.alternate_urls)
            .field("pairing_code", &"<redacted>")
            .field("access", &self.access)
            .field("expected_environment_id", &self.expected_environment_id)
            .field("expected_label", &self.expected_label)
            .finish()
    }
}

impl LinkCreate {
    pub fn to_json(&self) -> Value {
        let mut value = json!({
            "url": self.url,
            "pairingCode": self.pairing_code,
            "access": self.access.wire(),
        });
        if !self.alternate_urls.is_empty() {
            value["alternateUrls"] = json!(self.alternate_urls);
        }
        if let Some(environment_id) = &self.expected_environment_id {
            value["expectedEnvironmentId"] = json!(environment_id);
        }
        if let Some(label) = &self.expected_label {
            value["expectedLabel"] = json!(label);
        }
        value
    }
}

/// The `peerLinks.pairLink` answer: a one-time code, or why the linked machine gave none.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PairLinkResult {
    Credential {
        environment_id: String,
        label: String,
        #[serde(default)]
        urls: Vec<String>,
        credential: String,
        expires_at: String,
    },
    Unsupported {
        environment_id: String,
        label: String,
        #[serde(default)]
        urls: Vec<String>,
        reason: String,
    },
}

/// The payload and reply of the peer-link pairing-code mint (`AuthCreatePairingCredentialInput`).
pub fn mint_payload(access: PeerLinkAccess) -> Value {
    json!({
        "label": "T3 Code link",
        "access": access.wire(),
        "purpose": "peer-link",
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MintedPairingCode {
    pub id: String,
    pub credential: String,
    #[serde(default)]
    pub label: Option<String>,
    pub expires_at: String,
}

pub fn minted_code(value: &Value) -> Option<String> {
    serde_json::from_value::<MintedPairingCode>(value.clone())
        .ok()
        .map(|minted| minted.credential)
        .filter(|credential| !credential.is_empty())
}

/// A list request's state, as `linkListState` presents it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkListState {
    Loading,
    Failed,
    Loaded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkList {
    Loading,
    Failed(String),
    Loaded(Vec<PeerLinkSummary>),
}

impl LinkList {
    pub fn state(&self) -> LinkListState {
        match self {
            Self::Loading => LinkListState::Loading,
            Self::Failed(_) => LinkListState::Failed,
            Self::Loaded(_) => LinkListState::Loaded,
        }
    }

    pub fn links(&self) -> Option<&[PeerLinkSummary]> {
        match self {
            Self::Loaded(links) => Some(links),
            _ => None,
        }
    }
}

const EXPIRY_WARNING_DAYS: i64 = 5;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// `PeerLinkHealth` from packages/client-runtime/src/state/peerLinks.ts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerLinkHealth {
    Reachable { expires_in_days: Option<i64> },
    Unreachable { detail: Option<String> },
    Failing { detail: String },
    Expired,
}

pub fn peer_link_health(link: &PeerLinkSummary, now_ms: i64) -> PeerLinkHealth {
    let expires_at = parse_timestamp(&link.expires_at).unwrap_or(i64::MAX);
    if link.status == PeerLinkStatus::Expired || expires_at <= now_ms {
        return PeerLinkHealth::Expired;
    }
    if link.status == PeerLinkStatus::Unreachable {
        return PeerLinkHealth::Unreachable {
            detail: link.last_error.clone(),
        };
    }
    if let Some(detail) = &link.last_error {
        return PeerLinkHealth::Failing {
            detail: detail.clone(),
        };
    }
    let days = ((expires_at - now_ms) as f64 / DAY_MS as f64).ceil() as i64;
    PeerLinkHealth::Reachable {
        expires_in_days: (days <= EXPIRY_WARNING_DAYS).then_some(days),
    }
}

pub fn peer_link_status_text(health: &PeerLinkHealth) -> String {
    match health {
        PeerLinkHealth::Expired => "Expired. Link it again with a new pairing code.".to_owned(),
        PeerLinkHealth::Unreachable { detail } => detail
            .clone()
            .unwrap_or_else(|| "Not answering right now.".to_owned()),
        PeerLinkHealth::Failing { detail } => detail.clone(),
        PeerLinkHealth::Reachable {
            expires_in_days: Some(days),
        } => format!(
            "Expires in {days} {}. Link it again to renew.",
            if *days == 1 { "day" } else { "days" }
        ),
        PeerLinkHealth::Reachable {
            expires_in_days: None,
        } => "Reachable".to_owned(),
    }
}

/// A machine the user could link an environment to (`LinkableMachine`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkableMachine {
    /// The environment's real id, as a link names it.
    pub environment_id: String,
    /// The scope id whose connection reaches it (`primary` or a saved id).
    pub scope_id: String,
    pub label: String,
    pub machine: MachineKind,
    pub connected: bool,
    pub connect_only: bool,
    /// A live session here can mint a pairing code. Web reads this separately from the
    /// candidate's batch eligibility (`usePreparedConnection` + `AuthAccessWriteScope`).
    pub mint_ready: bool,
    pub linked: bool,
    pub urls: Vec<String>,
    /// This app's session there may create pairing codes (`access:write`).
    pub access_write: bool,
}

/// Why a batch cannot link a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkBatchBlock {
    LinksUnknown,
    Linked,
    NotConnected,
    NoAccess,
    NoAddress,
}

/// `LINK_BATCH_CONCURRENCY`: pairings a batch opens at once.
pub const LINK_BATCH_CONCURRENCY: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkBatchCandidate {
    pub machine: LinkableMachine,
    pub blocked: Option<LinkBatchBlock>,
}

/// `linkBatchCandidates`: until the source's links load, no machine is offered, because linking
/// an already-linked machine would replace its working token.
pub fn link_batch_candidates(
    machines: &[LinkableMachine],
    links: LinkListState,
) -> Vec<LinkBatchCandidate> {
    machines
        .iter()
        .map(|machine| LinkBatchCandidate {
            machine: machine.clone(),
            blocked: if links != LinkListState::Loaded {
                Some(LinkBatchBlock::LinksUnknown)
            } else if machine.linked {
                Some(LinkBatchBlock::Linked)
            } else if !machine.connected {
                Some(LinkBatchBlock::NotConnected)
            } else if !machine.access_write {
                Some(LinkBatchBlock::NoAccess)
            } else if machine.urls.is_empty() {
                Some(LinkBatchBlock::NoAddress)
            } else {
                None
            },
        })
        .collect()
}

pub fn link_batch_block_label(blocked: LinkBatchBlock) -> &'static str {
    match blocked {
        LinkBatchBlock::LinksUnknown => "Not known yet whether it is linked",
        LinkBatchBlock::Linked => "Already linked",
        LinkBatchBlock::NotConnected => "This app is not connected to it",
        LinkBatchBlock::NoAccess => "Your session there cannot create pairing codes",
        LinkBatchBlock::NoAddress => "No address another machine can reach",
    }
}

/// `LinkBackOffer`: whether linking `source` to `target` can also link back with no pasted code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkBackBlock {
    TargetLinksOff,
    TargetNoAccess,
    SourceNoAccess,
    SourceNoAddress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkBackOffer {
    Offered,
    Blocked(LinkBackBlock),
    Hidden,
}

pub struct LinkBackTarget<'a> {
    pub connected: bool,
    pub offers_links: bool,
    pub writable: bool,
    /// `None` until the target's own links are known.
    pub links: Option<&'a [PeerLinkSummary]>,
}

pub struct LinkBackSource<'a> {
    pub environment_id: &'a str,
    pub connected: bool,
    pub writable: bool,
    pub urls: &'a [String],
}

pub fn link_back_offer(
    target: Option<LinkBackTarget<'_>>,
    source: &LinkBackSource<'_>,
) -> LinkBackOffer {
    let Some(target) = target else {
        return LinkBackOffer::Hidden;
    };
    if !target.connected || !source.connected {
        return LinkBackOffer::Hidden;
    }
    if !target.offers_links {
        return LinkBackOffer::Blocked(LinkBackBlock::TargetLinksOff);
    }
    if !target.writable {
        return LinkBackOffer::Blocked(LinkBackBlock::TargetNoAccess);
    }
    if !source.writable {
        return LinkBackOffer::Blocked(LinkBackBlock::SourceNoAccess);
    }
    if source.urls.is_empty() {
        return LinkBackOffer::Blocked(LinkBackBlock::SourceNoAddress);
    }
    if target.links.is_none_or(|links| {
        links.iter().any(|link| {
            link.environment_id == source.environment_id && link.status != PeerLinkStatus::Expired
        })
    }) {
        return LinkBackOffer::Hidden;
    }
    LinkBackOffer::Offered
}

pub fn link_back_block_label(blocked: LinkBackBlock, source: &str, target: &str) -> String {
    match blocked {
        LinkBackBlock::TargetLinksOff => {
            format!("{target} cannot link back: Linked environments is off there.")
        }
        LinkBackBlock::TargetNoAccess => {
            format!("{target} cannot link back: your session there cannot create links.")
        }
        LinkBackBlock::SourceNoAccess => format!(
            "{target} cannot link back: your session on {source} cannot create pairing codes."
        ),
        LinkBackBlock::SourceNoAddress => {
            format!("{target} cannot link back: this app has no address for {source} it can reach.")
        }
    }
}

/// One environment that can fetch a pairing code for a machine it links to at full access.
pub struct LinkThroughHost<'a> {
    pub scope_id: &'a str,
    pub environment_id: &'a str,
    pub links: &'a [PeerLinkSummary],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkThroughRoute {
    pub via_scope: String,
    pub via_environment_id: String,
    pub environment_id: String,
    pub label: String,
    pub urls: Vec<String>,
}

/// `linkThroughRoutes`: only full-access, reachable links on connected writable hosts.
pub fn link_through_routes(
    source_environment_id: &str,
    hosts: &[LinkThroughHost<'_>],
    now_ms: i64,
) -> Vec<LinkThroughRoute> {
    let mut routes: Vec<LinkThroughRoute> = Vec::new();
    for host in hosts {
        if host.environment_id == source_environment_id {
            continue;
        }
        for link in host.links {
            if link.environment_id == source_environment_id
                || link.access != PeerLinkAccess::FullAccess
                || routes
                    .iter()
                    .any(|route| route.environment_id == link.environment_id)
                || !matches!(
                    peer_link_health(link, now_ms),
                    PeerLinkHealth::Reachable { .. }
                )
            {
                continue;
            }
            routes.push(LinkThroughRoute {
                via_scope: host.scope_id.to_owned(),
                via_environment_id: host.environment_id.to_owned(),
                environment_id: link.environment_id.clone(),
                label: link.label.clone(),
                urls: link.urls.clone(),
            });
        }
    }
    routes
}

/// `PeerLinkFailureKind` and the batch-only `no_code`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkBatchFailure {
    Unreachable,
    CodeRefused,
    WrongEnvironment,
    NoCode,
    Other,
}

pub fn link_batch_failure_label(failure: LinkBatchFailure) -> &'static str {
    match failure {
        LinkBatchFailure::Unreachable => "Unreachable",
        LinkBatchFailure::CodeRefused => "Pairing code refused",
        LinkBatchFailure::WrongEnvironment => "Another environment answered",
        LinkBatchFailure::NoCode => "Could not get a pairing code there",
        LinkBatchFailure::Other => "Could not link",
    }
}

fn link_failure(error: Option<&Value>) -> LinkBatchFailure {
    let Some(error) = error else {
        return LinkBatchFailure::Other;
    };
    if error.get("_tag").and_then(Value::as_str) != Some("PeerLinkError") {
        return LinkBatchFailure::Other;
    }
    let reason = error.get("reason").and_then(Value::as_str).unwrap_or("");
    if error.get("answeredAs").and_then(Value::as_str).is_some() {
        LinkBatchFailure::WrongEnvironment
    } else {
        match reason {
            "unreachable" | "not_a_t3_environment" => LinkBatchFailure::Unreachable,
            "pairing_rejected" => LinkBatchFailure::CodeRefused,
            _ => LinkBatchFailure::Other,
        }
    }
}

/// Use structured reasons. Even a typed error can carry remote text from the pairing response.
pub fn link_failure_display(error: Option<&Value>) -> (LinkBatchFailure, String) {
    let failure = link_failure(error);
    (failure, link_batch_failure_label(failure).to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkAttemptOutcome {
    Linked,
    Failed {
        failure: LinkBatchFailure,
        detail: Option<String>,
    },
}

/// `back` is set only when the link back was asked for; it never changes the link itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkBatchOutcome {
    Linked {
        back: Option<LinkAttemptOutcome>,
    },
    Failed {
        failure: LinkBatchFailure,
        detail: Option<String>,
    },
}

pub fn link_batch_summary(
    outcomes: &std::collections::HashMap<String, LinkBatchOutcome>,
) -> (usize, Vec<String>) {
    let failed = outcomes
        .iter()
        .filter(|(_, outcome)| matches!(outcome, LinkBatchOutcome::Failed { .. }))
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    (outcomes.len() - failed.len(), failed)
}

/// `linkDestination`: what a typed address sends its code to, never a username or path in it.
pub fn link_destination(address: &str) -> String {
    url::Url::parse(address.trim())
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_else(|| address.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn link(id: &str, access: PeerLinkAccess) -> PeerLinkSummary {
        PeerLinkSummary {
            environment_id: id.to_owned(),
            label: id.to_uppercase(),
            urls: vec![format!("https://{id}.example")],
            access,
            linked_at: "2026-12-01T00:00:00.000Z".to_owned(),
            expires_at: "2026-12-20T00:00:00.000Z".to_owned(),
            last_reached_at: None,
            last_error: None,
            status: PeerLinkStatus::Reachable,
        }
    }

    fn now() -> i64 {
        parse_timestamp("2026-12-14T00:00:00.000Z").expect("now")
    }

    fn machine(id: &str) -> LinkableMachine {
        LinkableMachine {
            environment_id: id.to_owned(),
            scope_id: id.to_owned(),
            label: id.to_owned(),
            machine: MachineKind::Server,
            connected: true,
            connect_only: false,
            mint_ready: true,
            linked: false,
            urls: vec![format!("https://{id}.example")],
            access_write: true,
        }
    }

    #[test]
    fn health_uses_expiry_reachability_and_the_last_failed_call() {
        let mut item = link("a", PeerLinkAccess::Auto);
        assert_eq!(
            peer_link_health(&item, now()),
            PeerLinkHealth::Reachable {
                expires_in_days: None
            }
        );
        assert_eq!(
            peer_link_status_text(&peer_link_health(&item, now())),
            "Reachable"
        );

        item.expires_at = "2026-12-18T00:00:00.000Z".to_owned();
        assert_eq!(
            peer_link_health(&item, now()),
            PeerLinkHealth::Reachable {
                expires_in_days: Some(4)
            }
        );
        assert_eq!(
            peer_link_status_text(&peer_link_health(&item, now())),
            "Expires in 4 days. Link it again to renew."
        );

        item.status = PeerLinkStatus::Unreachable;
        item.last_error = Some("connection refused".to_owned());
        assert_eq!(
            peer_link_health(&item, now()),
            PeerLinkHealth::Unreachable {
                detail: Some("connection refused".to_owned())
            }
        );
        assert_eq!(
            peer_link_status_text(&peer_link_health(&item, now())),
            "connection refused"
        );

        item.status = PeerLinkStatus::Reachable;
        assert_eq!(
            peer_link_health(&item, now()),
            PeerLinkHealth::Failing {
                detail: "connection refused".to_owned()
            }
        );

        item.status = PeerLinkStatus::Expired;
        assert_eq!(peer_link_health(&item, now()), PeerLinkHealth::Expired);
        assert_eq!(
            peer_link_status_text(&peer_link_health(&item, now())),
            "Expired. Link it again with a new pairing code."
        );
    }

    #[test]
    fn health_treats_a_past_expiry_as_expired_even_when_the_server_says_reachable() {
        let mut item = link("a", PeerLinkAccess::Auto);
        item.expires_at = "2026-12-13T23:59:59.000Z".to_owned();
        assert_eq!(peer_link_health(&item, now()), PeerLinkHealth::Expired);
    }

    #[test]
    fn batch_candidates_wait_for_the_link_list_and_explain_every_block() {
        let mut machines = vec![machine("a"), machine("b"), machine("c"), machine("d")];
        machines[1].linked = true;
        machines[2].connected = false;
        machines[3].access_write = false;
        let candidates = link_batch_candidates(&machines, LinkListState::Loading);
        assert!(
            candidates
                .iter()
                .all(|candidate| candidate.blocked == Some(LinkBatchBlock::LinksUnknown))
        );
        let candidates = link_batch_candidates(&machines, LinkListState::Loaded);
        assert_eq!(candidates[0].blocked, None);
        assert_eq!(candidates[1].blocked, Some(LinkBatchBlock::Linked));
        assert_eq!(candidates[2].blocked, Some(LinkBatchBlock::NotConnected));
        assert_eq!(candidates[3].blocked, Some(LinkBatchBlock::NoAccess));
        let mut no_address = machine("e");
        no_address.urls.clear();
        assert_eq!(
            link_batch_candidates(&[no_address], LinkListState::Loaded)[0].blocked,
            Some(LinkBatchBlock::NoAddress)
        );
        let mut connect_only = machine("connect");
        connect_only.connected = false;
        connect_only.connect_only = true;
        connect_only.mint_ready = true;
        assert_eq!(
            link_batch_candidates(&[connect_only], LinkListState::Loaded)[0].blocked,
            Some(LinkBatchBlock::NotConnected)
        );
    }

    #[test]
    fn link_back_requires_both_sessions_and_an_unknown_target_stays_hidden() {
        let mut item = link("target", PeerLinkAccess::FullAccess);
        item.access = PeerLinkAccess::Auto;
        let source_urls = vec!["https://source.example".to_owned()];
        let source = LinkBackSource {
            environment_id: "source",
            connected: true,
            writable: true,
            urls: &source_urls,
        };
        let links = vec![item];
        assert_eq!(
            link_back_offer(
                Some(LinkBackTarget {
                    connected: true,
                    offers_links: true,
                    writable: true,
                    links: Some(&links),
                }),
                &source,
            ),
            LinkBackOffer::Offered
        );
        assert_eq!(
            link_back_offer(
                Some(LinkBackTarget {
                    connected: true,
                    offers_links: true,
                    writable: true,
                    links: None,
                }),
                &source,
            ),
            LinkBackOffer::Hidden
        );
        assert_eq!(
            link_back_offer(
                Some(LinkBackTarget {
                    connected: true,
                    offers_links: true,
                    writable: false,
                    links: Some(&links),
                }),
                &source,
            ),
            LinkBackOffer::Blocked(LinkBackBlock::TargetNoAccess)
        );
        let mut already = link("target", PeerLinkAccess::Auto);
        already.environment_id = "source".to_owned();
        let links = vec![already];
        assert_eq!(
            link_back_offer(
                Some(LinkBackTarget {
                    connected: true,
                    offers_links: true,
                    writable: true,
                    links: Some(&links),
                }),
                &source,
            ),
            LinkBackOffer::Hidden
        );
    }

    #[test]
    fn through_routes_use_only_reachable_full_access_links_of_other_hosts() {
        let source = link("source", PeerLinkAccess::FullAccess);
        let full = link("target", PeerLinkAccess::FullAccess);
        let mut limited = link("limited", PeerLinkAccess::Auto);
        limited.status = PeerLinkStatus::Unreachable;
        let mut expired = link("expired", PeerLinkAccess::FullAccess);
        expired.status = PeerLinkStatus::Expired;
        let host_links = vec![source, full, limited, expired];
        let hosts = vec![
            LinkThroughHost {
                scope_id: "host",
                environment_id: "host",
                links: &host_links,
            },
            LinkThroughHost {
                scope_id: "self",
                environment_id: "source",
                links: &[],
            },
        ];
        let routes = link_through_routes("source", &hosts, now());
        assert_eq!(
            routes,
            vec![LinkThroughRoute {
                via_scope: "host".to_owned(),
                via_environment_id: "host".to_owned(),
                environment_id: "target".to_owned(),
                label: "TARGET".to_owned(),
                urls: vec!["https://target.example".to_owned()],
            }]
        );
    }

    #[test]
    fn pairing_payloads_and_create_inputs_keep_the_code_out_of_debug_output() {
        let create = LinkCreate {
            url: "https://box.example".to_owned(),
            alternate_urls: vec!["https://box.tailnet".to_owned()],
            pairing_code: "SECRET-CODE".to_owned(),
            access: PeerLinkAccess::Auto,
            expected_environment_id: Some("env-1".to_owned()),
            expected_label: Some("Box".to_owned()),
        };
        assert_eq!(
            create.to_json(),
            json!({
                "url": "https://box.example",
                "alternateUrls": ["https://box.tailnet"],
                "pairingCode": "SECRET-CODE",
                "access": "auto",
                "expectedEnvironmentId": "env-1",
                "expectedLabel": "Box",
            })
        );
        assert!(!format!("{create:?}").contains("SECRET-CODE"));
        assert_eq!(
            mint_payload(PeerLinkAccess::FullAccess),
            json!({"label": "T3 Code link", "access": "full-access", "purpose": "peer-link"})
        );
        assert_eq!(
            minted_code(&json!({"id": "p", "credential": "CODE", "expiresAt": "x"})),
            Some("CODE".to_owned())
        );
    }

    #[test]
    fn link_failures_classify_structured_peer_errors() {
        assert_eq!(
            link_failure(Some(&json!({
                "_tag": "PeerLinkError",
                "reason": "pairing_rejected",
                "message": "That code was already used."
            }))),
            LinkBatchFailure::CodeRefused
        );
        assert_eq!(
            link_failure(Some(&json!({
                "_tag": "PeerLinkError",
                "reason": "unreachable",
                "message": "no answer",
                "answeredAs": "Other"
            }))),
            LinkBatchFailure::WrongEnvironment
        );
        assert_eq!(
            link_failure(Some(&json!({"_tag": "Defect", "message": "SECRET-CODE"}))),
            LinkBatchFailure::Other
        );
        assert_eq!(link_failure(None), LinkBatchFailure::Other);
    }

    #[test]
    fn failure_messages_never_echo_the_request_or_its_pairing_code() {
        let (failure, text) = link_failure_display(Some(&json!({
            "_tag": "TransportError",
            "message": "request failed: {\"pairingCode\":\"SECRET-CODE\"}",
        })));
        assert_eq!(failure, LinkBatchFailure::Other);
        assert_eq!(text, "Could not link");
        assert!(!text.contains("SECRET-CODE"));

        let (failure, text) = link_failure_display(Some(&json!({
            "_tag": "PeerLinkError",
            "reason": "pairing_rejected",
            "message": "The peer echoed SECRET-CODE.",
        })));
        assert_eq!(failure, LinkBatchFailure::CodeRefused);
        assert_eq!(text, "Pairing code refused");

        let event = LinkCallEvent::Done(json!({"credential": "SECRET-CODE"}));
        assert!(!format!("{event:?}").contains("SECRET-CODE"));
    }

    #[test]
    fn destination_strips_paths_and_credentials_from_a_typed_address() {
        assert_eq!(
            link_destination(" https://user:pass@box.example/path?q=1 "),
            "https://box.example"
        );
        assert_eq!(link_destination("box.example:3773"), "box.example:3773");
    }

    #[test]
    fn pair_through_decodes_the_server_credential_response() {
        let result = serde_json::from_value::<PairLinkResult>(json!({
            "type": "credential",
            "environmentId": "test-machine",
            "label": "Test machine",
            "urls": ["https://box.example"],
            "credential": "synthetic-credential",
            "expiresAt": "2099-01-01T00:00:00Z"
        }));
        assert!(
            matches!(result, Ok(PairLinkResult::Credential { environment_id, expires_at, .. })
            if environment_id == "test-machine" && expires_at == "2099-01-01T00:00:00Z")
        );
    }

    #[test]
    fn pair_through_needs_the_link_scopes() {
        let permitted =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                "access:write".to_owned(),
                "orchestration:read".to_owned(),
                "orchestration:operate".to_owned(),
            ]));
        assert!(may_pair_through(&permitted, PeerLinkAccess::Auto));
        assert!(!may_pair_through(&permitted, PeerLinkAccess::FullAccess));
    }
}
