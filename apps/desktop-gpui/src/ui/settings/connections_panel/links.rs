//! The Environments page's linked-machine rows and the two link dialogs. The wire and batch
//! semantics live in `settings_links`; this module routes each call on the environment whose
//! connection owns it and never treats a saved form as a link.

use super::super::devices_panel::widgets::{dialog_of, field};
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::ScopeRequirement;
use crate::settings_links::{
    LINK_BATCH_CONCURRENCY, LinkAttemptOutcome, LinkBackOffer, LinkBackSource, LinkBackTarget,
    LinkBatchCandidate, LinkBatchFailure, LinkBatchOutcome, LinkCallEvent, LinkCreate, LinkList,
    LinkListState, LinkThroughHost, LinkThroughRoute, LinkableMachine, PairLinkResult,
    PeerLinkAccess, PeerLinkHealth, PeerLinkStatus, PeerLinkSummary, link_back_block_label,
    link_back_offer, link_batch_block_label, link_batch_candidates, link_batch_failure_label,
    link_batch_summary, link_destination, link_failure_display, link_through_routes,
    may_pair_through, minted_code, peer_link_health, peer_link_status_text,
};
use gpui_component::Disableable as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{InputEvent, InputState};
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) const ANOTHER_ADDRESS: &str = "another-address";

#[derive(Clone, Debug)]
struct ScopeMachine {
    scope_id: String,
    environment_id: String,
    label: String,
    machine: MachineKind,
    connected: bool,
    access_read: bool,
    access_write: bool,
    offers_links: bool,
    permission: PermissionState,
    urls: Vec<String>,
    /// The authorized T3 Connect endpoint, when the account lists this environment.
    connect_url: Option<String>,
    connect_only: bool,
}

#[derive(Clone, Debug)]
struct SourceInfo {
    scope_id: String,
    environment_id: String,
    label: String,
    connected: bool,
    access_write: bool,
    urls: Vec<String>,
}

pub(super) struct LinkDialog {
    source: String,
    source_environment_id: String,
    source_label: String,
    source_urls: Vec<String>,
    source_connected: bool,
    source_access_write: bool,
    address: Entity<InputState>,
    pairing_code: Entity<InputState>,
    choice: Option<String>,
    access: PeerLinkAccess,
    also_link_back: bool,
    pub(super) busy: bool,
    error: Option<String>,
    mint_failed: HashSet<String>,
    through_failed: HashSet<String>,
    flow: Option<DialogFlow>,
    back: Option<BackPlan>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Debug)]
enum DialogFlow {
    Mint {
        target_id: String,
        target_label: String,
        urls: Vec<String>,
    },
    Through {
        target_id: String,
        target_label: String,
    },
    Link {
        expected_id: Option<String>,
    },
    BackMint {
        target_scope: String,
        target_id: String,
        target_label: String,
    },
    BackLink {
        target_id: String,
        target_label: String,
    },
}

#[derive(Clone, Debug)]
struct BackPlan {
    target_scope: String,
    target_id: String,
    target_label: String,
}

pub(super) struct BatchDialog {
    source: String,
    source_environment_id: String,
    source_label: String,
    source_urls: Vec<String>,
    source_access_write: bool,
    access: PeerLinkAccess,
    selected: HashSet<String>,
    outcomes: HashMap<String, LinkBatchOutcome>,
    linking: HashSet<String>,
    also_link_back: bool,
    queue: VecDeque<String>,
    current: HashMap<String, BatchCurrent>,
    linked_this_run: bool,
    error: Option<String>,
}

#[derive(Clone, Debug)]
struct BatchCurrent {
    target_scope: String,
    phase: BatchPhase,
    back: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BatchPhase {
    Mint,
    Link,
    BackMint,
    BackLink,
}

impl BatchDialog {
    pub(super) fn busy(&self) -> bool {
        !self.linking.is_empty()
    }
}

fn loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => {
            address.is_loopback() || address.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback())
        }
        None => false,
    }
}

fn push_machine_url(urls: &mut Vec<String>, url: Option<&str>) {
    let Some(url) = url.map(str::trim).filter(|url| !url.is_empty()) else {
        return;
    };
    let Ok(parsed) = url::Url::parse(url) else {
        return;
    };
    if !matches!(parsed.scheme(), "http" | "https") || loopback(&parsed) {
        return;
    }
    let origin = parsed.origin().ascii_serialization();
    if !urls.contains(&origin) {
        urls.push(origin);
    }
}

/// `linkableMachines` URL order: the server's direct endpoints, then this client's direct routes,
/// then the T3 Connect endpoint. A relay URL is never presented as a direct route.
fn machine_urls(
    environment_url: &str,
    direct_endpoints: &[String],
    state: Option<&EnvState>,
) -> Vec<String> {
    let mut urls = Vec::new();
    for endpoint in direct_endpoints {
        push_machine_url(&mut urls, Some(endpoint));
    }
    let relay_url = state.and_then(|state| state.relay_url.as_deref());
    if let Some(state) = state {
        push_machine_url(&mut urls, state.direct_url.as_deref());
        if state.via == Some(Via::Direct) {
            push_machine_url(&mut urls, Some(state.url.as_str()));
        }
    }
    if relay_url != Some(environment_url) {
        push_machine_url(&mut urls, Some(environment_url));
    }
    urls
}

fn urls_with_connect(mut urls: Vec<String>, connect: Option<&str>) -> Vec<String> {
    push_machine_url(&mut urls, connect);
    urls
}

fn remove_result(value: &serde_json::Value) -> (bool, Option<bool>) {
    (
        value
            .get("removed")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        value.get("endedThere").and_then(serde_json::Value::as_bool),
    )
}

impl ConnectionsPanel {
    fn sender_for(&self, scope: &str, cx: &App) -> Option<ActionSender> {
        self.sandboxes.read(cx).sender_for(scope)
    }

    fn scope_machines(&self, cx: &App) -> Vec<ScopeMachine> {
        let data = self.sandboxes.read(cx).scope_data(cx);
        let discovery = crate::environments::connect_discovery_snapshot();
        let connect_url = |environment_id: &str| {
            discovery
                .iter()
                .find(|environment| environment.environment_id == environment_id)
                .map(|environment| environment.endpoint.http_base_url.clone())
        };
        let mut machines = Vec::new();
        for environment in &data.environments {
            let state = self.envs.iter().find(|state| state.id == environment.id);
            let environment_id = if environment.id == "primary" {
                self.primary_environment_id
                    .clone()
                    .unwrap_or_else(|| environment.id.clone())
            } else {
                environment.id.clone()
            };
            let direct_endpoints = if environment.id == "primary" {
                self.primary_direct_endpoints.clone()
            } else {
                state
                    .map(|state| state.direct_endpoints.clone())
                    .unwrap_or_default()
            };
            let connect_url = connect_url(&environment_id);
            let connect_only = environment.id != "primary"
                && state.is_some_and(|state| state.relay_listed && !state.saved);
            machines.push(ScopeMachine {
                scope_id: environment.id.clone(),
                environment_id,
                label: environment.label.clone(),
                machine: environment.machine,
                connected: environment.connected,
                access_read: environment.permission.grants(ScopeRequirement::AccessRead),
                access_write: environment.permission.grants(ScopeRequirement::AccessWrite),
                offers_links: if environment.id == "primary" {
                    self.primary_offers_peer_links
                } else {
                    state.as_ref().is_some_and(|state| state.offers_peer_links)
                },
                permission: environment.permission.clone(),
                urls: machine_urls(&environment.display_url, &direct_endpoints, state),
                connect_url,
                connect_only,
            });
        }
        machines
    }

    fn link_hosts(&self, cx: &App) -> Vec<ScopeMachine> {
        self.scope_machines(cx)
            .into_iter()
            .filter(|machine| machine.connected && machine.access_read && machine.offers_links)
            .collect()
    }

    fn source_info(&self, scope: &str, cx: &App) -> Option<SourceInfo> {
        self.link_hosts(cx)
            .into_iter()
            .find(|machine| machine.scope_id == scope)
            .map(|machine| SourceInfo {
                scope_id: machine.scope_id,
                environment_id: machine.environment_id,
                label: machine.label,
                connected: machine.connected,
                access_write: machine.access_write,
                urls: urls_with_connect(machine.urls, machine.connect_url.as_deref()),
            })
    }

    fn writable_host_sender(
        &self,
        scope: &str,
        environment_id: &str,
        cx: &App,
    ) -> Option<ActionSender> {
        let source = self.source_info(scope, cx)?;
        if !source.access_write || source.environment_id != environment_id {
            return None;
        }
        self.sender_for(scope, cx)
    }

    pub(in crate::ui::settings) fn refresh_link_lists(&mut self, cx: &mut Context<Self>) {
        for host in self.link_hosts(cx) {
            if !matches!(self.links.get(&host.scope_id), Some(LinkList::Loading)) {
                self.request_link_list(&host.scope_id, cx);
            }
        }
        cx.notify();
    }

    fn linkable_machines(&self, source: &SourceInfo, cx: &App) -> Vec<LinkableMachine> {
        let linked = self
            .links
            .get(&source.scope_id)
            .and_then(LinkList::links)
            .unwrap_or(&[]);
        let linked_ids = linked
            .iter()
            .filter(|link| link.status != PeerLinkStatus::Expired)
            .map(|link| link.environment_id.as_str())
            .collect::<HashSet<_>>();
        let discovery = crate::environments::connect_discovery_snapshot();
        let connect_urls = discovery
            .iter()
            .map(|environment| {
                (
                    environment.environment_id.as_str(),
                    environment.endpoint.http_base_url.as_str(),
                )
            })
            .collect::<HashMap<_, _>>();
        let mut known = HashSet::new();
        let mut machines = Vec::new();
        for machine in self.scope_machines(cx) {
            if machine.scope_id == source.scope_id
                || machine.environment_id == source.environment_id
            {
                continue;
            }
            // A Connect-only row comes from the current authorized account inventory, not from a
            // stale relay route left in local state.
            if machine.connect_only && !connect_urls.contains_key(machine.environment_id.as_str()) {
                continue;
            }
            let connect = connect_urls.get(machine.environment_id.as_str()).copied();
            let mut urls = machine.urls.clone();
            push_machine_url(&mut urls, connect);
            known.insert(machine.environment_id.clone());
            let mint_ready = machine.connected && machine.access_write;
            machines.push(LinkableMachine {
                environment_id: machine.environment_id.clone(),
                scope_id: machine.scope_id.clone(),
                label: machine.label.clone(),
                machine: machine.machine,
                connected: machine.connected && !machine.connect_only,
                connect_only: machine.connect_only,
                mint_ready,
                linked: linked_ids.contains(machine.environment_id.as_str()),
                urls,
                access_write: machine.access_write,
            });
        }
        for listed in discovery.iter() {
            if listed.environment_id == source.environment_id
                || !known.insert(listed.environment_id.clone())
            {
                continue;
            }
            let state = self
                .envs
                .iter()
                .find(|state| state.id == listed.environment_id);
            let mut urls = Vec::new();
            push_machine_url(&mut urls, Some(&listed.endpoint.http_base_url));
            let connected = state.is_some_and(|state| state.phase == Phase::Connected);
            let access_write =
                state.is_some_and(|state| state.permission.grants(ScopeRequirement::AccessWrite));
            machines.push(LinkableMachine {
                environment_id: listed.environment_id.clone(),
                scope_id: listed.environment_id.clone(),
                label: state
                    .map(|state| state.label.clone())
                    .unwrap_or_else(|| listed.label.clone()),
                machine: state
                    .map(|state| state.machine)
                    .unwrap_or(MachineKind::Server),
                // `linkBatchCandidates` intentionally blocks Connect-only machines: there is no
                // saved session to mint a batch code. A single link uses `mint_ready` instead.
                connected: false,
                connect_only: true,
                mint_ready: connected && access_write,
                linked: linked_ids.contains(listed.environment_id.as_str()),
                urls,
                access_write,
            });
        }
        machines
    }

    fn through_routes(&self, source: &SourceInfo, cx: &App) -> Vec<LinkThroughRoute> {
        let machines = self.scope_machines(cx);
        let hosts = machines
            .iter()
            .filter(|machine| {
                machine.scope_id != source.scope_id
                    && machine.connected
                    && machine.access_write
                    && machine.offers_links
            })
            .filter_map(|machine| {
                let links = self.links.get(&machine.scope_id)?.links()?;
                Some(LinkThroughHost {
                    scope_id: &machine.scope_id,
                    environment_id: &machine.environment_id,
                    links,
                })
            })
            .collect::<Vec<_>>();
        link_through_routes(&source.environment_id, &hosts, now_ms())
    }

    fn ensure_link_list(&mut self, source: &str, cx: &mut Context<Self>) {
        if self.links.contains_key(source) {
            return;
        }
        self.request_link_list(source, cx);
    }

    fn request_link_list(&mut self, source: &str, cx: &mut Context<Self>) {
        if self.source_info(source, cx).is_none() {
            return;
        }
        let generation = self
            .link_generation
            .entry(source.to_owned())
            .and_modify(|generation| *generation += 1)
            .or_insert(1);
        let generation = *generation;
        self.links.insert(source.to_owned(), LinkList::Loading);
        let token = next_token();
        let Some(sender) = self.sender_for(source, cx) else {
            self.links.insert(
                source.to_owned(),
                LinkList::Failed("The environment's connection is unavailable.".to_owned()),
            );
            return;
        };
        if sender
            .try_send(Action::Call {
                token,
                call: Call::PeerLinksList,
                payload: serde_json::json!({}),
            })
            .is_err()
        {
            self.links.insert(
                source.to_owned(),
                LinkList::Failed("The environment's connection is unavailable.".to_owned()),
            );
            return;
        }
        self.pending.insert(
            token,
            Pending::LinkList {
                source: source.to_owned(),
                generation,
            },
        );
    }

    pub(super) fn linked_sections(
        &mut self,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hosts = self.link_hosts(cx);
        let host_ids = hosts
            .iter()
            .map(|host| host.scope_id.clone())
            .collect::<HashSet<_>>();
        self.links.retain(|id, _| host_ids.contains(id));
        for host in &hosts {
            self.ensure_link_list(&host.scope_id, cx);
        }
        let total = self.scope_machines(cx).len();
        hosts
            .into_iter()
            .map(|host| {
                let title = if host_ids.len() > 1 {
                    format!("Linked environments \u{b7} {}", host.label)
                } else {
                    tr("Linked environments")
                };
                let source = self.source_info(&host.scope_id, cx).unwrap_or(SourceInfo {
                    scope_id: host.scope_id.clone(),
                    environment_id: host.environment_id.clone(),
                    label: host.label.clone(),
                    connected: host.connected,
                    access_write: host.access_write,
                    urls: host.urls.clone(),
                });
                let can_link = host.access_write;
                let mut actions = Vec::new();
                if can_link {
                    if total > 2 {
                        let view = view.clone();
                        let scope = host.scope_id.clone();
                        actions.push(
                            xs_button(
                                format!("link-several-{}", host.scope_id),
                                Variant::Outline,
                                true,
                                cx,
                            )
                            .debug_selector({
                                let scope = scope.clone();
                                move || format!("link-several-{scope}")
                            })
                            .child(tr("Link several…"))
                            .on_click(move |_, window, cx| {
                                view.update(cx, |this, cx| {
                                    this.open_link_batch(scope.clone(), window, cx)
                                })
                            })
                            .into_any_element(),
                        );
                    }
                    let view = view.clone();
                    let scope = host.scope_id.clone();
                    actions.push(
                        xs_button(
                            format!("link-environment-{}", host.scope_id),
                            Variant::Primary,
                            true,
                            cx,
                        )
                        .debug_selector({
                            let scope = scope.clone();
                            move || format!("link-environment-{scope}")
                        })
                        .child(Icon::new(Icons::Plus).size(px(12.)))
                        .child(tr("Link"))
                        .on_click(move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.open_link_dialog(scope.clone(), window, cx)
                            })
                        })
                        .into_any_element(),
                    );
                }
                let action = (!actions.is_empty())
                    .then(|| h_flex().gap_2().children(actions).into_any_element());
                let rows = self.linked_rows(&source, view, window, cx);
                section_with_action(title, action, group(rows, cx)).into_any_element()
            })
            .collect()
    }

    fn linked_rows(
        &mut self,
        source: &SourceInfo,
        view: &Entity<Self>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = Tokens::of(cx);
        let can_unlink = source.access_write;
        match self.links.get(&source.scope_id) {
            None | Some(LinkList::Loading) => vec![
                div()
                    .px_4()
                    .py(px(12.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr("Loading linked environments…"))
                    .into_any_element(),
            ],
            Some(LinkList::Failed(message)) => vec![
                v_flex()
                    .px_4()
                    .py(px(12.))
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("Could not load linked environments")),
                    )
                    .child(note(message.clone(), cx))
                    .into_any_element(),
            ],
            Some(LinkList::Loaded(links)) if links.is_empty() => vec![
                v_flex()
                    .px_4()
                    .py(px(12.))
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("No linked environments")),
                    )
                    .child(note(
                        tr("Link another machine running T3 Code, such as a VPS, so agents here can launch and drive threads there."),
                        cx,
                    ))
                    .into_any_element(),
            ],
            Some(LinkList::Loaded(links)) => links
                .iter()
                .map(|link| self.linked_row(source, link, can_unlink, view, cx))
                .collect(),
        }
    }

    fn linked_row(
        &self,
        source: &SourceInfo,
        link: &PeerLinkSummary,
        can_unlink: bool,
        view: &Entity<Self>,
        cx: &App,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let health = peer_link_health(link, now_ms());
        let status = peer_link_status_text(&health);
        let success: gpui::Hsla = gpui::rgb(0x22c55e).into();
        let warning: gpui::Hsla = if theme.dark {
            gpui::rgb(0xfbbf24).into()
        } else {
            gpui::rgb(0xb45309).into()
        };
        let dot = match &health {
            PeerLinkHealth::Reachable {
                expires_in_days: None,
            } => success,
            PeerLinkHealth::Reachable { .. } => warning,
            PeerLinkHealth::Expired | PeerLinkHealth::Failing { .. } => theme.destructive,
            PeerLinkHealth::Unreachable { .. } => theme.muted_foreground.opacity(0.3),
        };
        let key = format!("{}\u{1f}{}", source.scope_id, link.environment_id);
        let busy = self.forgetting.contains(&key);
        let forget = can_unlink.then(|| {
            let view = view.clone();
            let source = source.scope_id.clone();
            let selector_source = source.clone();
            let environment = link.environment_id.clone();
            let label = link.label.clone();
            xs_button("linked-forget", Variant::DestructiveOutline, !busy, cx)
                .debug_selector({
                    let environment = environment.clone();
                    move || format!("linked-forget-{selector_source}-{environment}")
                })
                .child(if busy {
                    tr("Forgetting…")
                } else {
                    tr("Forget")
                })
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.confirm = Some(Confirm::ForgetLink {
                            source: source.clone(),
                            environment: environment.clone(),
                            label: label.clone(),
                        });
                        cx.notify();
                    })
                })
        });
        h_flex()
            .id(ElementId::Name(
                format!("linked-row-{}-{}", source.scope_id, link.environment_id).into(),
            ))
            .debug_selector({
                let source = source.scope_id.clone();
                let environment = link.environment_id.clone();
                move || format!("linked-row-{source}-{environment}")
            })
            .items_center()
            .gap_3()
            .px_4()
            .py(px(12.))
            .child(div().size(px(8.)).rounded_full().bg(dot).flex_shrink_0())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(link.label.clone()),
                    )
                    .child(note(format!("{} \u{b7} {status}", link.access.label()), cx))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground.opacity(0.8))
                            .truncate()
                            .child(link.urls.join(", ")),
                    ),
            )
            .children(forget)
            .into_any_element()
    }

    pub(super) fn forget_link(
        &mut self,
        source: String,
        environment: String,
        label: String,
        cx: &mut Context<Self>,
    ) {
        let key = format!("{source}\u{1f}{environment}");
        if self.forgetting.contains(&key) {
            return;
        }
        self.forgetting.insert(key.clone());
        self.confirm = None;
        let token = next_token();
        let Some(sender) = self.sender_for(&source, cx) else {
            self.forgetting.remove(&key);
            self.notice(
                "Could not forget the link",
                Some("The environment's connection is unavailable.".to_owned()),
                true,
                cx,
            );
            cx.notify();
            return;
        };
        if sender
            .try_send(Action::Call {
                token,
                call: Call::PeerLinksUnlink,
                payload: serde_json::json!({ "environmentId": environment.clone() }),
            })
            .is_err()
        {
            self.forgetting.remove(&key);
            self.notice(
                "Could not forget the link",
                Some("The environment's connection is unavailable.".to_owned()),
                true,
                cx,
            );
            cx.notify();
            return;
        }
        self.pending.insert(
            token,
            Pending::ForgetLink {
                source,
                environment,
                label,
            },
        );
        cx.notify();
    }

    fn on_forget_reply(
        &mut self,
        source: String,
        environment: String,
        label: String,
        event: LinkCallEvent,
        cx: &mut Context<Self>,
    ) {
        let key = format!("{source}\u{1f}{environment}");
        self.forgetting.remove(&key);
        match event {
            LinkCallEvent::Done(value) => {
                let (removed, ended_there) = remove_result(&value);
                if let Some(LinkList::Loaded(links)) = self.links.get_mut(&source) {
                    links.retain(|link| link.environment_id != environment);
                }
                if removed && ended_there != Some(true) {
                    self.notice(
                        format!("{label} did not answer"),
                        Some(format!(
                            "Revoke \"T3 Code \u{b7} \u{2026}\" in {label}'s Sharing & access to end the session there too."
                        )),
                        false,
                        cx,
                    );
                }
                self.request_link_list(&source, cx);
            }
            LinkCallEvent::Failed { message, .. } => {
                self.notice("Could not forget the link", Some(message), true, cx);
            }
        }
        cx.notify();
    }

    pub(in crate::ui::settings) fn on_link_call(
        &mut self,
        token: u64,
        event: LinkCallEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        match pending {
            Pending::LinkList { source, generation } => {
                if self.link_generation.get(&source) != Some(&generation)
                    || self.source_info(&source, cx).is_none()
                {
                    return;
                }
                let list = match event {
                    LinkCallEvent::Done(value) => {
                        #[derive(serde::Deserialize)]
                        struct Reply {
                            #[serde(default)]
                            links: Vec<PeerLinkSummary>,
                        }
                        match serde_json::from_value::<Reply>(value) {
                            Ok(reply) => LinkList::Loaded(reply.links),
                            Err(_) => LinkList::Failed(
                                "The environment's answer could not be read.".to_owned(),
                            ),
                        }
                    }
                    LinkCallEvent::Failed { message, .. } => LinkList::Failed(message),
                };
                self.links.insert(source, list);
            }
            Pending::ForgetLink {
                source,
                environment,
                label,
            } => self.on_forget_reply(source, environment, label, event, cx),
            Pending::LinkMint => self.on_dialog_mint(event, cx),
            Pending::LinkThrough => self.on_dialog_through(event, cx),
            Pending::LinkCreate => self.on_dialog_link(event, cx),
            Pending::LinkBackMint => self.on_dialog_back_mint(event, cx),
            Pending::LinkBackLink => self.on_dialog_back_link(event, cx),
            Pending::BatchMint { machine } => self.on_batch_mint(machine, event, cx),
            Pending::BatchLink { machine } => self.on_batch_link(machine, event, cx),
            Pending::BatchBackMint { machine } => self.on_batch_back_mint(machine, event, cx),
            Pending::BatchBackLink { machine } => self.on_batch_back_link(machine, event, cx),
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn open_link_dialog(
        &mut self,
        source: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(info) = self.source_info(&source, cx) else {
            return;
        };
        if !info.access_write {
            return;
        }
        crate::environments::refresh_connect_discovery();
        // The source's links decide which machines are already linked; a target's links decide
        // whether it can link back; writable hosts' links are the through routes.
        self.ensure_link_list(&source, cx);
        for machine in self.scope_machines(cx) {
            if machine.scope_id != source && machine.connected && machine.access_write {
                self.ensure_link_list(&machine.scope_id, cx);
            }
        }
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://box.example.ts.net"));
        let pairing_code = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Pairing code")));
        let mut subscriptions = Vec::new();
        for input in [&address, &pairing_code] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        if let Some(dialog) = &mut this.link_dialog {
                            dialog.error = None;
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.submit_link_dialog(cx),
                    _ => {}
                },
            ));
        }
        self.link_dialog = Some(LinkDialog {
            source: info.scope_id,
            source_environment_id: info.environment_id,
            source_label: info.label,
            source_urls: info.urls,
            source_connected: info.connected,
            source_access_write: info.access_write,
            address,
            pairing_code,
            choice: None,
            access: PeerLinkAccess::ApprovalRequired,
            also_link_back: false,
            busy: false,
            error: None,
            mint_failed: HashSet::new(),
            through_failed: HashSet::new(),
            flow: None,
            back: None,
            _subscriptions: subscriptions,
        });
        self.menu = None;
        cx.notify();
    }

    pub(super) fn open_link_batch(
        &mut self,
        source: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(info) = self.source_info(&source, cx) else {
            return;
        };
        if !info.access_write {
            return;
        }
        crate::environments::refresh_connect_discovery();
        self.ensure_link_list(&source, cx);
        for machine in self.scope_machines(cx) {
            if machine.scope_id != source && machine.connected && machine.access_write {
                self.ensure_link_list(&machine.scope_id, cx);
            }
        }
        self.link_batch = Some(BatchDialog {
            source: info.scope_id,
            source_environment_id: info.environment_id,
            source_label: info.label,
            source_urls: info.urls,
            source_access_write: info.access_write,
            access: PeerLinkAccess::ApprovalRequired,
            selected: HashSet::new(),
            outcomes: HashMap::new(),
            linking: HashSet::new(),
            also_link_back: false,
            queue: VecDeque::new(),
            current: HashMap::new(),
            linked_this_run: false,
            error: None,
        });
        self.menu = None;
        cx.notify();
    }

    fn dialog_machines(&self, dialog: &LinkDialog, cx: &App) -> Vec<LinkableMachine> {
        let source = SourceInfo {
            scope_id: dialog.source.clone(),
            environment_id: dialog.source_environment_id.clone(),
            label: dialog.source_label.clone(),
            connected: dialog.source_connected,
            access_write: dialog.source_access_write,
            urls: dialog.source_urls.clone(),
        };
        let mut machines = self.linkable_machines(&source, cx);
        let routes = self.through_routes(&source, cx);
        for route in &routes {
            if machines
                .iter()
                .any(|machine| machine.environment_id == route.environment_id)
            {
                continue;
            }
            machines.push(LinkableMachine {
                environment_id: route.environment_id.clone(),
                scope_id: route.via_scope.clone(),
                label: route.label.clone(),
                machine: MachineKind::Server,
                connected: false,
                connect_only: false,
                mint_ready: false,
                linked: false,
                urls: route.urls.clone(),
                access_write: false,
            });
        }
        let _ = cx;
        machines
    }

    fn dialog_through(
        &self,
        dialog: &LinkDialog,
        target: &LinkableMachine,
        cx: &App,
    ) -> Option<LinkThroughRoute> {
        let can_mint = target.mint_ready
            && !target.urls.is_empty()
            && !dialog.mint_failed.contains(&target.environment_id);
        if can_mint {
            return None;
        }
        let source = SourceInfo {
            scope_id: dialog.source.clone(),
            environment_id: dialog.source_environment_id.clone(),
            label: dialog.source_label.clone(),
            connected: dialog.source_connected,
            access_write: dialog.source_access_write,
            urls: dialog.source_urls.clone(),
        };
        let route = self
            .through_routes(&source, cx)
            .into_iter()
            .find(|route| route.environment_id == target.environment_id)?;
        if dialog.through_failed.contains(&route.environment_id) {
            return None;
        }
        let via = self
            .scope_machines(cx)
            .into_iter()
            .find(|machine| machine.scope_id == route.via_scope)?;
        (via.connected && may_pair_through(&via.permission, dialog.access)).then_some(route)
    }

    fn dialog_back_offer(
        &self,
        dialog: &LinkDialog,
        target: &LinkableMachine,
        cx: &App,
    ) -> LinkBackOffer {
        let target_scope = self
            .scope_machines(cx)
            .into_iter()
            .find(|machine| machine.environment_id == target.environment_id);
        let source = LinkBackSource {
            environment_id: &dialog.source_environment_id,
            connected: dialog.source_connected,
            writable: dialog.source_access_write,
            urls: &dialog.source_urls,
        };
        let target_info = target_scope.map(|machine| {
            let links = self.links.get(&machine.scope_id).and_then(LinkList::links);
            LinkBackTarget {
                connected: machine.connected,
                offers_links: machine.offers_links,
                writable: machine.access_write,
                links,
            }
        });
        link_back_offer(target_info, &source)
    }

    fn batch_back_offer(&self, dialog: &BatchDialog, machine_id: &str, cx: &App) -> LinkBackOffer {
        let target = self
            .scope_machines(cx)
            .into_iter()
            .find(|machine| machine.environment_id == machine_id);
        let source = LinkBackSource {
            environment_id: &dialog.source_environment_id,
            connected: true,
            writable: dialog.source_access_write,
            urls: &dialog.source_urls,
        };
        let target_info = target.map(|machine| {
            let links = self.links.get(&machine.scope_id).and_then(LinkList::links);
            LinkBackTarget {
                connected: machine.connected,
                offers_links: machine.offers_links,
                writable: machine.access_write,
                links,
            }
        });
        link_back_offer(target_info, &source)
    }

    fn submit_link_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.link_dialog.as_ref() else {
            return;
        };
        if dialog.busy {
            return;
        }
        if self
            .writable_host_sender(&dialog.source, &dialog.source_environment_id, cx)
            .is_none()
        {
            return self.dialog_failed(
                "The source environment can no longer create links.".to_owned(),
                cx,
            );
        }
        let machines = self.dialog_machines(dialog, cx);
        let selected = dialog
            .choice
            .clone()
            .or_else(|| machines.is_empty().then(|| ANOTHER_ADDRESS.to_owned()));
        let Some(selected) = selected else {
            return;
        };
        let target = machines
            .iter()
            .find(|machine| machine.environment_id == selected)
            .cloned();
        let through = target
            .as_ref()
            .and_then(|target| self.dialog_through(dialog, target, cx));
        let needs_address = target
            .as_ref()
            .is_none_or(|machine| machine.urls.is_empty());
        let address = dialog.address.read(cx).value().to_string();
        let code = dialog.pairing_code.read(cx).value().to_string();
        let access = dialog.access;
        let can_mint = target.as_ref().is_some_and(|target| {
            target.mint_ready
                && !target.urls.is_empty()
                && !dialog.mint_failed.contains(&target.environment_id)
        });
        let ready = through.is_some()
            || (selected != ANOTHER_ADDRESS || !address.trim().is_empty())
                && (!needs_address || !address.trim().is_empty())
                && (can_mint || !code.trim().is_empty());
        if !ready {
            return;
        }
        let back = dialog.also_link_back
            && target.as_ref().is_some_and(|target| {
                self.dialog_back_offer(dialog, target, cx) == LinkBackOffer::Offered
            });
        let back_plan = if back {
            target.clone().map(|target| BackPlan {
                target_scope: target.scope_id,
                target_id: target.environment_id,
                target_label: target.label,
            })
        } else {
            None
        };
        enum Outbound {
            Through {
                via_scope: String,
                target_id: String,
                target_label: String,
            },
            Mint {
                target_scope: String,
                target_id: String,
                target_label: String,
                urls: Vec<String>,
            },
            Link(LinkCreate),
        }
        let outbound = if let Some(route) = through {
            let Some(target) = target else {
                return self.dialog_failed("The machine is no longer available.".to_owned(), cx);
            };
            Outbound::Through {
                via_scope: route.via_scope,
                target_id: target.environment_id,
                target_label: target.label,
            }
        } else {
            let Some(target) = target else {
                return self.dialog_failed("Choose a machine.".to_owned(), cx);
            };
            let urls = if needs_address {
                vec![link_destination(&address)]
            } else {
                target.urls.clone()
            };
            let Some(url) = urls.first().cloned() else {
                return self.dialog_failed("Enter an address.".to_owned(), cx);
            };
            let alternate_urls = urls.iter().skip(1).cloned().collect::<Vec<_>>();
            if can_mint {
                Outbound::Mint {
                    target_scope: target.scope_id,
                    target_id: target.environment_id,
                    target_label: target.label,
                    urls: urls.clone(),
                }
            } else {
                Outbound::Link(LinkCreate {
                    url,
                    alternate_urls,
                    pairing_code: code.trim().to_owned(),
                    access,
                    // A typed address links alone: only this app's own addresses name a machine.
                    expected_environment_id: (!needs_address)
                        .then(|| target.environment_id.clone()),
                    expected_label: (!needs_address).then(|| target.label.clone()),
                })
            }
        };
        {
            let dialog = self.link_dialog.as_mut().expect("dialog");
            dialog.busy = true;
            dialog.error = None;
            dialog.back = back_plan;
            dialog.flow = Some(match &outbound {
                Outbound::Through {
                    target_id,
                    target_label,
                    ..
                } => DialogFlow::Through {
                    target_id: target_id.clone(),
                    target_label: target_label.clone(),
                },
                Outbound::Mint {
                    target_id,
                    target_label,
                    urls,
                    ..
                } => DialogFlow::Mint {
                    target_id: target_id.clone(),
                    target_label: target_label.clone(),
                    urls: urls.clone(),
                },
                Outbound::Link(create) => DialogFlow::Link {
                    expected_id: create.expected_environment_id.clone(),
                },
            });
        }
        match outbound {
            Outbound::Through {
                via_scope,
                target_id,
                ..
            } => {
                let token = next_token();
                let Some(sender) = self.sender_for(&via_scope, cx) else {
                    return self.dialog_failed(
                        "The environment's connection is unavailable.".to_owned(),
                        cx,
                    );
                };
                if sender
                    .try_send(Action::Call {
                        token,
                        call: Call::PeerLinksPairLink,
                        payload: serde_json::json!({
                            "environmentId": target_id,
                            "access": access.wire(),
                        }),
                    })
                    .is_err()
                {
                    return self.dialog_failed(
                        "The environment's connection is unavailable.".to_owned(),
                        cx,
                    );
                }
                self.pending.insert(token, Pending::LinkThrough);
            }
            Outbound::Mint { target_scope, .. } => {
                let token = next_token();
                let Some(sender) = self.sender_for(&target_scope, cx) else {
                    return self.dialog_failed(
                        "The environment's connection is unavailable.".to_owned(),
                        cx,
                    );
                };
                if sender
                    .try_send(Action::Call {
                        token,
                        call: Call::MintPeerLinkCode,
                        payload: serde_json::json!({ "access": access.wire() }),
                    })
                    .is_err()
                {
                    return self.dialog_failed(
                        "The environment's connection is unavailable.".to_owned(),
                        cx,
                    );
                }
                self.pending.insert(token, Pending::LinkMint);
            }
            Outbound::Link(create) => self.send_dialog_link(create, cx),
        }
        cx.notify();
    }

    fn send_dialog_link(&mut self, create: LinkCreate, cx: &mut Context<Self>) {
        let Some(dialog) = &self.link_dialog else {
            return;
        };
        let token = next_token();
        let Some(sender) =
            self.writable_host_sender(&dialog.source, &dialog.source_environment_id, cx)
        else {
            return self.dialog_failed(
                "The environment's connection is unavailable.".to_owned(),
                cx,
            );
        };
        if sender
            .try_send(Action::Call {
                token,
                call: Call::PeerLinksLink,
                payload: create.to_json(),
            })
            .is_err()
        {
            return self.dialog_failed(
                "The environment's connection is unavailable.".to_owned(),
                cx,
            );
        }
        if let Some(dialog) = &mut self.link_dialog {
            dialog.flow = Some(DialogFlow::Link {
                expected_id: create.expected_environment_id,
            });
        }
        self.pending.insert(token, Pending::LinkCreate);
    }

    fn dialog_failed(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.link_dialog {
            dialog.busy = false;
            dialog.error = Some(message.clone());
            dialog.flow = None;
        }
        self.notice("Could not link the environment", Some(message), true, cx);
        cx.notify();
    }

    fn on_dialog_mint(&mut self, event: LinkCallEvent, cx: &mut Context<Self>) {
        let Some(dialog) = &self.link_dialog else {
            return;
        };
        let Some(DialogFlow::Mint {
            target_id,
            target_label,
            urls,
            ..
        }) = dialog.flow.clone()
        else {
            return;
        };
        if !self.dialog_machines(dialog, cx).iter().any(|target| {
            target.environment_id == target_id && target.mint_ready && target.urls == urls
        }) {
            return self.dialog_failed(
                "The target environment changed. Choose it again.".to_owned(),
                cx,
            );
        }
        let code = match event {
            LinkCallEvent::Done(value) => minted_code(&value),
            LinkCallEvent::Failed { .. } => None,
        };
        let Some(code) = code else {
            if let Some(dialog) = &mut self.link_dialog {
                dialog.mint_failed.insert(target_id);
            }
            return self.dialog_failed(
                "Could not get a pairing code from there. Paste a code from there instead."
                    .to_owned(),
                cx,
            );
        };
        let create = LinkCreate {
            url: urls[0].clone(),
            alternate_urls: urls.iter().skip(1).cloned().collect(),
            pairing_code: code,
            access: dialog.access,
            expected_environment_id: Some(target_id),
            expected_label: Some(target_label),
        };
        self.send_dialog_link(create, cx);
    }

    fn on_dialog_through(&mut self, event: LinkCallEvent, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.link_dialog else {
            return;
        };
        let Some(DialogFlow::Through {
            target_id,
            target_label,
            ..
        }) = dialog.flow.clone()
        else {
            return;
        };
        let result = match event {
            LinkCallEvent::Done(value) => serde_json::from_value::<PairLinkResult>(value).ok(),
            LinkCallEvent::Failed { .. } => None,
        };
        match result {
            Some(PairLinkResult::Credential {
                environment_id,
                label,
                urls: returned_urls,
                credential,
                ..
            }) if environment_id == target_id => {
                let mut urls = Vec::new();
                for url in &returned_urls {
                    push_machine_url(&mut urls, Some(url));
                }
                let Some(url) = urls.first().cloned() else {
                    return self.dialog_failed(
                        "The linked environment gave no address for that machine.".to_owned(),
                        cx,
                    );
                };
                let create = LinkCreate {
                    url,
                    alternate_urls: urls.iter().skip(1).cloned().collect(),
                    pairing_code: credential,
                    access: dialog.access,
                    expected_environment_id: Some(environment_id),
                    expected_label: Some(label),
                };
                self.send_dialog_link(create, cx);
            }
            _ => {
                dialog.through_failed.insert(target_id);
                let target = target_label;
                self.dialog_failed(
                    format!(
                        "Could not get a pairing code from {target}. Enter its address and a pairing code from it instead."
                    ),
                    cx,
                );
            }
        }
    }

    fn on_dialog_link(&mut self, event: LinkCallEvent, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.link_dialog else {
            return;
        };
        match event {
            LinkCallEvent::Done(value) => {
                let Ok(linked) = serde_json::from_value::<crate::settings_links::LinkedPeer>(value)
                else {
                    return self
                        .dialog_failed("The source returned an invalid link.".to_owned(), cx);
                };
                if matches!(&dialog.flow, Some(DialogFlow::Link { expected_id: Some(id) })
                    if id != &linked.environment_id)
                {
                    return self.dialog_failed("Another environment answered.".to_owned(), cx);
                }
                let label = linked.label;
                if let Some(back) = dialog.back.clone() {
                    let target_matches = linked.environment_id == back.target_id;
                    if target_matches {
                        let source_scope = dialog.source.clone();
                        let source_id = dialog.source_environment_id.clone();
                        let access = dialog.access;
                        dialog.flow = Some(DialogFlow::BackMint {
                            target_scope: back.target_scope.clone(),
                            target_id: back.target_id.clone(),
                            target_label: back.target_label.clone(),
                        });
                        let token = next_token();
                        let Some(sender) = self.writable_host_sender(&source_scope, &source_id, cx)
                        else {
                            self.dialog_failed(
                                "The environment's connection is unavailable.".to_owned(),
                                cx,
                            );
                            return;
                        };
                        if sender
                            .try_send(Action::Call {
                                token,
                                call: Call::MintPeerLinkCode,
                                payload: serde_json::json!({ "access": access.wire() }),
                            })
                            .is_err()
                        {
                            self.dialog_failed(
                                "The environment's connection is unavailable.".to_owned(),
                                cx,
                            );
                            return;
                        }
                        self.pending.insert(token, Pending::LinkBackMint);
                        self.request_link_list(&source_scope, cx);
                        return;
                    }
                }
                let source = dialog.source.clone();
                self.notice(format!("Linked {label}"), None, false, cx);
                self.link_dialog = None;
                self.request_link_list(&source, cx);
            }
            LinkCallEvent::Failed { error, .. } => {
                let (_, detail) = link_failure_display(error.as_ref());
                self.dialog_failed(detail, cx);
            }
        }
    }

    fn on_dialog_back_mint(&mut self, event: LinkCallEvent, cx: &mut Context<Self>) {
        let Some(dialog) = &self.link_dialog else {
            return;
        };
        let Some(DialogFlow::BackMint {
            target_scope,
            target_id,
            target_label,
        }) = dialog.flow.clone()
        else {
            return;
        };
        match event {
            LinkCallEvent::Done(value) => match minted_code(&value) {
                Some(code) => {
                    let source = self.source_info(&dialog.source, cx).filter(|source| {
                        source.environment_id == dialog.source_environment_id && source.access_write
                    });
                    let Some(source) = source else {
                        return self.finish_back_link(
                            target_id,
                            target_label,
                            Err("The source environment changed.".to_owned()),
                            cx,
                        );
                    };
                    let Some(url) = source.urls.first().cloned() else {
                        return self.finish_back_link(
                            target_id,
                            target_label,
                            Err("This app has no address for the source.".to_owned()),
                            cx,
                        );
                    };
                    let create = LinkCreate {
                        url,
                        alternate_urls: source.urls.into_iter().skip(1).collect(),
                        pairing_code: code,
                        access: dialog.access,
                        expected_environment_id: Some(dialog.source_environment_id.clone()),
                        expected_label: Some(dialog.source_label.clone()),
                    };
                    if let Some(dialog) = &mut self.link_dialog {
                        dialog.flow = Some(DialogFlow::BackLink {
                            target_id: target_id.clone(),
                            target_label: target_label.clone(),
                        });
                    }
                    let token = next_token();
                    let Some(sender) = self.writable_host_sender(&target_scope, &target_id, cx)
                    else {
                        return self.finish_back_link(
                            target_id,
                            target_label,
                            Err("The environment's connection is unavailable.".to_owned()),
                            cx,
                        );
                    };
                    if sender
                        .try_send(Action::Call {
                            token,
                            call: Call::PeerLinksLink,
                            payload: create.to_json(),
                        })
                        .is_err()
                    {
                        return self.finish_back_link(
                            target_id,
                            target_label,
                            Err("The environment's connection is unavailable.".to_owned()),
                            cx,
                        );
                    }
                    self.pending.insert(token, Pending::LinkBackLink);
                }
                None => self.finish_back_link(
                    target_id,
                    target_label,
                    Err("Could not get a pairing code there.".to_owned()),
                    cx,
                ),
            },
            LinkCallEvent::Failed { .. } => self.finish_back_link(
                target_id,
                target_label,
                Err("Could not get a pairing code there.".to_owned()),
                cx,
            ),
        }
    }

    fn on_dialog_back_link(&mut self, event: LinkCallEvent, cx: &mut Context<Self>) {
        let Some(dialog) = &self.link_dialog else {
            return;
        };
        let Some(DialogFlow::BackLink {
            target_id,
            target_label,
        }) = dialog.flow.clone()
        else {
            return;
        };
        let result = match event {
            LinkCallEvent::Done(_) => Ok(()),
            LinkCallEvent::Failed { error, .. } => {
                let (_, detail) = link_failure_display(error.as_ref());
                Err(detail)
            }
        };
        self.finish_back_link(target_id, target_label, result, cx);
    }

    fn finish_back_link(
        &mut self,
        target_id: String,
        target_label: String,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &self.link_dialog else {
            return;
        };
        let source_label = dialog.source_label.clone();
        let source = dialog.source.clone();
        match result {
            Ok(()) => {
                self.notice(
                    format!("Linked {source_label} and {target_label} both ways"),
                    None,
                    false,
                    cx,
                );
            }
            Err(message) => {
                self.notice(format!("Linked {target_label}"), None, false, cx);
                self.notice(
                    format!("Could not link {target_label} back to {source_label}"),
                    Some(message),
                    true,
                    cx,
                );
            }
        }
        let _ = target_id;
        self.link_dialog = None;
        self.request_link_list(&source, cx);
        cx.notify();
    }

    pub(super) fn link_dialog_view(
        &mut self,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(dialog) = self.link_dialog.as_ref() else {
            return div().into_any_element();
        };
        let machines = self.dialog_machines(dialog, cx);
        let selected = dialog
            .choice
            .clone()
            .or_else(|| machines.is_empty().then(|| ANOTHER_ADDRESS.to_owned()));
        let target = selected
            .as_deref()
            .and_then(|selected| {
                machines
                    .iter()
                    .find(|machine| machine.environment_id == selected)
            })
            .cloned();
        let through = target
            .as_ref()
            .and_then(|target| self.dialog_through(dialog, target, cx));
        let needs_address = target
            .as_ref()
            .is_none_or(|machine| machine.urls.is_empty());
        let address = dialog.address.read(cx).value().to_string();
        let code = dialog.pairing_code.read(cx).value().to_string();
        let can_mint = target.as_ref().is_some_and(|target| {
            target.mint_ready
                && !target.urls.is_empty()
                && !dialog.mint_failed.contains(&target.environment_id)
        });
        let ready = through.is_some()
            || (selected.as_deref() != Some(ANOTHER_ADDRESS) || !address.trim().is_empty())
                && (!needs_address || !address.trim().is_empty())
                && (can_mint || !code.trim().is_empty());
        let title = match (&through, &target) {
            (Some(route), _) => format!("Link {} to {}", dialog.source_label, route.label),
            (None, Some(target)) => {
                format!("Link {} to {}", dialog.source_label, target.label)
            }
            _ => format!("Link {} to another machine", dialog.source_label),
        };
        let mut body = Vec::new();
        if !machines.is_empty() {
            let mut rows = Vec::new();
            for machine in &machines {
                let chosen = selected.as_deref() == Some(machine.environment_id.as_str());
                let id = machine.environment_id.clone();
                let view = view.clone();
                rows.push(
                    h_flex()
                        .id(ElementId::Name(format!("link-machine-{id}").into()))
                        .debug_selector({
                            let id = id.clone();
                            move || format!("link-machine-{id}")
                        })
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py(px(6.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(chosen, |row| row.bg(Tokens::of(cx).accent))
                        .child(
                            Icon::new(machine_icon(machine.machine))
                                .size(px(14.))
                                .text_color(Tokens::of(cx).muted_foreground),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .truncate()
                                .child(machine.label.clone()),
                        )
                        .child(note(
                            if machine.linked {
                                "Linked"
                            } else if machine.connect_only && !machine.connected {
                                "T3 Connect"
                            } else if !machine.connected {
                                "Not connected"
                            } else {
                                ""
                            },
                            cx,
                        ))
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(dialog) = &mut this.link_dialog {
                                    if dialog.choice.as_deref() != Some(id.as_str()) {
                                        dialog.also_link_back = false;
                                    }
                                    dialog.choice = Some(id.clone());
                                    dialog.error = None;
                                }
                                cx.notify();
                            })
                        })
                        .into_any_element(),
                );
            }
            let another = selected.as_deref() == Some(ANOTHER_ADDRESS);
            rows.push(
                h_flex()
                    .id("link-machine-another")
                    .debug_selector(|| "link-machine-another".to_owned())
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(another, |row| row.bg(Tokens::of(cx).accent))
                    .child(div().text_sm().child(tr("Another address…")))
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(dialog) = &mut this.link_dialog {
                                    dialog.choice = Some(ANOTHER_ADDRESS.to_owned());
                                    dialog.also_link_back = false;
                                    dialog.error = None;
                                }
                                cx.notify();
                            })
                        }
                    })
                    .into_any_element(),
            );
            body.push(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("Machine")),
                    )
                    .child(
                        v_flex()
                            .id("link-machine-list")
                            .max_h(px(180.))
                            .overflow_y_scroll()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(Tokens::of(cx).border.opacity(0.6))
                            .p_1()
                            .children(rows),
                    )
                    .into_any_element(),
            );
        }
        if target.as_ref().is_some_and(|target| target.linked) {
            body.push(
                note(
                    tr("Already linked. Linking again renews it with the access you pick."),
                    cx,
                )
                .into_any_element(),
            );
        }
        if let Some(route) = &through {
            body.push(
                note(
                    format!(
                        "{} links to {} at full access, so it gets the pairing code. No code to paste.",
                        route.via_environment_id, route.label
                    ),
                    cx,
                )
                .into_any_element(),
            );
        }
        if needs_address && through.is_none() {
            let address_input = dialog.address.clone();
            body.push(
                v_flex()
                    .gap_1()
                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(tr("Address")))
                    .child(
                        div()
                            .id("link-address-field")
                            .debug_selector(|| "link-address-field".to_owned())
                            .on_click({
                                let address_input = address_input.clone();
                                move |_, window, cx| {
                                    window.focus(
                                        &address_input.read(cx).focus_handle(cx),
                                        cx,
                                    );
                                }
                            })
                            .child(field(&address_input, dialog.busy, window, cx)),
                    )
                    .when(target.is_some(), |column| {
                        column.child(note(
                            "This app has no address for this machine that another machine can reach. Enter its https or Tailscale address.",
                            cx,
                        ))
                    })
                    .into_any_element(),
            );
            if !address.trim().is_empty() {
                body.push(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(tr("Check this address")),
                        )
                        .child(note(
                            tr("This app cannot confirm it is one of your machines. The pairing code you paste is sent there."),
                            cx,
                        ))
                        .child(note(link_destination(&address), cx))
                        .into_any_element(),
                );
            }
        }
        if selected.is_some() && !can_mint && through.is_none() {
            let code_input = dialog.pairing_code.clone();
            body.push(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("Pairing code")),
                    )
                    .child(
                        div()
                            .id("link-pairing-code-field")
                            .debug_selector(|| "link-pairing-code-field".to_owned())
                            .on_click({
                                let code_input = code_input.clone();
                                move |_, window, cx| {
                                    window.focus(&code_input.read(cx).focus_handle(cx), cx);
                                }
                            })
                            .child(field(&code_input, dialog.busy, window, cx)),
                    )
                    .when(target.is_some(), |column| {
                        column.child(note(
                            "Create a link on that machine: Settings \u{2192} Sharing & access \u{2192} Authorized clients \u{2192} Create link, then paste its code here.",
                            cx,
                        ))
                    })
                    .into_any_element(),
            );
        }
        body.push(self.access_picker(dialog.access, dialog.busy, view, cx));
        if let Some(target) = &target {
            match self.dialog_back_offer(dialog, target, cx) {
                LinkBackOffer::Offered => {
                    let view = view.clone();
                    body.push(
                        Checkbox::new("link-also-back")
                            .checked(dialog.also_link_back)
                            .disabled(dialog.busy)
                            .label(format!(
                                "Also link {} back to {}",
                                target.label, dialog.source_label
                            ))
                            .debug_selector(|| "link-also-back".to_owned())
                            .on_click(move |checked, _, cx| {
                                view.update(cx, |this, cx| {
                                    if let Some(dialog) = &mut this.link_dialog {
                                        dialog.also_link_back = *checked;
                                    }
                                    cx.notify();
                                });
                            })
                            .into_any_element(),
                    );
                }
                LinkBackOffer::Blocked(reason) => body.push(
                    note(
                        link_back_block_label(reason, &dialog.source_label, &target.label),
                        cx,
                    )
                    .into_any_element(),
                ),
                LinkBackOffer::Hidden => {}
            }
        }
        if let Some(error) = &dialog.error {
            body.push(problem(error.clone(), cx).into_any_element());
        }
        let cancel = {
            let view = view.clone();
            button("link-cancel", Variant::Outline, !dialog.busy, cx)
                .child(tr("Cancel"))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.link_dialog.as_ref().is_some_and(|dialog| !dialog.busy) {
                            this.link_dialog = None;
                            cx.notify();
                        }
                    })
                })
        };
        let submit = {
            let view = view.clone();
            button("link-submit", Variant::Primary, !dialog.busy && ready, cx)
                .debug_selector(|| "link-submit".to_owned())
                .child(if dialog.busy {
                    tr("Linking…")
                } else {
                    tr("Link")
                })
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.submit_link_dialog(cx)))
        };
        dialog_of(
            "link-environment-dialog",
            448.,
            title,
            "Agents here can then launch, message and wait on threads there. It appears under Authorized clients in that environment's Sharing & access, where it can be revoked.",
            body,
            vec![cancel.into_any_element(), submit.into_any_element()],
            {
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.link_dialog.as_ref().is_some_and(|dialog| !dialog.busy) {
                            this.link_dialog = None;
                            cx.notify();
                        }
                    })
                }
            },
            cx,
        )
    }

    fn access_picker(
        &self,
        current: PeerLinkAccess,
        disabled: bool,
        view: &Entity<Self>,
        cx: &App,
    ) -> AnyElement {
        let mut rows = Vec::new();
        for access in PeerLinkAccess::ALL {
            let chosen = access == current;
            let view = view.clone();
            rows.push(
                h_flex()
                    .id(ElementId::Name(
                        format!("link-access-{}", access.wire()).into(),
                    ))
                    .debug_selector({
                        let wire = access.wire();
                        move || format!("link-access-{wire}")
                    })
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(chosen, |row| row.bg(Tokens::of(cx).accent))
                    .when(disabled, |row| row.opacity(0.64))
                    .child(
                        div()
                            .mt(px(3.))
                            .size(px(8.))
                            .rounded_full()
                            .border_1()
                            .border_color(if chosen {
                                Tokens::of(cx).primary
                            } else {
                                Tokens::of(cx).muted_foreground
                            })
                            .when(chosen, |dot| dot.bg(Tokens::of(cx).primary)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(access.label()))
                            .child(note(access.description(), cx)),
                    )
                    .on_click(move |_, _, cx| {
                        if disabled {
                            return;
                        }
                        view.update(cx, |this, cx| {
                            if let Some(dialog) = &mut this.link_dialog {
                                dialog.access = access;
                            } else if let Some(dialog) = &mut this.link_batch {
                                dialog.access = access;
                            }
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("What agents here may do there")),
            )
            .child(
                v_flex()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(Tokens::of(cx).border.opacity(0.6))
                    .p_1()
                    .children(rows),
            )
            .child(note(
                tr("An agent never gets more access there than its own mode here. Below full access, it can change only threads this link started, not that machine's own threads, projects or settings."),
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn batch_view(
        &mut self,
        view: &Entity<Self>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(dialog) = self.link_batch.as_ref() else {
            return div().into_any_element();
        };
        let source = SourceInfo {
            scope_id: dialog.source.clone(),
            environment_id: dialog.source_environment_id.clone(),
            label: dialog.source_label.clone(),
            connected: true,
            access_write: dialog.source_access_write,
            urls: dialog.source_urls.clone(),
        };
        let machines = self.linkable_machines(&source, cx);
        let links_state = self
            .links
            .get(&dialog.source)
            .map_or(LinkListState::Loading, LinkList::state);
        let candidates = link_batch_candidates(&machines, links_state);
        let selectable = candidates
            .iter()
            .filter(|candidate| {
                candidate.blocked.is_none()
                    && !matches!(
                        dialog.outcomes.get(&candidate.machine.environment_id),
                        Some(LinkBatchOutcome::Linked { .. })
                    )
            })
            .map(|candidate| candidate.machine.environment_id.clone())
            .collect::<Vec<_>>();
        let chosen = selectable
            .iter()
            .filter(|id| dialog.selected.contains(*id))
            .cloned()
            .collect::<Vec<_>>();
        let busy = dialog.busy();
        let (linked_count, failed) = link_batch_summary(&dialog.outcomes);
        let back_failed = dialog
            .outcomes
            .values()
            .filter(|outcome| {
                matches!(
                    outcome,
                    LinkBatchOutcome::Linked {
                        back: Some(LinkAttemptOutcome::Failed { .. })
                    }
                )
            })
            .count();
        let mut body = Vec::new();
        if candidates.is_empty() {
            body.push(
                note(
                    tr("This app knows no other machines. Add them under Environments first."),
                    cx,
                )
                .into_any_element(),
            );
        } else {
            let mut rows = Vec::new();
            for LinkBatchCandidate { machine, blocked } in &candidates {
                let id = machine.environment_id.clone();
                let outcome = dialog.outcomes.get(&id);
                let available =
                    blocked.is_none() && !matches!(outcome, Some(LinkBatchOutcome::Linked { .. }));
                let back = match outcome {
                    Some(LinkBatchOutcome::Linked { back }) => back.as_ref(),
                    _ => None,
                };
                let status = if dialog.linking.contains(&id) {
                    Some(tr("Linking…"))
                } else {
                    match outcome {
                        Some(LinkBatchOutcome::Linked { back }) => Some(match back {
                            Some(LinkAttemptOutcome::Linked) => tr("Linked both ways"),
                            Some(LinkAttemptOutcome::Failed { .. }) => tr("Linked one way"),
                            None => tr("Linked"),
                        }),
                        Some(LinkBatchOutcome::Failed { failure, .. }) => {
                            Some(link_batch_failure_label(*failure).to_owned())
                        }
                        None => blocked.map(|blocked| link_batch_block_label(blocked).to_owned()),
                    }
                };
                let mut details = Vec::new();
                if let Some(LinkBatchOutcome::Failed {
                    detail: Some(detail),
                    ..
                }) = outcome
                {
                    details.push(detail.clone());
                }
                if let Some(LinkAttemptOutcome::Failed { failure, detail }) = back {
                    details.push(format!(
                        "Could not link back: {}",
                        detail
                            .clone()
                            .unwrap_or_else(|| link_batch_failure_label(*failure).to_owned())
                    ));
                }
                let view = view.clone();
                let mut row = h_flex()
                    .id(ElementId::Name(format!("batch-machine-{id}").into()))
                    .debug_selector({
                        let id = id.clone();
                        move || format!("batch-machine-{id}")
                    })
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(8.))
                    .child(
                        Checkbox::new(format!("batch-check-{id}"))
                            .checked(available && dialog.selected.contains(&id))
                            .disabled(busy || !available)
                            .debug_selector({
                                let id = id.clone();
                                move || format!("batch-check-{id}")
                            })
                            .on_click({
                                let view = view.clone();
                                let id = id.clone();
                                move |checked, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if let Some(dialog) = &mut this.link_batch {
                                            if *checked {
                                                dialog.selected.insert(id.clone());
                                            } else {
                                                dialog.selected.remove(&id);
                                            }
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Icon::new(machine_icon(machine.machine))
                            .size(px(14.))
                            .text_color(Tokens::of(cx).muted_foreground),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(machine.label.clone()))
                            .children(details.into_iter().map(|detail| {
                                div()
                                    .text_xs()
                                    .text_color(Tokens::of(cx).destructive)
                                    .child(detail)
                                    .into_any_element()
                            })),
                    );
                if let Some(status) = status {
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(
                                if matches!(outcome, Some(LinkBatchOutcome::Failed { .. }))
                                    || matches!(back, Some(LinkAttemptOutcome::Failed { .. }))
                                {
                                    Tokens::of(cx).destructive
                                } else {
                                    Tokens::of(cx).muted_foreground
                                },
                            )
                            .child(status),
                    );
                }
                rows.push(row.into_any_element());
            }
            let select_all = {
                let view = view.clone();
                let all = selectable.clone();
                let everything = !selectable.is_empty() && chosen.len() == selectable.len();
                button(
                    "batch-select-all",
                    Variant::GhostMuted,
                    !busy && !selectable.is_empty(),
                    cx,
                )
                .debug_selector(|| "batch-select-all".to_owned())
                .child(if everything {
                    tr("Select none")
                } else {
                    tr("Select all")
                })
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(dialog) = &mut this.link_batch {
                            dialog.selected = if everything {
                                HashSet::new()
                            } else {
                                all.iter().cloned().collect()
                            };
                        }
                        cx.notify();
                    });
                })
            };
            body.push(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(tr("Machines")))
                            .child(select_all),
                    )
                    .when(links_state != LinkListState::Loaded, |column| {
                        column.child(match links_state {
                            LinkListState::Loading => note(tr("Checking which machines are already linked…"), cx)
                                .into_any_element(),
                            _ => h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .text_xs()
                                        .text_color(Tokens::of(cx).destructive)
                                        .child(tr("Could not check which machines are already linked, so none can be picked.")),
                                )
                                .child(
                                    button("batch-retry-links", Variant::Outline, true, cx)
                                        .child(tr("Retry"))
                                        .on_click({
                                            let view = view.clone();
                                            let source = dialog.source.clone();
                                            move |_, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.request_link_list(&source, cx);
                                                    cx.notify();
                                                })
                                            }
                                        }),
                                )
                                .into_any_element(),
                        })
                    })
                    .child(
                        v_flex()
                            .id("batch-machine-list")
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(Tokens::of(cx).border.opacity(0.6))
                            .children(rows),
                    )
                    .into_any_element(),
            );
        }
        if !dialog.outcomes.is_empty() && !busy {
            let mut summary = if failed.is_empty() {
                format!(
                    "Linked {linked_count} {}.",
                    if linked_count == 1 {
                        "machine"
                    } else {
                        "machines"
                    }
                )
            } else {
                format!(
                    "Linked {linked_count} of {}. The ones that failed stay selected, so you can try them again.",
                    dialog.outcomes.len()
                )
            };
            if back_failed > 0 {
                summary.push_str(&format!(
                    " {back_failed} {} could not link back.",
                    if back_failed == 1 {
                        "machine"
                    } else {
                        "machines"
                    }
                ));
            }
            body.push(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(summary)
                    .into_any_element(),
            );
        }
        body.push(self.access_picker(dialog.access, busy, view, cx));
        let back_offered = dialog.source_access_write
            && !dialog.source_urls.is_empty()
            && selectable
                .iter()
                .any(|id| self.batch_back_offer(dialog, id, cx) == LinkBackOffer::Offered);
        if back_offered {
            let view = view.clone();
            body.push(
                Checkbox::new("batch-also-back")
                    .checked(dialog.also_link_back)
                    .disabled(busy)
                    .label(format!(
                        "Also link each machine back to {}",
                        dialog.source_label
                    ))
                    .debug_selector(|| "batch-also-back".to_owned())
                    .on_click(move |checked, _, cx| {
                        view.update(cx, |this, cx| {
                            if let Some(dialog) = &mut this.link_batch {
                                dialog.also_link_back = *checked;
                            }
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }
        if let Some(error) = &dialog.error {
            body.push(problem(error.clone(), cx).into_any_element());
        }
        let cancel = {
            let view = view.clone();
            button("batch-cancel", Variant::Outline, !busy, cx)
                .debug_selector(|| "batch-cancel".to_owned())
                .child(if dialog.outcomes.is_empty() {
                    tr("Cancel")
                } else {
                    tr("Done")
                })
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        if this
                            .link_batch
                            .as_ref()
                            .is_some_and(|dialog| !dialog.busy())
                        {
                            this.link_batch = None;
                            cx.notify();
                        }
                    })
                })
        };
        let submit = {
            let view = view.clone();
            let enabled = !busy && !chosen.is_empty();
            button("batch-submit", Variant::Primary, enabled, cx)
                .debug_selector(|| "batch-submit".to_owned())
                .child(if busy {
                    tr("Linking…")
                } else {
                    format!(
                        "Link {} {}",
                        chosen.len(),
                        if chosen.len() == 1 {
                            "machine"
                        } else {
                            "machines"
                        }
                    )
                })
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.submit_batch(cx)))
        };
        let show_submit = busy || dialog.outcomes.is_empty() || !chosen.is_empty();
        let mut footer = vec![cancel.into_any_element()];
        if show_submit {
            footer.push(submit.into_any_element());
        }
        dialog_of(
            "link-several-dialog",
            448.,
            format!("Link several machines from {}", dialog.source_label),
            "Agents here can then launch, message and wait on threads on each machine you pick. Each appears under Authorized clients in that machine's Sharing & access, where it can be revoked.",
            body,
            footer,
            {
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this
                            .link_batch
                            .as_ref()
                            .is_some_and(|dialog| !dialog.busy())
                        {
                            this.link_batch = None;
                            cx.notify();
                        }
                    })
                }
            },
            cx,
        )
    }

    fn submit_batch(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.link_batch.as_ref() else {
            return;
        };
        if dialog.busy() {
            return;
        }
        if self
            .writable_host_sender(&dialog.source, &dialog.source_environment_id, cx)
            .is_none()
        {
            if let Some(dialog) = self.link_batch.as_mut() {
                dialog.error =
                    Some("The source environment can no longer create links.".to_owned());
            }
            cx.notify();
            return;
        }
        let source = SourceInfo {
            scope_id: dialog.source.clone(),
            environment_id: dialog.source_environment_id.clone(),
            label: dialog.source_label.clone(),
            connected: true,
            access_write: dialog.source_access_write,
            urls: dialog.source_urls.clone(),
        };
        let machines = self.linkable_machines(&source, cx);
        let links_state = self
            .links
            .get(&dialog.source)
            .map_or(LinkListState::Loading, LinkList::state);
        let candidates = link_batch_candidates(&machines, links_state);
        let chosen = candidates
            .into_iter()
            .filter(|candidate| {
                candidate.blocked.is_none()
                    && dialog.selected.contains(&candidate.machine.environment_id)
                    && !matches!(
                        dialog.outcomes.get(&candidate.machine.environment_id),
                        Some(LinkBatchOutcome::Linked { .. })
                    )
            })
            .map(|candidate| candidate.machine.environment_id)
            .collect::<Vec<_>>();
        if chosen.is_empty() {
            return;
        }
        if let Some(dialog) = self.link_batch.as_mut() {
            dialog.error = None;
            dialog.linking = chosen.iter().cloned().collect();
            dialog.queue = chosen.into();
            dialog.linked_this_run = false;
        }
        self.start_next_batch(cx);
    }

    fn start_next_batch(&mut self, cx: &mut Context<Self>) {
        let source_available = self.link_batch.as_ref().is_some_and(|dialog| {
            self.writable_host_sender(&dialog.source, &dialog.source_environment_id, cx)
                .is_some()
        });
        if !source_available {
            if let Some(dialog) = self.link_batch.as_mut() {
                let queued = dialog.queue.drain(..).collect::<Vec<_>>();
                for machine_id in queued {
                    dialog.outcomes.insert(
                        machine_id.clone(),
                        LinkBatchOutcome::Failed {
                            failure: LinkBatchFailure::Other,
                            detail: None,
                        },
                    );
                    dialog.linking.remove(&machine_id);
                }
                dialog.error =
                    Some("The source environment can no longer create links.".to_owned());
            }
        } else {
            loop {
                let next = {
                    let Some(dialog) = self.link_batch.as_mut() else {
                        return;
                    };
                    if dialog.current.len() >= LINK_BATCH_CONCURRENCY {
                        break;
                    }
                    dialog.queue.pop_front()
                };
                let Some(machine_id) = next else {
                    break;
                };
                self.start_batch_machine(machine_id, cx);
            }
        }
        let Some(dialog) = self.link_batch.as_mut() else {
            return;
        };
        if !dialog.current.is_empty() || !dialog.queue.is_empty() {
            cx.notify();
            return;
        }
        let (_, failed) = link_batch_summary(&dialog.outcomes);
        dialog.selected = failed.into_iter().collect();
        dialog.linking.clear();
        let source = dialog.source.clone();
        let refresh = dialog.linked_this_run;
        if refresh {
            self.request_link_list(&source, cx);
        }
        cx.notify();
    }

    fn start_batch_machine(&mut self, machine_id: String, cx: &mut Context<Self>) {
        let Some(dialog) = self.link_batch.as_ref() else {
            return;
        };
        let source = SourceInfo {
            scope_id: dialog.source.clone(),
            environment_id: dialog.source_environment_id.clone(),
            label: dialog.source_label.clone(),
            connected: true,
            access_write: dialog.source_access_write,
            urls: dialog.source_urls.clone(),
        };
        let access = dialog.access;
        let Some(machine) = self
            .linkable_machines(&source, cx)
            .into_iter()
            .find(|machine| {
                machine.environment_id == machine_id
                    && machine.connected
                    && machine.access_write
                    && !machine.urls.is_empty()
            })
        else {
            self.record_batch_outcome(machine_id, Err((LinkBatchFailure::Other, None)));
            return;
        };
        if let Some(dialog) = self.link_batch.as_mut() {
            dialog.current.insert(
                machine.environment_id.clone(),
                BatchCurrent {
                    target_scope: machine.scope_id.clone(),
                    phase: BatchPhase::Mint,
                    back: false,
                },
            );
        }
        let token = next_token();
        let Some(sender) = self.sender_for(&machine.scope_id, cx) else {
            self.record_batch_outcome(
                machine.environment_id,
                Err((LinkBatchFailure::NoCode, None)),
            );
            return;
        };
        if sender
            .try_send(Action::Call {
                token,
                call: Call::MintPeerLinkCode,
                payload: serde_json::json!({ "access": access.wire() }),
            })
            .is_err()
        {
            self.record_batch_outcome(
                machine.environment_id,
                Err((LinkBatchFailure::NoCode, None)),
            );
            return;
        }
        self.pending.insert(
            token,
            Pending::BatchMint {
                machine: machine.environment_id,
            },
        );
    }

    fn on_batch_mint(&mut self, machine_id: String, event: LinkCallEvent, cx: &mut Context<Self>) {
        let Some(dialog) = self.link_batch.as_ref() else {
            return;
        };
        if !dialog
            .current
            .get(&machine_id)
            .is_some_and(|current| current.phase == BatchPhase::Mint)
        {
            return;
        }
        let code = match event {
            LinkCallEvent::Done(value) => minted_code(&value),
            LinkCallEvent::Failed { .. } => None,
        };
        let Some(code) = code else {
            return self.finish_batch_machine(
                machine_id,
                Err((LinkBatchFailure::NoCode, None)),
                cx,
            );
        };
        let source = SourceInfo {
            scope_id: dialog.source.clone(),
            environment_id: dialog.source_environment_id.clone(),
            label: dialog.source_label.clone(),
            connected: true,
            access_write: dialog.source_access_write,
            urls: dialog.source_urls.clone(),
        };
        let Some(machine) = self
            .linkable_machines(&source, cx)
            .into_iter()
            .find(|machine| machine.environment_id == machine_id && machine.mint_ready)
        else {
            return self.finish_batch_machine(machine_id, Err((LinkBatchFailure::Other, None)), cx);
        };
        let source_scope = dialog.source.clone();
        let source_id = dialog.source_environment_id.clone();
        let access = dialog.access;
        let Some(url) = machine.urls.first() else {
            return self.finish_batch_machine(machine_id, Err((LinkBatchFailure::Other, None)), cx);
        };
        let create = LinkCreate {
            url: url.clone(),
            alternate_urls: machine.urls.iter().skip(1).cloned().collect(),
            pairing_code: code,
            access,
            expected_environment_id: Some(machine.environment_id.clone()),
            expected_label: Some(machine.label.clone()),
        };
        if let Some(dialog) = self.link_batch.as_mut()
            && let Some(current) = dialog.current.get_mut(&machine_id)
        {
            current.phase = BatchPhase::Link;
        }
        let token = next_token();
        let Some(sender) = self.writable_host_sender(&source_scope, &source_id, cx) else {
            return self.finish_batch_machine(machine_id, Err((LinkBatchFailure::Other, None)), cx);
        };
        if sender
            .try_send(Action::Call {
                token,
                call: Call::PeerLinksLink,
                payload: create.to_json(),
            })
            .is_err()
        {
            return self.finish_batch_machine(machine_id, Err((LinkBatchFailure::Other, None)), cx);
        }
        self.pending.insert(
            token,
            Pending::BatchLink {
                machine: machine_id,
            },
        );
        cx.notify();
    }

    fn on_batch_link(&mut self, machine_id: String, event: LinkCallEvent, cx: &mut Context<Self>) {
        let Some(dialog) = self.link_batch.as_ref() else {
            return;
        };
        if !dialog
            .current
            .get(&machine_id)
            .is_some_and(|current| current.phase == BatchPhase::Link)
        {
            return;
        }
        match event {
            LinkCallEvent::Done(value) => {
                if value
                    .get("environmentId")
                    .and_then(serde_json::Value::as_str)
                    != Some(machine_id.as_str())
                {
                    return self.finish_batch_machine(
                        machine_id,
                        Err((LinkBatchFailure::WrongEnvironment, None)),
                        cx,
                    );
                }
                let back = dialog.also_link_back
                    && self.batch_back_offer(dialog, &machine_id, cx) == LinkBackOffer::Offered;
                let source_scope = dialog.source.clone();
                let source_id = dialog.source_environment_id.clone();
                let access = dialog.access;
                if let Some(dialog) = self.link_batch.as_mut()
                    && let Some(current) = dialog.current.get_mut(&machine_id)
                {
                    current.back = back;
                }
                if !back {
                    return self.finish_batch_machine(
                        machine_id,
                        Ok(LinkBatchOutcome::Linked { back: None }),
                        cx,
                    );
                }
                let token = next_token();
                let Some(sender) = self.writable_host_sender(&source_scope, &source_id, cx) else {
                    return self.finish_batch_machine(
                        machine_id,
                        Ok(LinkBatchOutcome::Linked {
                            back: Some(LinkAttemptOutcome::Failed {
                                failure: LinkBatchFailure::NoCode,
                                detail: None,
                            }),
                        }),
                        cx,
                    );
                };
                if sender
                    .try_send(Action::Call {
                        token,
                        call: Call::MintPeerLinkCode,
                        payload: serde_json::json!({ "access": access.wire() }),
                    })
                    .is_err()
                {
                    return self.finish_batch_machine(
                        machine_id,
                        Ok(LinkBatchOutcome::Linked {
                            back: Some(LinkAttemptOutcome::Failed {
                                failure: LinkBatchFailure::NoCode,
                                detail: None,
                            }),
                        }),
                        cx,
                    );
                }
                if let Some(dialog) = self.link_batch.as_mut()
                    && let Some(current) = dialog.current.get_mut(&machine_id)
                {
                    current.phase = BatchPhase::BackMint;
                }
                self.pending.insert(
                    token,
                    Pending::BatchBackMint {
                        machine: machine_id,
                    },
                );
            }
            LinkCallEvent::Failed { error, .. } => {
                let (failure, detail) = link_failure_display(error.as_ref());
                self.finish_batch_machine(machine_id, Err((failure, Some(detail))), cx);
            }
        }
        cx.notify();
    }

    fn on_batch_back_mint(
        &mut self,
        machine_id: String,
        event: LinkCallEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.link_batch.as_ref() else {
            return;
        };
        if !dialog
            .current
            .get(&machine_id)
            .is_some_and(|current| current.phase == BatchPhase::BackMint)
        {
            return;
        }
        let code = match event {
            LinkCallEvent::Done(value) => minted_code(&value),
            LinkCallEvent::Failed { .. } => None,
        };
        let Some(code) = code else {
            return self.finish_batch_machine(
                machine_id,
                Ok(LinkBatchOutcome::Linked {
                    back: Some(LinkAttemptOutcome::Failed {
                        failure: LinkBatchFailure::NoCode,
                        detail: None,
                    }),
                }),
                cx,
            );
        };
        let source = self.source_info(&dialog.source, cx).filter(|source| {
            source.environment_id == dialog.source_environment_id && source.access_write
        });
        let Some((url, alternate_urls)) = source.and_then(|source| {
            let mut urls = source.urls.into_iter();
            urls.next().map(|url| (url, urls.collect()))
        }) else {
            return self.finish_batch_machine(
                machine_id,
                Ok(LinkBatchOutcome::Linked {
                    back: Some(LinkAttemptOutcome::Failed {
                        failure: LinkBatchFailure::Other,
                        detail: Some("The source no longer has a usable address.".to_owned()),
                    }),
                }),
                cx,
            );
        };
        let create = LinkCreate {
            url,
            alternate_urls,
            pairing_code: code,
            access: dialog.access,
            expected_environment_id: Some(dialog.source_environment_id.clone()),
            expected_label: Some(dialog.source_label.clone()),
        };
        let target_scope = dialog
            .current
            .get(&machine_id)
            .map(|current| current.target_scope.clone())
            .unwrap_or_default();
        let token = next_token();
        let Some(sender) = self.writable_host_sender(&target_scope, &machine_id, cx) else {
            return self.finish_batch_machine(
                machine_id,
                Ok(LinkBatchOutcome::Linked {
                    back: Some(LinkAttemptOutcome::Failed {
                        failure: LinkBatchFailure::Other,
                        detail: None,
                    }),
                }),
                cx,
            );
        };
        if sender
            .try_send(Action::Call {
                token,
                call: Call::PeerLinksLink,
                payload: create.to_json(),
            })
            .is_err()
        {
            return self.finish_batch_machine(
                machine_id,
                Ok(LinkBatchOutcome::Linked {
                    back: Some(LinkAttemptOutcome::Failed {
                        failure: LinkBatchFailure::Other,
                        detail: None,
                    }),
                }),
                cx,
            );
        }
        if let Some(dialog) = self.link_batch.as_mut()
            && let Some(current) = dialog.current.get_mut(&machine_id)
        {
            current.phase = BatchPhase::BackLink;
        }
        self.pending.insert(
            token,
            Pending::BatchBackLink {
                machine: machine_id,
            },
        );
        cx.notify();
    }

    fn on_batch_back_link(
        &mut self,
        machine_id: String,
        event: LinkCallEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.link_batch.as_ref() else {
            return;
        };
        if !dialog
            .current
            .get(&machine_id)
            .is_some_and(|current| current.phase == BatchPhase::BackLink)
        {
            return;
        }
        let back = match event {
            LinkCallEvent::Done(_) => LinkAttemptOutcome::Linked,
            LinkCallEvent::Failed { error, .. } => {
                let (failure, detail) = link_failure_display(error.as_ref());
                LinkAttemptOutcome::Failed {
                    failure,
                    detail: Some(detail),
                }
            }
        };
        self.finish_batch_machine(
            machine_id,
            Ok(LinkBatchOutcome::Linked { back: Some(back) }),
            cx,
        );
    }

    fn finish_batch_machine(
        &mut self,
        machine_id: String,
        result: Result<LinkBatchOutcome, (LinkBatchFailure, Option<String>)>,
        cx: &mut Context<Self>,
    ) {
        self.record_batch_outcome(machine_id, result);
        self.start_next_batch(cx);
        cx.notify();
    }

    fn record_batch_outcome(
        &mut self,
        machine_id: String,
        result: Result<LinkBatchOutcome, (LinkBatchFailure, Option<String>)>,
    ) {
        let Some(dialog) = self.link_batch.as_mut() else {
            return;
        };
        let outcome = match result {
            Ok(outcome) => outcome,
            Err((failure, detail)) => LinkBatchOutcome::Failed { failure, detail },
        };
        if matches!(outcome, LinkBatchOutcome::Linked { .. }) {
            dialog.linked_this_run = true;
        }
        dialog.outcomes.insert(machine_id.clone(), outcome);
        dialog.linking.remove(&machine_id);
        dialog.current.remove(&machine_id);
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::{Action, Call};
    use crate::permissions::{PermissionState, SessionGrants};
    use crate::settings_labs::{Environment, ScopeData};
    use crate::ui::settings::scope_pickers::ScopeBar;
    use crate::ui::settings::test_support::{click, draw, environment, expect_call};
    use gpui::VisualTestContext;
    use serde_json::json;

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn permissions(write: bool) -> PermissionState {
        let mut scopes = vec!["access:read".to_owned()];
        if write {
            scopes.push("access:write".to_owned());
        }
        PermissionState::Known(SessionGrants::from_permissions(scopes))
    }

    fn remote(id: &str, label: &str, url: &str) -> EnvState {
        let mut env = EnvState::new(id.to_owned(), label.to_owned());
        env.url = url.to_owned();
        env.saved = true;
        env.phase = Phase::Connected;
        env.via = Some(crate::connection_diagnosis::Via::Direct);
        env.machine = MachineKind::Server;
        env.permission = permissions(true);
        env.offers_peer_links = true;
        env
    }

    fn link_json(id: &str, label: &str) -> serde_json::Value {
        json!({
            "environmentId": id,
            "label": label,
            "urls": [format!("https://{id}.example")],
            "access": "auto",
            "linkedAt": "2026-12-01T00:00:00.000Z",
            "expiresAt": "2099-01-01T00:00:00.000Z",
            "lastReachedAt": null,
            "lastError": null,
            "status": "reachable",
        })
    }

    struct Harness {
        panel: Entity<ConnectionsPanel>,
    }

    impl Render for Harness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div().child(self.panel.clone()).children(overlay)
        }
    }

    fn open(
        cx: &mut gpui::TestAppContext,
        scope_environments: Vec<Environment>,
        envs: Vec<EnvState>,
    ) -> (
        Entity<ConnectionsPanel>,
        async_channel::Receiver<Action>,
        VisualTestContext,
    ) {
        for env in envs {
            environment_state::put(env);
        }
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: scope_environments,
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            let sandboxes = cx.new(|cx| SandboxesPanel::new(actions.clone(), scope, cx));
            let panel = cx.new(|cx| {
                let mut panel = ConnectionsPanel::new(sandboxes, cx);
                panel.set_primary_environment_id("primary-real".to_owned(), cx);
                panel.set_primary_link_host(true, cx);
                panel
            });
            Harness { panel }
        });
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        draw(&mut cx);
        (panel, calls, cx)
    }

    fn reply(
        panel: &Entity<ConnectionsPanel>,
        cx: &mut VisualTestContext,
        token: u64,
        event: LinkCallEvent,
    ) {
        panel.update(cx, |panel, cx| panel.on_link_call(token, event, cx));
        draw(cx);
    }

    fn scope(id: &str, label: &str, write: bool) -> Environment {
        environment(id, label, permissions(write))
    }

    fn cleanup(ids: &[&str]) {
        for id in ids {
            crate::environments::set_sender_for_test(id, None);
            environment_state::remove(id);
        }
    }

    #[gpui::test]
    fn linked_rows_show_health_and_forget_over_the_scoped_rpc(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        let (panel, calls, ref mut cx) = open(
            cx,
            vec![
                scope("primary", "This app", true),
                scope("list-env", "Env A", true),
            ],
            vec![remote("list-env", "Env A", "https://list-env.example")],
        );
        let (list_token, payload) = expect_call(&calls, Call::PeerLinksList);
        assert_eq!(payload, json!({}));
        reply(
            &panel,
            cx,
            list_token,
            LinkCallEvent::Done(json!({"links": [link_json("linked-1", "Linked One")]})),
        );
        assert!(cx.debug_bounds("linked-row-primary-linked-1").is_some());
        assert!(cx.debug_bounds("linked-forget-primary-linked-1").is_some());

        click(cx, "linked-forget-primary-linked-1");
        click(cx, "forget-linked-environment-confirm");
        let (token, payload) = expect_call(&calls, Call::PeerLinksUnlink);
        assert_eq!(payload, json!({"environmentId": "linked-1"}));
        reply(
            &panel,
            cx,
            token,
            LinkCallEvent::Done(json!({"removed": true, "endedThere": true})),
        );
        assert!(cx.debug_bounds("linked-row-primary-linked-1").is_none());
        cleanup(&["list-env"]);
    }

    #[gpui::test]
    fn read_only_scope_hides_link_and_forget(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        let (panel, calls, ref mut cx) =
            open(cx, vec![scope("primary", "This app", false)], Vec::new());
        let (list_token, _) = expect_call(&calls, Call::PeerLinksList);
        reply(
            &panel,
            cx,
            list_token,
            LinkCallEvent::Done(json!({"links": [link_json("linked-1", "Linked One")]})),
        );
        assert!(cx.debug_bounds("linked-row-primary-linked-1").is_some());
        assert!(cx.debug_bounds("linked-forget-primary-linked-1").is_none());
        assert!(cx.debug_bounds("link-environment-primary").is_none());
        panel.update(cx, |panel, cx| {
            panel.set_primary_link_host(false, cx);
            panel.refresh_link_lists(cx);
        });
        draw(cx);
        assert!(cx.debug_bounds("linked-row-primary-linked-1").is_none());
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn stale_link_list_replies_cannot_replace_a_newer_request(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        let (panel, calls, ref mut cx) = open(
            cx,
            vec![
                scope("primary", "This app", true),
                scope("stale-env", "Env A", true),
            ],
            vec![remote("stale-env", "Env A", "https://stale-env.example")],
        );
        let (first, _) = expect_call(&calls, Call::PeerLinksList);
        panel.update(cx, |panel, cx| panel.request_link_list("primary", cx));
        let (second, _) = expect_call(&calls, Call::PeerLinksList);

        reply(
            &panel,
            cx,
            first,
            LinkCallEvent::Done(json!({"links": [link_json("old-link", "Old link")]})),
        );
        assert!(cx.debug_bounds("linked-row-primary-old-link").is_none());

        reply(
            &panel,
            cx,
            second,
            LinkCallEvent::Done(json!({"links": [link_json("new-link", "New link")]})),
        );
        assert!(cx.debug_bounds("linked-row-primary-old-link").is_none());
        assert!(cx.debug_bounds("linked-row-primary-new-link").is_some());
        cleanup(&["stale-env"]);
    }

    #[gpui::test]
    fn link_dialog_mints_then_links_and_only_closes_on_the_rpc(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        let (remote_actions, remote_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("dialog-env", Some(remote_actions));
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            vec![
                scope("primary", "This app", true),
                scope("dialog-env", "Env A", true),
            ],
            vec![remote("dialog-env", "Env A", "https://dialog-env.example")],
        );
        let (list_token, _) = expect_call(&primary_calls, Call::PeerLinksList);
        reply(
            &panel,
            cx,
            list_token,
            LinkCallEvent::Done(json!({"links": []})),
        );
        click(cx, "link-environment-primary");
        let (target_list, _) = expect_call(&remote_calls, Call::PeerLinksList);
        reply(
            &panel,
            cx,
            target_list,
            LinkCallEvent::Done(json!({"links": []})),
        );
        click(cx, "link-machine-dialog-env");
        click(cx, "link-submit");
        let (mint_token, payload) = expect_call(&remote_calls, Call::MintPeerLinkCode);
        assert_eq!(payload, json!({"access": "approval-required"}));
        reply(
            &panel,
            cx,
            mint_token,
            LinkCallEvent::Done(json!({
                "id": "pairing",
                "credential": "SYNTHETIC-CODE",
                "expiresAt": "2099-01-01T00:00:00.000Z"
            })),
        );
        let (link_token, payload) = expect_call(&primary_calls, Call::PeerLinksLink);
        assert_eq!(payload["pairingCode"], "SYNTHETIC-CODE");
        assert_eq!(payload["access"], "approval-required");
        assert_eq!(payload["expectedEnvironmentId"], "dialog-env");
        assert!(cx.debug_bounds("link-environment-dialog").is_some());
        reply(
            &panel,
            cx,
            link_token,
            LinkCallEvent::Done(json!({
                "environmentId": "dialog-env",
                "label": "Env A",
                "urls": ["https://dialog-env.example"],
                "access": "approval-required",
                "linkedAt": "2026-12-14T00:00:00.000Z",
                "expiresAt": "2099-01-01T00:00:00.000Z",
                "lastReachedAt": null,
                "lastError": null,
            })),
        );
        assert!(cx.debug_bounds("link-environment-dialog").is_none());
        let _ = expect_call(&primary_calls, Call::PeerLinksList);
        cleanup(&["dialog-env"]);
    }

    #[gpui::test]
    fn batch_links_each_machine_and_keeps_only_failures_selected(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        let (a_actions, a_calls) = async_channel::unbounded();
        let (b_actions, b_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("batch-env-a", Some(a_actions));
        crate::environments::set_sender_for_test("batch-env-b", Some(b_actions));
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            vec![
                scope("primary", "This app", true),
                scope("batch-env-a", "Env A", true),
                scope("batch-env-b", "Env B", true),
            ],
            vec![
                remote("batch-env-a", "Env A", "https://batch-env-a.example"),
                remote("batch-env-b", "Env B", "https://batch-env-b.example"),
            ],
        );
        let (list_token, _) = expect_call(&primary_calls, Call::PeerLinksList);
        reply(
            &panel,
            cx,
            list_token,
            LinkCallEvent::Done(json!({"links": []})),
        );
        click(cx, "link-several-primary");
        let (a_list, _) = expect_call(&a_calls, Call::PeerLinksList);
        reply(
            &panel,
            cx,
            a_list,
            LinkCallEvent::Done(json!({"links": []})),
        );
        let (b_list, _) = expect_call(&b_calls, Call::PeerLinksList);
        reply(
            &panel,
            cx,
            b_list,
            LinkCallEvent::Done(json!({"links": []})),
        );
        click(cx, "batch-check-batch-env-a");
        click(cx, "batch-check-batch-env-b");
        click(cx, "batch-submit");

        let (a_mint, _) = expect_call(&a_calls, Call::MintPeerLinkCode);
        reply(
            &panel,
            cx,
            a_mint,
            LinkCallEvent::Done(json!({
                "id": "a",
                "credential": "CODE-A",
                "expiresAt": "2099-01-01T00:00:00.000Z"
            })),
        );
        let (a_link, payload) = expect_call(&primary_calls, Call::PeerLinksLink);
        assert_eq!(payload["pairingCode"], "CODE-A");
        reply(
            &panel,
            cx,
            a_link,
            LinkCallEvent::Done(json!({
                "environmentId": "batch-env-a",
                "label": "Env A",
                "urls": ["https://batch-env-a.example"],
                "access": "approval-required",
                "linkedAt": "2026-12-14T00:00:00.000Z",
                "expiresAt": "2099-01-01T00:00:00.000Z",
                "lastReachedAt": null,
                "lastError": null,
            })),
        );

        let (b_mint, _) = expect_call(&b_calls, Call::MintPeerLinkCode);
        reply(
            &panel,
            cx,
            b_mint,
            LinkCallEvent::Done(json!({
                "id": "b",
                "credential": "CODE-B",
                "expiresAt": "2099-01-01T00:00:00.000Z"
            })),
        );
        let (b_link, _) = expect_call(&primary_calls, Call::PeerLinksLink);
        reply(
            &panel,
            cx,
            b_link,
            LinkCallEvent::Failed {
                message: "code refused".to_owned(),
                error: Some(json!({
                    "_tag": "PeerLinkError",
                    "reason": "pairing_rejected",
                    "message": "The pairing code was refused."
                })),
            },
        );

        let (a_outcome, b_outcome, selected, busy) = panel.update(cx, |panel, _| {
            let batch = panel.link_batch.as_ref().expect("batch");
            (
                batch.outcomes.get("batch-env-a").cloned(),
                batch.outcomes.get("batch-env-b").cloned(),
                batch.selected.clone(),
                batch.busy(),
            )
        });
        assert!(matches!(a_outcome, Some(LinkBatchOutcome::Linked { .. })));
        assert!(matches!(
            b_outcome,
            Some(LinkBatchOutcome::Failed {
                failure: LinkBatchFailure::CodeRefused,
                ..
            })
        ));
        assert_eq!(selected, HashSet::from(["batch-env-b".to_owned()]));
        assert!(!busy);
        let _ = expect_call(&primary_calls, Call::PeerLinksList);
        cleanup(&["batch-env-a", "batch-env-b"]);
    }

    #[gpui::test]
    fn pairing_through_drops_a_credential_for_another_environment(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        let (via_sender, via_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("through-owner", Some(via_sender));
        let grants = PermissionState::Known(SessionGrants::from_permissions(
            [
                "access:read",
                "access:write",
                "orchestration:read",
                "orchestration:operate",
            ]
            .map(str::to_owned)
            .to_vec(),
        ));
        let via_scope = environment("through-owner", "Via", grants.clone());
        let mut via = remote("through-owner", "Via", "https://via.example");
        via.permission = grants;
        let (panel, primary, ref mut cx) = open(
            cx,
            vec![scope("primary", "This app", true), via_scope],
            vec![via],
        );
        let (list, _) = expect_call(&primary, Call::PeerLinksList);
        reply(&panel, cx, list, LinkCallEvent::Done(json!({"links": []})));
        click(cx, "link-environment-primary");
        let (list, _) = expect_call(&via_calls, Call::PeerLinksList);
        let mut through = link_json("through-target", "Selected machine");
        through["access"] = json!("full-access");
        reply(
            &panel,
            cx,
            list,
            LinkCallEvent::Done(json!({"links": [through]})),
        );
        click(cx, "link-machine-through-target");
        click(cx, "link-submit");
        let (mint, payload) = expect_call(&via_calls, Call::PeerLinksPairLink);
        assert_eq!(payload["environmentId"], "through-target");
        reply(
            &panel,
            cx,
            mint,
            LinkCallEvent::Done(json!({
                "type": "credential",
                "environmentId": "other-environment",
                "label": "Other",
                "urls": ["https://other.example"],
                "credential": "SYNTHETIC-CODE",
                "expiresAt": "2099-01-01T00:00:00.000Z"
            })),
        );
        assert!(primary.try_recv().is_err());
        assert!(
            panel.update(cx, |panel, _| panel.link_dialog.as_ref().is_some_and(
                |dialog| { !dialog.busy && dialog.through_failed.contains("through-target") }
            ))
        );
        cleanup(&["through-owner"]);
    }

    #[gpui::test]
    fn link_candidates_merge_connect_only_and_advertised_endpoints(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        use crate::relay::{ManagedEndpoint, RelayEnvironment};

        crate::environments::set_connect_environment_for_test(RelayEnvironment {
            environment_id: "connect-only-env".to_owned(),
            label: "Connect Only".to_owned(),
            endpoint: ManagedEndpoint {
                http_base_url: "https://connect-only.example".to_owned(),
                ws_base_url: "wss://connect-only.example".to_owned(),
                provider_kind: Some("cloudflare_tunnel".to_owned()),
            },
        });
        crate::environments::set_connect_environment_for_test(RelayEnvironment {
            environment_id: "direct-env".to_owned(),
            label: "Direct".to_owned(),
            endpoint: ManagedEndpoint {
                http_base_url: "https://connect.example".to_owned(),
                ws_base_url: "wss://connect.example".to_owned(),
                provider_kind: Some("cloudflare_tunnel".to_owned()),
            },
        });
        let mut direct = remote("direct-env", "Direct", "https://saved.example");
        direct.direct_url = Some("https://saved.example".to_owned());
        direct.direct_endpoints = vec![
            "https://lan.example/path".to_owned(),
            "https://lan.example:443".to_owned(),
            "http://[::ffff:127.0.0.1]:3773".to_owned(),
        ];
        direct.relay_url = Some("https://stale-relay.example".to_owned());
        let (panel, _calls, ref mut cx) = open(
            cx,
            vec![
                scope("primary", "This app", true),
                scope("direct-env", "Direct", true),
            ],
            vec![direct],
        );
        let machines = panel.update(cx, |panel, cx| {
            let source = panel.source_info("primary", cx).expect("source");
            panel.linkable_machines(&source, cx)
        });
        let direct = machines
            .iter()
            .find(|machine| machine.environment_id == "direct-env")
            .expect("direct candidate");
        assert_eq!(
            direct.urls,
            [
                "https://lan.example".to_owned(),
                "https://saved.example".to_owned(),
                "https://connect.example".to_owned(),
            ]
        );
        assert!(direct.mint_ready);

        let connect = machines
            .iter()
            .find(|machine| machine.environment_id == "connect-only-env")
            .expect("Connect-only candidate");
        assert!(connect.connect_only);
        assert!(!connect.connected);
        assert!(!connect.mint_ready);
        assert_eq!(connect.urls, ["https://connect-only.example".to_owned()]);

        click(cx, "link-environment-primary");
        assert!(cx.debug_bounds("link-machine-connect-only-env").is_some());

        crate::environments::remove_connect_environment_for_test("connect-only-env");
        crate::environments::remove_connect_environment_for_test("direct-env");
        let machines = panel.update(cx, |panel, cx| {
            let source = panel.source_info("primary", cx).expect("source");
            panel.linkable_machines(&source, cx)
        });
        let direct = machines
            .iter()
            .find(|machine| machine.environment_id == "direct-env")
            .expect("direct candidate");
        assert_eq!(
            direct.urls,
            ["https://lan.example", "https://saved.example"]
        );
        assert!(
            machines
                .iter()
                .all(|machine| machine.environment_id != "connect-only-env")
        );
        cleanup(&["direct-env"]);
    }

    #[gpui::test]
    fn batch_runs_four_machine_flows_at_once_and_refills_slots(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        let ids = ["conc-a", "conc-b", "conc-c", "conc-d", "conc-e", "conc-f"];
        let mut scopes = vec![scope("primary", "This app", true)];
        let mut envs = Vec::new();
        let mut channels = Vec::new();
        for id in ids {
            let (sender, calls) = async_channel::unbounded();
            crate::environments::set_sender_for_test(id, Some(sender));
            scopes.push(scope(id, id, true));
            envs.push(remote(id, id, &format!("https://{id}.example")));
            channels.push((id, calls));
        }
        let (panel, primary_calls, ref mut cx) = open(cx, scopes, envs);
        let (list, _) = expect_call(&primary_calls, Call::PeerLinksList);
        reply(&panel, cx, list, LinkCallEvent::Done(json!({"links": []})));
        click(cx, "link-several-primary");
        for (_, calls) in &channels {
            let (list, _) = expect_call(calls, Call::PeerLinksList);
            reply(&panel, cx, list, LinkCallEvent::Done(json!({"links": []})));
        }
        click(cx, "batch-select-all");
        click(cx, "batch-submit");

        let mut minted = Vec::new();
        for (id, calls) in channels.iter().take(LINK_BATCH_CONCURRENCY) {
            let (token, payload) = expect_call(calls, Call::MintPeerLinkCode);
            assert_eq!(payload, json!({"access": "approval-required"}));
            minted.push((*id, token));
        }
        for (_, calls) in channels.iter().skip(LINK_BATCH_CONCURRENCY) {
            assert!(calls.try_recv().is_err(), "a fifth flow started early");
        }

        let (first_id, first_token) = minted[0];
        reply(
            &panel,
            cx,
            first_token,
            LinkCallEvent::Done(json!({
                "id": "pairing-a",
                "credential": "CODE-A",
                "expiresAt": "2099-01-01T00:00:00.000Z"
            })),
        );
        let (link_token, payload) = expect_call(&primary_calls, Call::PeerLinksLink);
        assert_eq!(payload["expectedEnvironmentId"], first_id);
        assert_eq!(payload["pairingCode"], "CODE-A");
        reply(
            &panel,
            cx,
            link_token,
            LinkCallEvent::Done(json!({
                "environmentId": first_id,
                "label": first_id,
            })),
        );

        let (_, fifth) = expect_call(&channels[4].1, Call::MintPeerLinkCode);
        assert_eq!(fifth, json!({"access": "approval-required"}));
        assert!(
            channels[5].1.try_recv().is_err(),
            "the sixth flow started early"
        );
        cleanup(&ids);
    }

    #[gpui::test]
    fn batch_partial_link_back_keeps_forward_and_retries_only_failed(
        cx: &mut gpui::TestAppContext,
    ) {
        let _serial = serial();
        let (a_actions, a_calls) = async_channel::unbounded();
        let (b_actions, b_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("back-a", Some(a_actions));
        crate::environments::set_sender_for_test("back-b", Some(b_actions));
        let mut primary = scope("primary", "This app", true);
        primary.display_url = "https://primary.example".to_owned();
        let (panel, primary_calls, ref mut cx) = open(
            cx,
            vec![
                primary,
                scope("back-a", "Env A", true),
                scope("back-b", "Env B", true),
            ],
            vec![
                remote("back-a", "Env A", "https://back-a.example"),
                remote("back-b", "Env B", "https://back-b.example"),
            ],
        );
        let (list, _) = expect_call(&primary_calls, Call::PeerLinksList);
        reply(&panel, cx, list, LinkCallEvent::Done(json!({"links": []})));
        click(cx, "link-several-primary");
        for calls in [&a_calls, &b_calls] {
            let (list, _) = expect_call(calls, Call::PeerLinksList);
            reply(&panel, cx, list, LinkCallEvent::Done(json!({"links": []})));
        }
        click(cx, "batch-also-back");
        click(cx, "batch-select-all");
        click(cx, "batch-submit");

        let (a_mint, _) = expect_call(&a_calls, Call::MintPeerLinkCode);
        let (b_mint, _) = expect_call(&b_calls, Call::MintPeerLinkCode);
        for (token, code) in [(a_mint, "CODE-A"), (b_mint, "CODE-B")] {
            reply(
                &panel,
                cx,
                token,
                LinkCallEvent::Done(json!({
                    "id": code,
                    "credential": code,
                    "expiresAt": "2099-01-01T00:00:00.000Z"
                })),
            );
        }
        for _ in 0..2 {
            let (token, payload) = expect_call(&primary_calls, Call::PeerLinksLink);
            let target = payload["expectedEnvironmentId"]
                .as_str()
                .unwrap()
                .to_owned();
            reply(
                &panel,
                cx,
                token,
                LinkCallEvent::Done(json!({
                    "environmentId": target,
                    "label": target,
                })),
            );
        }

        let (first_back_mint, _) = expect_call(&primary_calls, Call::MintPeerLinkCode);
        let (second_back_mint, _) = expect_call(&primary_calls, Call::MintPeerLinkCode);
        let mut machine_for = |token| {
            panel.update(cx, |panel, _| match panel.pending.get(&token) {
                Some(Pending::BatchBackMint { machine }) => machine.clone(),
                _ => panic!("expected a back mint"),
            })
        };
        let failed_back = machine_for(first_back_mint);
        let linked_back = machine_for(second_back_mint);
        reply(
            &panel,
            cx,
            first_back_mint,
            LinkCallEvent::Failed {
                message: "mint failed with request CODE-A".to_owned(),
                error: None,
            },
        );
        reply(
            &panel,
            cx,
            second_back_mint,
            LinkCallEvent::Done(json!({
                "id": "back-mint",
                "credential": "SOURCE-CODE",
                "expiresAt": "2099-01-01T00:00:00.000Z"
            })),
        );

        let target_calls = if linked_back == "back-a" {
            &a_calls
        } else {
            &b_calls
        };
        let (back_link, payload) = expect_call(target_calls, Call::PeerLinksLink);
        assert_eq!(payload["pairingCode"], "SOURCE-CODE");
        assert_eq!(payload["expectedEnvironmentId"], "primary-real");
        reply(
            &panel,
            cx,
            back_link,
            LinkCallEvent::Failed {
                message: "request failed with SOURCE-CODE".to_owned(),
                error: Some(json!({
                    "_tag": "PeerLinkError",
                    "reason": "unreachable",
                    "message": "The source did not answer."
                })),
            },
        );

        let (outcomes, selected, busy) = panel.update(cx, |panel, _| {
            let batch = panel.link_batch.as_ref().expect("batch");
            (batch.outcomes.clone(), batch.selected.clone(), batch.busy())
        });
        assert!(!busy);
        assert!(selected.is_empty(), "only forward failures are retried");
        for id in ["back-a", "back-b"] {
            let Some(LinkBatchOutcome::Linked { back }) = outcomes.get(id) else {
                panic!("expected a forward link for {id}");
            };
            assert!(matches!(back, Some(LinkAttemptOutcome::Failed { .. })));
        }
        let failed_back = outcomes.get(&failed_back).expect("failed back outcome");
        assert!(matches!(
            failed_back,
            LinkBatchOutcome::Linked {
                back: Some(LinkAttemptOutcome::Failed {
                    failure: LinkBatchFailure::NoCode,
                    ..
                })
            }
        ));
        let rendered = format!("{outcomes:?}");
        assert!(!rendered.contains("CODE-A"));
        assert!(!rendered.contains("CODE-B"));
        assert!(!rendered.contains("SOURCE-CODE"));
        let _ = expect_call(&primary_calls, Call::PeerLinksList);
        cleanup(&["back-a", "back-b"]);
    }

    #[gpui::test]
    fn connect_only_candidates_require_current_authorized_discovery(cx: &mut gpui::TestAppContext) {
        let _serial = serial();
        let mut stale = EnvState::new("stale-connect-only".to_owned(), "Stale".to_owned());
        stale.saved = false;
        stale.relay_listed = true;
        stale.relay_url = Some("https://stale-connect.example".to_owned());
        stale.phase = Phase::Available;
        let (panel, _calls, ref mut cx) = open(
            cx,
            vec![
                scope("primary", "This app", true),
                scope("saved-env", "Saved", true),
            ],
            vec![
                stale,
                remote("saved-env", "Saved", "https://saved-env.example"),
            ],
        );
        let machines = panel.update(cx, |panel, cx| {
            let source = panel.source_info("primary", cx).expect("source");
            panel.linkable_machines(&source, cx)
        });
        assert!(
            machines
                .iter()
                .all(|machine| machine.environment_id != "stale-connect-only"),
            "an old relay route must not survive a failed/empty account discovery"
        );
        assert!(
            machines
                .iter()
                .any(|machine| machine.environment_id == "saved-env")
        );
        cleanup(&["stale-connect-only", "saved-env"]);
    }
}
