use crate::auth::{self, Credential};
use crate::auth_dpop::DpopSession;
use crate::cloud;
use crate::connection::{self, ActionSender, Ended};
use crate::connection_diagnosis::{Failure, Hop, Reason, Via};
use crate::credentials::{CredentialStore, StoredCredential};
use crate::environment_prefs;
use crate::environment_state::{self, EnvState, Phase};
use crate::pairing;
use crate::projects::{EnvironmentProjects, MachineKind};
use crate::relay::{DEFAULT_RELAY_URL, RelayClient, RelayEnvironment};
use crate::routes::{self, Route};
use crate::server;
use crate::status::{Status, StatusSender, publish};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::time::sleep;

fn senders() -> &'static Mutex<HashMap<String, ActionSender>> {
    static SENDERS: OnceLock<Mutex<HashMap<String, ActionSender>>> = OnceLock::new();
    SENDERS.get_or_init(Mutex::default)
}

/// `mergeLearnedRoutes` for the endpoints a server advertises: direct addresses only, never
/// loopback, in the server's order. They are learned through the relay session.
fn learned_routes_from_endpoints(
    environment_id: &str,
    endpoints: &[crate::settings_access::ServerDirectEndpoint],
) -> Vec<environment_prefs::LearnedRoute> {
    let mut routes = Vec::new();
    for endpoint in endpoints {
        let Ok(url) = url::Url::parse(&endpoint.http_base_url) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https")
            || crate::environment_presentation::is_loopback_url(&endpoint.http_base_url)
        {
            continue;
        }
        let origin = url.origin().ascii_serialization();
        let id = format!("learned:{environment_id}:{origin}");
        if routes
            .iter()
            .any(|route: &environment_prefs::LearnedRoute| route.id == id)
        {
            continue;
        }
        routes.push(environment_prefs::LearnedRoute {
            id,
            url: format!("{origin}/"),
            network: (endpoint.kind == crate::settings_access::DirectEndpointKind::Tailnet)
                .then(|| "tailscale".to_owned()),
            relay_learned: true,
        });
    }
    routes
}

/// Remembers only a host refusing this device's sign-in. A relay that cannot be reached, or an
/// account that is signed out, is not a refusal and must not follow the route across a restart.
fn persist_route_refusal(id: &str, route: &str, failure: &Failure) {
    if failure.reason == Reason::Authentication && failure.hop == Some(Hop::Tunnel) {
        environment_prefs::set_route_refused(id, route, true);
    }
}

fn connect_discovery() -> &'static tokio::sync::watch::Sender<Arc<Vec<RelayEnvironment>>> {
    static DISCOVERY: OnceLock<tokio::sync::watch::Sender<Arc<Vec<RelayEnvironment>>>> =
        OnceLock::new();
    DISCOVERY.get_or_init(|| tokio::sync::watch::channel(Arc::default()).0)
}

fn discovery_wake() -> &'static tokio::sync::Notify {
    static WAKE: OnceLock<tokio::sync::Notify> = OnceLock::new();
    WAKE.get_or_init(tokio::sync::Notify::new)
}

/// The latest authorized T3 Connect inventory for the link dialogs.
pub fn connect_discovery_snapshot() -> Arc<Vec<RelayEnvironment>> {
    connect_discovery().borrow().clone()
}

fn relay_listing(id: &str) -> Option<RelayEnvironment> {
    connect_discovery_snapshot()
        .iter()
        .find(|listed| listed.environment_id == id)
        .cloned()
}

pub fn has_relay_fallback(id: &str, signed_in: bool) -> bool {
    signed_in
        && environment_prefs::load().route_visible(id, Route::Relay.id())
        && relay_listing(id).is_some()
}

/// Wakes the environment service so it re-lists the account inventory. The service owns the
/// network call; callers only ask for a refresh.
pub fn refresh_connect_discovery() {
    discovery_wake().notify_one();
}

pub fn subscribe_connect_discovery() -> tokio::sync::watch::Receiver<Arc<Vec<RelayEnvironment>>> {
    connect_discovery().subscribe()
}

fn publish_connect_discovery(environments: Vec<RelayEnvironment>) {
    let discovery = connect_discovery();
    if !discovery.send_if_modified(|current| {
        if current.as_ref() == &environments {
            return false;
        }
        *current = Arc::new(environments);
        true
    }) {
        return;
    }
    let listed = connect_discovery_snapshot();
    for state in environment_state::snapshot() {
        let address = listed
            .iter()
            .find(|entry| entry.environment_id == state.id)
            .map(|entry| entry.endpoint.http_base_url.clone());
        environment_state::update(&state.id, |state| {
            state.relay_listed = address.is_some();
            state.relay_url = address;
        });
    }
}

/// Replaces one listed environment in tests without disturbing unrelated synthetic entries.
#[cfg(test)]
pub fn set_connect_environment_for_test(environment: RelayEnvironment) {
    connect_discovery().send_modify(|discovery| {
        let environments = Arc::make_mut(discovery);
        match environments
            .iter_mut()
            .find(|listed| listed.environment_id == environment.environment_id)
        {
            Some(listed) => *listed = environment,
            None => environments.push(environment),
        }
    });
}

#[cfg(test)]
pub fn remove_connect_environment_for_test(environment_id: &str) {
    connect_discovery().send_modify(|discovery| {
        Arc::make_mut(discovery).retain(|environment| environment.environment_id != environment_id);
    });
}

fn publish_archive_visibility(
    status: &StatusSender,
    environment: &str,
    hidden_tags: &Option<Vec<String>>,
    live_threads: &Arc<[crate::settings_archive::Thread]>,
) {
    publish(
        status,
        Status::ArchiveVisibility {
            environment: environment.to_owned(),
            hidden_tags: hidden_tags.clone(),
            live_threads: live_threads.clone(),
        },
    );
}

/// Where actions for a saved environment go: its own connection, whose `Status::Call` answers
/// reach the window through the same status stream as the primary's.
pub fn sender(environment_id: &str) -> Option<ActionSender> {
    senders().lock().ok()?.get(environment_id).cloned()
}

/// Skips the remaining reconnect backoff for one environment (`retryNow`).
pub fn retry_now(environment_id: &str) {
    connection::retry_now(environment_id);
}

/// Registers (or removes) a sender for tests that exercise another environment's writes.
#[cfg(test)]
pub fn set_sender_for_test(environment_id: &str, sender: Option<ActionSender>) {
    if let Ok(mut senders) = senders().lock() {
        match sender {
            Some(sender) => {
                senders.insert(environment_id.to_owned(), sender);
            }
            None => {
                senders.remove(environment_id);
            }
        }
    }
}

struct Context {
    store: Arc<dyn CredentialStore>,
    status: StatusSender,
    runtime: tokio::runtime::Handle,
}

fn context() -> &'static Mutex<Option<Context>> {
    static CONTEXT: OnceLock<Mutex<Option<Context>>> = OnceLock::new();
    CONTEXT.get_or_init(Mutex::default)
}

/// The ids that have a `follow` task, the primary included.
fn followed() -> &'static Mutex<HashSet<String>> {
    static FOLLOWED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    FOLLOWED.get_or_init(Mutex::default)
}

/// The credential store and runtime the environments were started with, for Add Environment.
pub fn services() -> Option<(Arc<dyn CredentialStore>, tokio::runtime::Handle)> {
    let context = context().lock().ok()?;
    let context = context.as_ref()?;
    Some((context.store.clone(), context.runtime.clone()))
}

/// Installs or clears the store Add Environment pairs through. The handle must outlive the slot.
#[cfg(test)]
pub fn set_services_for_test(services: Option<(Arc<dyn CredentialStore>, tokio::runtime::Handle)>) {
    let Ok(mut slot) = context().lock() else {
        return;
    };
    *slot = services.map(|(store, runtime)| {
        let (status, _status) = async_channel::unbounded();
        Context {
            store,
            status,
            runtime,
        }
    });
}

/// Starts following an environment this app just paired with (Add Environment).
pub fn attach(credential: StoredCredential) {
    let Ok(context) = context().lock() else {
        return;
    };
    let Some(context) = context.as_ref() else {
        return;
    };
    if !followed()
        .lock()
        .is_ok_and(|mut ids| ids.insert(credential.environment_id.clone()))
    {
        retry_now(&credential.environment_id);
        connection::reconnect(&credential.environment_id);
        return;
    }
    let target = Target {
        id: credential.environment_id.clone(),
        label: credential.label.clone(),
        saved: Some(credential),
    };
    context.runtime.spawn(follow(
        context.store.clone(),
        target,
        context.status.clone(),
    ));
}

/// Stops following an environment and drops its device-local state; its pairing is forgotten by
/// the caller.
pub fn detach(environment_id: &str) {
    environment_prefs::forget(environment_id);
    environment_state::remove(environment_id);
    crate::server_maintenance::remove(environment_id);
    if let Ok(mut ids) = followed().lock() {
        ids.remove(environment_id);
    }
}

/// One environment to keep a connection to, and the ways to reach it.
struct Target {
    id: String,
    label: String,
    saved: Option<StoredCredential>,
}

fn follow_targets(
    saved: Vec<StoredCredential>,
    relay: Vec<RelayEnvironment>,
    prefs: &environment_prefs::Prefs,
) -> Vec<Target> {
    let mut targets: Vec<_> = saved
        .into_iter()
        .map(|credential| {
            let refused = prefs.route_refused(&credential.environment_id, "direct");
            Target {
                id: credential.environment_id.clone(),
                label: credential.label.clone(),
                saved: (!refused).then_some(credential),
            }
        })
        .collect();
    for listed in relay {
        if !targets
            .iter()
            .any(|target| target.id == listed.environment_id)
        {
            targets.push(Target {
                id: listed.environment_id,
                label: listed.label,
                saved: None,
            });
        }
    }
    for (id, address) in &prefs.direct_urls {
        if prefs.route_refused(id, "direct")
            && prefs.route_visible(id, "direct")
            && !targets.iter().any(|target| &target.id == id)
        {
            targets.push(Target {
                id: id.clone(),
                label: address.clone(),
                saved: None,
            });
        }
    }
    targets
}

/// Keeps a connection to every environment other than `primary_id` that this app is paired with
/// (the Keychain) or that T3 Connect lists for the signed-in account. Any failure costs only the
/// badges, and is logged once.
pub async fn run(primary_id: String, store: Arc<dyn CredentialStore>, status: StatusSender) {
    let account = cloud::service();
    account.restore().await;
    let mut account_state = account.subscribe();
    let listed = {
        let store = store.clone();
        tokio::task::spawn_blocking(move || store.list()).await
    };
    let mut saved = match listed {
        Ok(Ok(saved)) => saved,
        Ok(Err(message)) => {
            eprintln!("[environments] no saved environments: {message}");
            Vec::new()
        }
        Err(error) => {
            eprintln!("[environments] no saved environments: {error}");
            Vec::new()
        }
    };
    if let Ok(mut context) = context().lock() {
        *context = Some(Context {
            store: store.clone(),
            status: status.clone(),
            runtime: tokio::runtime::Handle::current(),
        });
    }
    if let Ok(mut ids) = followed().lock() {
        ids.insert(primary_id);
    }
    loop {
        let signed_in = account_state.borrow_and_update().signed_in;
        let relay = if signed_in {
            tokio::select! {
                biased;
                changed = account_state.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    publish_connect_discovery(Vec::new());
                    continue;
                }
                environments = discover() => environments,
            }
        } else {
            Vec::new()
        };
        publish_connect_discovery(relay.clone());
        let prefs = environment_prefs::load();
        for target in follow_targets(std::mem::take(&mut saved), relay, &prefs) {
            if followed()
                .lock()
                .is_ok_and(|mut ids| ids.insert(target.id.clone()))
            {
                tokio::spawn(follow(store.clone(), target, status.clone()));
            }
        }
        // Signing in later brings the relay's environments in; opening a link dialog asks for a
        // fresh account inventory through the same service.
        tokio::select! {
            changed = account_state.changed() => {
                if changed.is_err() {
                    return;
                }
                publish_connect_discovery(Vec::new());
            }
            _ = discovery_wake().notified() => {}
        }
    }
}

/// The environments T3 Connect lists for the signed-in account.
async fn discover() -> Vec<RelayEnvironment> {
    let jwt = match cloud::service().relay_jwt().await {
        Ok(Some(jwt)) => jwt,
        Ok(None) => return Vec::new(),
        Err(_) => {
            eprintln!("[environments] Could not authorize T3 Connect discovery");
            return Vec::new();
        }
    };
    let relay = RelayClient::new(DEFAULT_RELAY_URL, cloud::device_key());
    match relay.list_environments(&jwt).await {
        Ok(environments) => environments,
        Err(_) => {
            eprintln!("[environments] Could not list T3 Connect environments");
            Vec::new()
        }
    }
}

/// A route that answered: where to dial, what to prove, and what the server says it is.
struct Ready {
    http_base: String,
    credential: Credential,
    environment: connection::Environment,
}

struct RouteAccess<'a> {
    account: &'a cloud::Cloud,
    key: Arc<crate::dpop::DpopKey>,
    relay: RelayClient,
}

pub(crate) fn renewal_due(expires_at_ms: Option<u64>) -> bool {
    expires_at_ms.is_some_and(|expires| expires <= auth::now_ms() + 60_000)
}

async fn direct_credential(
    client: &reqwest::Client,
    store: &Arc<dyn CredentialStore>,
    saved: &mut StoredCredential,
    key: &Arc<crate::dpop::DpopKey>,
) -> Result<Credential, String> {
    let Some(dpop) = &saved.dpop else {
        return Ok(Credential::Bearer(saved.token.clone()));
    };
    if !renewal_due(dpop.expires_at_ms) {
        return Ok(saved.connection_credential_with_key(|| key.clone()));
    }
    let now = auth::now_ms();
    let token = match tokio::time::timeout(
        routes::DIRECT_TIMEOUT,
        crate::auth_dpop::renew_dpop_token(client, &saved.http_base, key, &dpop.access_token),
    )
    .await
    {
        Ok(Ok(token)) => token,
        Ok(Err(auth::AuthError::Rejected(_))) => {
            return Ok(saved.connection_credential_with_key(|| key.clone()));
        }
        Ok(Err(error)) => return Err(error.to_string()),
        Err(_) => return Err("direct session renewal timed out".into()),
    };
    let expires_at_ms = token
        .expires_in_secs
        .map(|secs| now.saturating_add(secs.saturating_mul(1000)));
    let mut renewed = saved.clone();
    renewed.expires_at_ms = expires_at_ms;
    renewed.dpop = Some(crate::credentials::StoredDpop {
        access_token: token.access_token,
        expires_at_ms,
        ws_base: dpop.ws_base.clone(),
        connection_method: dpop.connection_method.clone(),
    });
    let store = store.clone();
    let replacement = renewed.clone();
    if !matches!(
        tokio::task::spawn_blocking(move || store.save(&replacement)).await,
        Ok(Ok(()))
    ) {
        eprintln!("[environments] could not save a renewed direct session");
    }
    *saved = renewed;
    Ok(saved.connection_credential_with_key(|| key.clone()))
}

async fn open(
    route: Route,
    target: &mut Target,
    client: &reqwest::Client,
    access: &RouteAccess<'_>,
    store: &Arc<dyn CredentialStore>,
) -> Result<(Ready, MachineKind), Failure> {
    let via = match route {
        Route::Direct => Via::Direct,
        Route::Relay => Via::Relay,
    };
    // The hop whose answer is missing when the descriptor does not come back.
    let answering = match route {
        Route::Direct => Hop::Server,
        Route::Relay => Hop::Tunnel,
    };
    let fail = |hop: Hop, reason: Reason, detail: String| {
        let mut failure = Failure::new(reason, detail);
        failure.hop = Some(hop);
        failure.via = Some(via);
        failure
    };
    let describe = async |http_base: &str| {
        let described = tokio::time::timeout(
            routes::DIRECT_TIMEOUT,
            server::fetch_environment(client, http_base),
        )
        .await
        .map_err(|_| fail(answering, Reason::Timeout, "no answer".into()))?
        .map_err(|message| {
            match message
                .strip_prefix("HTTP ")
                .and_then(|code| code.parse::<u16>().ok())
            {
                Some(code) => {
                    let mut failure = fail(answering, Reason::EndpointUnavailable, message);
                    failure.http_status = Some(code);
                    failure
                }
                None => fail(answering, Reason::Network, message),
            }
        })?;
        if described.id != target.id {
            return Err(fail(
                Hop::Server,
                Reason::Configuration,
                "answers as a different environment".into(),
            ));
        }
        Ok(described)
    };
    let (http_base, described, credential) = match route {
        Route::Direct => {
            let saved = target.saved.as_mut().ok_or_else(|| {
                fail(
                    Hop::Device,
                    Reason::Configuration,
                    "no saved pairing".into(),
                )
            })?;
            (
                saved.http_base.clone(),
                describe(&saved.http_base).await?,
                direct_credential(client, store, saved, &access.key)
                    .await
                    .map_err(|message| fail(Hop::Server, Reason::Network, message))?,
            )
        }
        Route::Relay => {
            let listed = relay_listing(&target.id).ok_or_else(|| {
                fail(
                    Hop::Relay,
                    Reason::Configuration,
                    "not listed by T3 Connect".into(),
                )
            })?;
            let jwt = access
                .account
                .relay_jwt()
                .await
                .map_err(|message| fail(Hop::Relay, Reason::RelayUnavailable, message))?
                .ok_or_else(|| {
                    fail(
                        Hop::Relay,
                        Reason::Authentication,
                        "signed out of T3 Connect".into(),
                    )
                })?;
            let grant = access
                .relay
                .connect_environment(&jwt, &target.id, None)
                .await
                .map_err(|error| fail(Hop::Relay, Reason::RelayUnavailable, error.to_string()))?;
            if grant.environment_id != target.id {
                return Err(fail(
                    Hop::Relay,
                    Reason::Configuration,
                    "the relay answered for another environment".into(),
                ));
            }
            let described = describe(&listed.endpoint.http_base_url).await?;
            let key = access.key.clone();
            let token = crate::auth_dpop::exchange_dpop_token(
                client,
                &listed.endpoint.http_base_url,
                &key,
                &grant.credential,
            )
            .await
            .map_err(|error| {
                let reason = match &error {
                    auth::AuthError::Rejected(_) => Reason::Authentication,
                    _ => Reason::Network,
                };
                fail(Hop::Tunnel, reason, error.to_string())
            })?;
            (
                listed.endpoint.http_base_url.clone(),
                described,
                Credential::Dpop(DpopSession {
                    key,
                    access_token: token.access_token,
                    ws_base: Some(listed.endpoint.ws_base_url.clone()),
                    connection_method: "relay",
                }),
            )
        }
    };
    let machine = described.machine;
    // The server names itself; an empty name would fall back to the machine's name, not the
    // label this device saved at pairing time.
    let environment = connection::Environment {
        label: if described.label.is_empty() {
            target.label.clone()
        } else {
            described.label.clone()
        },
        ..described
    };
    Ok((
        Ready {
            http_base,
            credential,
            environment,
        },
        machine,
    ))
}

/// Waits until this environment is switched off or removed from the device.
async fn stopped(id: &str) {
    let mut changes = environment_state::subscribe();
    let mut prefs = environment_prefs::subscribe();
    loop {
        if environment_state::get(id).is_none() || !environment_prefs::load().enabled(id) {
            return;
        }
        tokio::select! {
            changed = changes.changed() => {
                if changed.is_err() {
                    return std::future::pending().await;
                }
            }
            changed = prefs.changed() => {
                if changed.is_err() {
                    return std::future::pending().await;
                }
            }
        }
    }
}

/// Waits until this environment is switched on again; false when it was removed instead.
async fn resumed(id: &str) -> bool {
    let mut changes = environment_state::subscribe();
    let mut prefs = environment_prefs::subscribe();
    loop {
        if environment_state::get(id).is_none() {
            return false;
        }
        if environment_prefs::load().enabled(id) {
            return true;
        }
        tokio::select! {
            changed = changes.changed() => {
                if changed.is_err() {
                    return false;
                }
            }
            changed = prefs.changed() => {
                if changed.is_err() {
                    return false;
                }
            }
        }
    }
}

/// Mirrors one environment's projects into `status` for as long as the app runs.
async fn follow(store: Arc<dyn CredentialStore>, target: Target, status: StatusSender) {
    let key = cloud::device_key();
    let access = RouteAccess {
        account: cloud::service(),
        relay: RelayClient::new(DEFAULT_RELAY_URL, key.clone()),
        key,
    };
    follow_with(store, target, status, access).await;
}

async fn follow_with(
    store: Arc<dyn CredentialStore>,
    mut target: Target,
    status: StatusSender,
    access: RouteAccess<'_>,
) {
    let client = auth::http_client();
    let (own_tx, own_rx) = async_channel::unbounded();
    // The connection ends its session when the action channel closes, so keep the sender here.
    let (actions_tx, actions_rx) = async_channel::unbounded();
    if let Ok(mut senders) = senders().lock() {
        senders.insert(target.id.clone(), actions_tx.clone());
    }
    let machine = Arc::new(Mutex::new(MachineKind::Server));
    let id = target.id.clone();
    let label = Arc::new(Mutex::new(target.label.clone()));
    let relay_url = relay_listing(&id).map(|listed| listed.endpoint.http_base_url);
    let prefs = environment_prefs::load();
    let url = Arc::new(Mutex::new(
        target
            .saved
            .as_ref()
            .map(|saved| saved.http_base.clone())
            .or_else(|| relay_url.clone())
            .or_else(|| prefs.direct_url(&id).map(str::to_owned))
            .unwrap_or_default(),
    ));
    let mut initial = EnvState::new(
        id.clone(),
        label.lock().map(|label| label.clone()).unwrap_or_default(),
    );
    initial.url = url.lock().map(|url| url.clone()).unwrap_or_default();
    initial.saved = target.saved.is_some();
    initial.direct_url = target.saved.as_ref().map(|saved| saved.http_base.clone());
    initial.relay_listed = relay_url.is_some();
    initial.relay_url = relay_url;
    initial.restore_routes(&prefs);
    if !prefs.enabled(&id) {
        initial.phase = Phase::Available;
    }
    environment_state::put(initial);
    let forward = async {
        let mut last: Option<EnvironmentProjects> = None;
        let mut last_tools = None;
        let mut last_project_settings = None;
        let mut archive_hidden: Option<Vec<String>> = None;
        let mut archive_live: Arc<[crate::settings_archive::Thread]> = Arc::default();
        let mut thread_groups = (false, false);
        let mut rows: Vec<crate::status::ThreadRow> = Vec::new();
        let mut group_threads: Arc<[crate::settings_archive::Thread]>;
        while let Ok(update) = own_rx.recv().await {
            if matches!(
                &update,
                Status::Call { .. }
                    | Status::AccessMutation { .. }
                    | Status::PeerLinkCall { .. }
                    | Status::Preview { .. }
            ) {
                publish(&status, update);
                continue;
            }
            if let Status::Permissions {
                generation, state, ..
            } = &update
            {
                let accepted = environment_state::get(&id)
                    .is_none_or(|current| *generation >= current.permission_generation);
                environment_state::update(&id, |current| {
                    if *generation >= current.permission_generation {
                        current.permission_generation = *generation;
                        current.permission = state.clone();
                    }
                });
                if accepted {
                    crate::server_maintenance::set_maintain(
                        &id,
                        state.grants(crate::permissions::ScopeRequirement::EnvironmentMaintain),
                    );
                }
                publish(&status, update);
                continue;
            }
            let (
                projects,
                thread_titles,
                notification_activities,
                project_scripts,
                thread_scopes,
                relationships,
                side_threads,
                connected,
                next_rows,
                next_group_threads,
            ) = match update {
                Status::Providers(catalog) => {
                    let flags = catalog.labs_flags();
                    let next_groups = (flags.thread_groups, flags.thread_groups_supported);
                    if thread_groups != next_groups {
                        thread_groups = next_groups;
                        if let Some(last) = &mut last {
                            last.thread_groups = thread_groups.0;
                            last.thread_groups_supported = thread_groups.1;
                            publish(&status, Status::Environment(last.clone()));
                        }
                    }
                    let label = catalog
                        .environment_label()
                        .map(str::to_owned)
                        .or_else(|| environment_state::get(&id).map(|state| state.label))
                        .unwrap_or_else(|| id.clone());
                    crate::server_maintenance::upsert_descriptor(
                        &id,
                        &label,
                        true,
                        catalog.server_maintenance().clone(),
                    );
                    environment_state::update(&id, |state| {
                        state.offers_peer_links = catalog.offers_peer_links();
                        state.direct_endpoints = catalog
                            .direct_endpoints()
                            .iter()
                            .map(|endpoint| endpoint.http_base_url.clone())
                            .collect();
                        if let Some(label) = catalog.environment_label() {
                            state.label = label.to_owned();
                        }
                        if let Some(icon) = catalog.environment_icon() {
                            state.machine = icon;
                        } else if let Some(detected) = state.detected_machine {
                            state.machine = detected;
                        }
                        state.environment_name |= catalog.environment_name_supported();
                        state.environment_icon |= catalog.environment_icon_supported();
                    });
                    if environment_state::get(&id)
                        .is_some_and(|state| state.via == Some(Via::Relay))
                    {
                        let learned =
                            learned_routes_from_endpoints(&id, catalog.direct_endpoints());
                        if environment_prefs::load().learned_routes(&id) != learned {
                            environment_prefs::set_learned_routes(&id, learned);
                        }
                    }
                    if let Some(resolved) = environment_state::get(&id).map(|state| state.machine)
                        && let Ok(mut machine) = machine.lock()
                    {
                        *machine = resolved;
                    }
                    let hidden = catalog.hidden_thread_tags();
                    if hidden != archive_hidden {
                        archive_hidden = hidden;
                        publish_archive_visibility(&status, &id, &archive_hidden, &archive_live);
                    }
                    let project_settings = catalog.source_control();
                    if last_project_settings.as_ref() != Some(project_settings) {
                        last_project_settings = Some(project_settings.clone());
                        publish(
                            &status,
                            Status::EnvironmentProjectSettings {
                                environment: id.clone(),
                                config: Box::new(project_settings.clone()),
                            },
                        );
                    }
                    let config = crate::settings_tools::EnvironmentToolsConfig {
                        tools: catalog.tools().clone(),
                        managed_policy: catalog.managed_policy.clone(),
                    };
                    if last_tools.as_ref() != Some(&config) {
                        last_tools = Some(config.clone());
                        publish(
                            &status,
                            Status::EnvironmentTools {
                                environment: id.clone(),
                                config: Box::new(config),
                            },
                        );
                    }
                    publish(
                        &status,
                        Status::EnvironmentProviders {
                            environment: id.clone(),
                            catalog,
                        },
                    );
                    continue;
                }
                Status::ArchiveChanged { change, .. } => {
                    publish(
                        &status,
                        Status::ArchiveChanged {
                            environment: Some(id.clone()),
                            change,
                        },
                    );
                    continue;
                }
                // The linked shell is a full connection, so its terminal stream is read through
                // the environment that owns it. The window scopes these events by environment so
                // a thread id shared with the attached environment cannot cross streams.
                Status::Terminal {
                    thread_id,
                    terminal_id,
                    event,
                } => {
                    publish(
                        &status,
                        Status::EnvironmentTerminal {
                            environment: id.clone(),
                            thread_id,
                            terminal_id,
                            event,
                        },
                    );
                    continue;
                }
                Status::Connected {
                    shell: Some(shell), ..
                } => {
                    crate::server_maintenance::set_connected(&id, true);
                    let notification_activities = shell.notification_activities.clone();
                    rows = shell
                        .rows
                        .iter()
                        .cloned()
                        .map(|mut row| {
                            row.environment = id.clone();
                            row
                        })
                        .collect();
                    if shell.archive_threads != archive_live {
                        archive_live = shell.archive_threads.clone();
                        publish_archive_visibility(&status, &id, &archive_hidden, &archive_live);
                    }
                    let mut projects = shell.project_entries;
                    for project in &mut projects {
                        if let Some(favicon) = &mut project.icon.favicon {
                            favicon.environment = Some(id.clone());
                        }
                    }
                    let thread_scopes = shell
                        .rows
                        .iter()
                        .map(|row| {
                            (
                                row.id.clone(),
                                crate::projects::ThreadScope {
                                    project_id: row.project_id.clone(),
                                    worktree_path: row.worktree_path.clone(),
                                    provider_instance: row.provider_instance.clone(),
                                    has_run: row.has_run,
                                    updated_at_ms: row.updated_at_ms,
                                },
                            )
                        })
                        .collect();
                    let relationships = shell.relationships.clone();
                    let side_threads = shell.side_threads.clone();
                    (
                        projects,
                        shell.thread_titles,
                        notification_activities,
                        shell.project_scripts,
                        thread_scopes,
                        relationships,
                        side_threads,
                        true,
                        rows.clone(),
                        shell.archive_threads.clone(),
                    )
                }
                Status::Connected { .. } => continue,
                Status::Failed(message) => {
                    crate::server_maintenance::set_connected(&id, false);
                    if !archive_live.is_empty() {
                        archive_live = Arc::default();
                        publish_archive_visibility(&status, &id, &archive_hidden, &archive_live);
                    }
                    // The connection retries on its own, so the failure is its latest.
                    let detail = message
                        .strip_prefix("Reconnecting: ")
                        .unwrap_or(&message)
                        .to_owned();
                    environment_state::update(&id, |state| {
                        state.offers_peer_links = false;
                        let mut failure = Failure::new(Reason::Network, detail);
                        failure.hop = Some(Hop::Server);
                        failure.via = state.via;
                        state.failure = Some(failure);
                        state.attempt += 1;
                        state.phase = Phase::Reconnecting;
                    });
                    (
                        Vec::new(),
                        Default::default(),
                        Vec::new(),
                        Default::default(),
                        Default::default(),
                        Default::default(),
                        Default::default(),
                        false,
                        Vec::new(),
                        Arc::default(),
                    )
                }
                Status::NotConnected | Status::Starting | Status::Connecting => {
                    crate::server_maintenance::set_connected(&id, false);
                    if !archive_live.is_empty() {
                        archive_live = Arc::default();
                        publish_archive_visibility(&status, &id, &archive_hidden, &archive_live);
                    }
                    (
                        Vec::new(),
                        Default::default(),
                        Vec::new(),
                        Default::default(),
                        Default::default(),
                        Default::default(),
                        Default::default(),
                        false,
                        Vec::new(),
                        Arc::default(),
                    )
                }
                // The linked shell is a full connection, so its threads can be shown without
                // borrowing the attached environment's identity. Key 0 is the linked view's
                // selection; other keys are secondary windows on this same connection.
                Status::Thread {
                    key,
                    id: thread_id,
                    transcript,
                } => {
                    publish(
                        &status,
                        Status::EnvironmentThread {
                            key,
                            environment: id.clone(),
                            thread_id,
                            transcript,
                        },
                    );
                    continue;
                }
                Status::ThreadDetails {
                    key: 0,
                    id: thread_id,
                    details,
                } => {
                    publish(
                        &status,
                        Status::EnvironmentThreadDetails {
                            environment: id.clone(),
                            thread_id,
                            details,
                        },
                    );
                    continue;
                }
                Status::Branch { root, branch } => {
                    publish(
                        &status,
                        Status::EnvironmentBranch {
                            environment: id.clone(),
                            root,
                            branch,
                        },
                    );
                    continue;
                }
                Status::Vcs { cwd, status: vcs } => {
                    publish(
                        &status,
                        Status::EnvironmentVcs {
                            environment: id.clone(),
                            cwd,
                            status: vcs,
                        },
                    );
                    continue;
                }
                Status::TerminalMetadata {
                    running_by_thread, ..
                } => {
                    publish(
                        &status,
                        Status::TerminalMetadata {
                            environment: id.clone(),
                            running_by_thread,
                        },
                    );
                    continue;
                }
                _ => continue,
            };
            if let Ok(mut live) = label.lock() {
                if let Some(next) = environment_state::get(&id).map(|state| state.label) {
                    *live = next;
                }
            }
            if connected {
                environment_state::update(&id, |state| {
                    state.phase = Phase::Connected;
                    state.failure = None;
                    state.attempt = 0;
                    state.retry_at_ms = None;
                });
            } else {
                last_tools = None;
                last_project_settings = None;
            }
            if connected {
                rows = next_rows;
                group_threads = next_group_threads;
            } else if let Some(previous) = &last {
                // Keep the last known group membership so a group write can report the
                // offline members it could not update instead of silently skipping them.
                rows = previous.rows.clone();
                group_threads = previous.group_threads.clone();
            } else {
                rows.clear();
                group_threads = Arc::default();
            }
            let next = EnvironmentProjects {
                id: id.clone(),
                label: label.lock().map(|label| label.clone()).unwrap_or_default(),
                url: url.lock().map(|url| url.clone()).unwrap_or_default(),
                connected,
                machine: machine
                    .lock()
                    .map(|machine| *machine)
                    .unwrap_or(MachineKind::Server),
                projects,
                thread_titles,
                notification_activities,
                project_scripts,
                thread_scopes,
                relationships,
                thread_groups: thread_groups.0,
                thread_groups_supported: thread_groups.1,
                rows: rows.clone(),
                group_threads: group_threads.clone(),
                side_threads,
            };
            if last.as_ref() != Some(&next) {
                publish(&status, Status::Environment(next.clone()));
                last = Some(next);
            }
        }
    };
    let session = async {
        let mut backoff = connection::Backoff::new();
        let mut last_error: Option<String> = None;
        let retry = connection::retry_signal(&id);
        let mut discovery = subscribe_connect_discovery();
        let mut route_prefs = environment_prefs::subscribe();
        loop {
            let mut pause = None;
            if environment_state::get(&id).is_none() {
                break;
            }
            if !environment_prefs::load().enabled(&id) {
                environment_state::update(&id, |state| {
                    state.phase = Phase::Available;
                    state.failure = None;
                    state.attempt = 0;
                    state.retry_at_ms = None;
                });
                crate::server_maintenance::set_connected(&id, false);
                // Off: drop the badges until it is switched on again.
                publish(
                    &status,
                    Status::Environment(EnvironmentProjects {
                        id: id.clone(),
                        label: label.lock().map(|label| label.clone()).unwrap_or_default(),
                        url: url.lock().map(|url| url.clone()).unwrap_or_default(),
                        connected: false,
                        machine: machine
                            .lock()
                            .map(|machine| *machine)
                            .unwrap_or(MachineKind::Server),
                        projects: Vec::new(),
                        thread_titles: Default::default(),
                        notification_activities: Vec::new(),
                        project_scripts: Default::default(),
                        thread_scopes: Default::default(),
                        relationships: Default::default(),
                        thread_groups: false,
                        thread_groups_supported: false,
                        rows: Vec::new(),
                        group_threads: Arc::default(),
                        side_threads: Default::default(),
                    }),
                );
                if !resumed(&id).await {
                    break;
                }
                backoff.reset();
                continue;
            }
            if crate::credentials::take_credential_changed(&id) {
                let store = store.clone();
                let load_id = id.clone();
                if let Ok(Ok(saved)) =
                    tokio::task::spawn_blocking(move || store.load(&load_id)).await
                {
                    let saved_url = saved.as_ref().map(|saved| saved.http_base.clone());
                    target.saved = saved;
                    let direct_url = saved_url
                        .clone()
                        .or_else(|| environment_prefs::load().direct_url(&id).map(str::to_owned));
                    environment_state::update(&id, |state| {
                        state.saved = target.saved.is_some();
                        state.direct_url = direct_url;
                        if saved_url.is_some() {
                            state.refused_route_ids.remove("direct");
                        }
                    });
                    if let Some(url) = saved_url {
                        environment_prefs::remember_direct_route(&id, &url);
                    }
                } else {
                    crate::credentials::mark_credential_changed(&id);
                }
            }
            let signed_in = access.account.subscribe().borrow().signed_in;
            drop(discovery.borrow_and_update());
            drop(route_prefs.borrow_and_update());
            let prefs = environment_prefs::load();
            let hidden: std::collections::BTreeSet<String> = ["direct", "relay"]
                .into_iter()
                .filter(|route| !prefs.route_visible(&id, route))
                .map(str::to_owned)
                .collect();
            let routes = routes::select_with_prefs(
                target.saved.is_some(),
                relay_listing(&id).is_some(),
                signed_in,
                &prefs.route_order(&id),
                &hidden,
            );
            if routes.is_empty() {
                tokio::select! {
                    _ = retry.notified() => {}
                    _ = discovery.changed() => {}
                    _ = route_prefs.changed() => {}
                    _ = stopped(&id) => {}
                }
                continue;
            }
            // A direct socket may live through sign-in or a restored fallback.
            // Recheck the current listing and visibility when the socket ends.
            let late_relay = (routes == [Route::Direct]).then_some(Route::Relay);
            for route in routes.into_iter().chain(late_relay) {
                if route == Route::Relay
                    && !has_relay_fallback(&id, access.account.subscribe().borrow().signed_in)
                {
                    continue;
                }
                environment_state::update(&id, |state| {
                    state.phase = environment_state::pending_phase(state.attempt, &state.failure);
                });
                // Removal can race socket loss or arrive while the next route is dialing.
                let opened = tokio::select! {
                    biased;
                    () = stopped(&id) => break,
                    result = open(route, &mut target, &client, &access, &store) => result,
                };
                match opened {
                    Ok((ready, described)) => {
                        backoff.reset();
                        last_error = None;
                        if let Ok(mut machine) = machine.lock() {
                            *machine = described;
                        }
                        if let Ok(mut url) = url.lock() {
                            url.clone_from(&ready.http_base);
                        }
                        target.label.clone_from(&ready.environment.label);
                        if let Ok(mut live) = label.lock() {
                            *live = ready.environment.label.clone();
                        }
                        environment_state::update(&id, |state| {
                            state.label.clone_from(&ready.environment.label);
                            state.machine = described;
                            state.detected_machine = ready.environment.detected_machine;
                            state.environment_name = ready.environment.environment_name;
                            state.environment_icon = ready.environment.environment_icon;
                            state.direct_pairing = ready.environment.supports_direct_pairing();
                            state.url.clone_from(&ready.http_base);
                            if route == Route::Direct && state.direct_url.is_none() {
                                state.direct_url = Some(ready.http_base.clone());
                            }
                            state.note_route_connected(route.id());
                            state.via = Some(match route {
                                Route::Direct => Via::Direct,
                                Route::Relay => Via::Relay,
                            });
                        });
                        if route == Route::Direct {
                            environment_prefs::remember_direct_route(&id, &ready.http_base);
                        } else {
                            environment_prefs::set_route_refused(&id, route.id(), false);
                        }
                        let ended = tokio::select! {
                            ended = connection::run(
                                &ready.http_base,
                                &ready.credential,
                                &ready.environment,
                                Some(connection::LinkedRoute {
                                    route,
                                    account: access.account,
                                    direct_expires_at_ms: target.saved.as_ref()
                                        .and_then(|saved| saved.dpop.as_ref()?.expires_at_ms),
                                }),
                                &actions_rx,
                                &own_tx,
                            ) => Some(ended),
                            () = stopped(&id) => None,
                        };
                        match ended {
                            Some(Ended::SessionRejected) => {
                                environment_state::update(&id, |state| {
                                    state.refused_route_ids.insert(route.id().to_owned());
                                });
                                if route == Route::Direct {
                                    let direct_url =
                                        target.saved.as_ref().map(|saved| saved.http_base.clone());
                                    if let Some(url) = &direct_url {
                                        environment_prefs::remember_refused_direct_route(&id, url);
                                    }
                                    // The session is dead for good, so forget it; it shows again once paired.
                                    let _ = pairing::forget(&store, &target.id).await;
                                    target.saved = None;
                                    environment_state::update(&id, |state| {
                                        state.saved = false;
                                        if state.direct_url.is_none() {
                                            state.direct_url = direct_url;
                                        }
                                        let mut failure = Failure::new(
                                            Reason::Authentication,
                                            "the saved pairing was rejected",
                                        );
                                        failure.hop = Some(Hop::Server);
                                        failure.via = Some(Via::Direct);
                                        state.failure = Some(failure);
                                        state.phase = Phase::Error;
                                    });
                                    eprintln!(
                                        "[environments] {} rejected its saved pairing; forgot it",
                                        target.label
                                    );
                                } else {
                                    environment_prefs::set_route_refused(&id, route.id(), true);
                                }
                            }
                            // The route was removed or a preferred one replaced it; choose again.
                            Some(Ended::RouteUnavailable) => {
                                pause = Some(std::time::Duration::ZERO);
                            }
                            Some(Ended::DirectTransportLost) => continue,
                            // Switched off or removed: the loop head handles which.
                            None => {}
                        }
                        break;
                    }
                    Err(failure) => {
                        let message = format!("{} ({route:?}): {}", target.label, failure.detail);
                        if last_error.as_deref() != Some(&message) {
                            eprintln!("[environments] {message}");
                            last_error = Some(message);
                        }
                        let delay = backoff.next_delay();
                        pause = Some(delay);
                        persist_route_refusal(&id, route.id(), &failure);
                        environment_state::update(&id, |state| {
                            state.attempt += 1;
                            state.note_route_failure(route.id(), &failure);
                            state.failure = Some(failure);
                            state.phase = Phase::Reconnecting;
                            state.retry_at_ms = Some(auth::now_ms() + delay.as_millis() as u64);
                        });
                    }
                }
            }
            if environment_state::get(&id).is_none() {
                break;
            }
            if !environment_prefs::load().enabled(&id) {
                continue;
            }
            let delay = pause.unwrap_or_else(|| backoff.next_delay());
            tokio::select! {
                _ = sleep(delay) => {}
                _ = retry.notified() => {}
            }
        }
        // Close the channel so `forward` ends and the badges clear.
        own_tx.close();
        if let Ok(mut senders) = senders().lock() {
            senders.remove(&target.id);
        }
        drop(actions_tx);
    };
    tokio::join!(forward, session);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::tests::{read_http_request, write_http_response};
    use crate::credentials::{MemoryStore, StoredDpop};
    use tokio::net::TcpListener;

    struct TestAccount;

    impl cloud::AccountStore for TestAccount {
        fn load(&self) -> Result<Option<cloud::Account>, String> {
            Ok(Some(cloud::Account {
                session_id: "fixture".into(),
                client_jwt: "fixture".into(),
            }))
        }

        fn save(&self, _: &cloud::Account) -> Result<(), String> {
            unreachable!()
        }

        fn clear(&self) -> Result<(), String> {
            unreachable!()
        }
    }

    async fn reply(listener: &TcpListener, expected: &str, body: &str) -> String {
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_http_request(&mut socket).await;
        assert!(request.starts_with(expected), "expected {expected}");
        write_http_response(&mut socket, 200, body).await;
        request
    }

    async fn accept_session(
        listener: &TcpListener,
        events: &async_channel::Receiver<Status>,
        expected: &str,
    ) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
        let ticket = reply(
            listener,
            "POST /api/auth/websocket-ticket/rpc ",
            r#"{"ticket":"fixture"}"#,
        )
        .await;
        assert!(
            ticket
                .lines()
                .any(|line| line.eq_ignore_ascii_case(expected))
        );
        let (socket, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        reply(
            listener,
            "GET /api/auth/session ",
            r#"{"authenticated":true}"#,
        )
        .await;
        loop {
            if let Status::Permissions { state, .. } = events.recv().await.unwrap()
                && state.authenticated() == Some(true)
            {
                return ws;
            }
        }
    }

    #[tokio::test]
    async fn live_follower_picks_up_late_relay_then_reloads_and_renews_direct_pairing() {
        const ID: &str = "loopback-late-relay";
        const DESCRIPTOR: &str = r#"{"environmentId":"loopback-late-relay","label":"Fixture","capabilities":{"accessTokenRenewal":true}}"#;
        let direct = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tunnel = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay_url = format!("http://{}", tunnel.local_addr().unwrap());
        let ws_url = format!("ws://{}", tunnel.local_addr().unwrap());
        let account = cloud::Cloud::new(Arc::new(TestAccount), &relay_url);
        let key = Arc::new(crate::dpop::DpopKey::generate().unwrap());
        let access = RouteAccess {
            account: &account,
            relay: RelayClient::new(&relay_url, key.clone()),
            key,
        };
        let store: Arc<dyn CredentialStore> = Arc::new(MemoryStore::default());
        let mut saved = StoredCredential {
            environment_id: ID.into(),
            label: "Fixture".into(),
            http_base: format!("http://{}", direct.local_addr().unwrap()),
            token: String::new(),
            saved_at_ms: 0,
            expires_at_ms: None,
            dpop: Some(StoredDpop {
                access_token: "first".into(),
                expires_at_ms: None,
                ws_base: None,
                connection_method: "direct".into(),
            }),
        };
        store.save(&saved).unwrap();
        environment_prefs::set_route_hidden(ID, "relay", true);
        let (status, events) = async_channel::unbounded();
        let target = Target {
            id: ID.into(),
            label: saved.label.clone(),
            saved: Some(saved.clone()),
        };
        let follower = follow_with(store.clone(), target, status, access);
        let exercise = async {
            reply(&direct, "GET /.well-known/t3/environment ", DESCRIPTOR).await;
            let mut initial = accept_session(&direct, &events, "authorization: DPoP first").await;
            account.restore().await;
            set_connect_environment_for_test(RelayEnvironment {
                environment_id: ID.into(),
                label: "Fixture".into(),
                endpoint: crate::relay::ManagedEndpoint {
                    http_base_url: relay_url.clone(),
                    ws_base_url: ws_url.clone(),
                    provider_kind: None,
                },
            });
            assert!(!has_relay_fallback(ID, true));
            environment_prefs::set_route_hidden(ID, "relay", false);
            initial.close(None).await.unwrap();
            let grant = serde_json::json!({
                "environmentId": ID,
                "endpoint": {"httpBaseUrl":relay_url,"wsBaseUrl":ws_url},
                "credential":"fixture",
                "expiresAt":"2099-01-01T00:00:00Z",
            })
            .to_string();
            let relay_session = async {
                reply(&tunnel, "POST /v1/client/sessions/", r#"{"jwt":"fixture"}"#).await;
                reply(
                    &tunnel,
                    "POST /v1/client/dpop-token ",
                    r#"{"access_token":"fixture","expires_in":3600,"scope":"environment:connect"}"#,
                )
                .await;
                reply(
                    &tunnel,
                    "POST /v1/environments/loopback-late-relay/connect ",
                    &grant,
                )
                .await;
                reply(&tunnel, "GET /.well-known/t3/environment ", DESCRIPTOR).await;
                reply(
                    &tunnel,
                    "POST /oauth/token ",
                    r#"{"access_token":"relay","expires_in":3600}"#,
                )
                .await;
                accept_session(&tunnel, &events, "authorization: DPoP relay").await
            };
            let _relay_socket = tokio::select! {
                session = relay_session => session,
                _ = direct.accept() => panic!("the lost direct route was retried before the restored relay"),
            };
            assert_eq!(environment_state::get(ID).unwrap().via, Some(Via::Relay));
            assert_eq!(store.load(ID).unwrap().as_ref(), Some(&saved));

            // Pair directly completed while the relay was already serving requests.
            saved.dpop.as_mut().unwrap().expires_at_ms = Some(0);
            store.save(&saved).unwrap();
            crate::credentials::mark_credential_changed(ID);
            connection::reconnect(ID);
            reply(&direct, "GET /.well-known/t3/environment ", DESCRIPTOR).await;
            reply(
                &direct,
                "POST /oauth/token ",
                r#"{"access_token":"renewed","expires_in":3600}"#,
            )
            .await;
            let mut direct_socket =
                accept_session(&direct, &events, "authorization: DPoP renewed").await;
            assert_eq!(environment_state::get(ID).unwrap().via, Some(Via::Direct));
            let renewed = store.load(ID).unwrap().unwrap();
            assert_eq!(renewed.http_base, saved.http_base);
            assert!(
                renewed
                    .expires_at_ms
                    .is_some_and(|expiry| expiry > auth::now_ms())
            );
            let session = renewed.dpop.as_ref().unwrap();
            assert_eq!(session.expires_at_ms, renewed.expires_at_ms);
            assert!(session.access_token == "renewed");
            // Removing the environment must also cancel a fallback that is still opening.
            direct_socket.close(None).await.unwrap();
            let (mut pending, _) = tunnel.accept().await.unwrap();
            assert!(read_http_request(&mut pending).await.starts_with("POST "));
            environment_state::remove(ID);
            use tokio::io::AsyncReadExt;
            let mut byte = [0];
            assert_eq!(pending.read(&mut byte).await.unwrap(), 0);
        };
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            tokio::join!(follower, exercise);
        })
        .await
        .expect("the direct and relay handshakes finished");
        remove_connect_environment_for_test(ID);
        environment_prefs::forget(ID);
    }

    #[test]
    fn relay_discovery_updates_an_already_followed_direct_environment() {
        let id = "late-relay-listing";
        environment_prefs::forget(id);
        let mut state = EnvState::new(id.into(), "Saved machine".into());
        state.saved = true;
        state.direct_url = Some("https://direct.example.test".into());
        environment_state::put(state);

        let previous = connect_discovery_snapshot();
        assert!(!has_relay_fallback(id, true));
        let mut inventory = previous.as_ref().clone();
        inventory.push(RelayEnvironment {
            environment_id: id.into(),
            label: "Saved machine".into(),
            endpoint: crate::relay::ManagedEndpoint {
                http_base_url: "https://relay.example.test".into(),
                ws_base_url: "wss://relay.example.test".into(),
                provider_kind: None,
            },
        });
        publish_connect_discovery(inventory);

        assert!(has_relay_fallback(id, true));
        assert!(!has_relay_fallback(id, false));
        let state = environment_state::get(id).expect("existing follower");
        assert_eq!(
            state.relay_url.as_deref(),
            Some("https://relay.example.test")
        );
        assert_eq!(
            state.direct_url.as_deref(),
            Some("https://direct.example.test")
        );
        environment_prefs::set_route_hidden(id, Route::Relay.id(), true);
        assert!(!has_relay_fallback(id, true));

        publish_connect_discovery(previous.as_ref().clone());
        let state = environment_state::get(id).expect("existing follower");
        assert!(state.relay_url.is_none());
        assert!(!state.relay_listed);
        environment_prefs::forget(id);
        environment_state::remove(id);
    }

    #[test]
    fn startup_keeps_a_refused_direct_route_without_relay_or_credentials() {
        let mut prefs = environment_prefs::Prefs::default();
        prefs
            .direct_urls
            .insert("a".into(), "https://a.example".into());
        prefs
            .refused_routes
            .insert("a".into(), ["direct".to_owned()].into());
        prefs
            .direct_urls
            .insert("b".into(), "https://b.example".into());
        let targets = follow_targets(Vec::new(), Vec::new(), &prefs);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id, "a");
        assert!(targets[0].saved.is_none());

        let stale = StoredCredential {
            environment_id: "a".into(),
            label: "A".into(),
            http_base: "https://a.example".into(),
            token: String::new(),
            saved_at_ms: 0,
            expires_at_ms: None,
            dpop: None,
        };
        let targets = follow_targets(vec![stale], Vec::new(), &prefs);
        assert_eq!(targets.len(), 1);
        assert!(targets[0].saved.is_none());
    }

    #[test]
    fn only_a_host_authentication_refusal_is_remembered() {
        let id = "refusal-persistence";
        environment_prefs::forget(id);

        let mut offline = Failure::new(Reason::Network, "offline");
        offline.hop = Some(Hop::Tunnel);
        persist_route_refusal(id, "direct", &offline);
        assert!(!environment_prefs::load().route_refused(id, "direct"));

        let mut signed_out = Failure::new(Reason::Authentication, "signed out of T3 Connect");
        signed_out.hop = Some(Hop::Relay);
        persist_route_refusal(id, "relay", &signed_out);
        assert!(!environment_prefs::load().route_refused(id, "relay"));

        let mut refused = Failure::new(Reason::Authentication, "the saved pairing was rejected");
        refused.hop = Some(Hop::Tunnel);
        persist_route_refusal(id, "relay", &refused);
        assert!(environment_prefs::load().route_refused(id, "relay"));

        environment_prefs::forget(id);
    }
}
