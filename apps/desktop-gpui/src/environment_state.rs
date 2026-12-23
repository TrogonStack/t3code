//! Where each other environment stands right now (`SupervisorConnectionState` on the web), so
//! Settings > Environments can show it. `environments::follow` writes it; the panel reads
//! `snapshot()` and wakes on `subscribe()`.

use crate::connection_diagnosis::{Failure, Hop, Reason, Via};
use crate::environment_prefs::Prefs;
use crate::permissions::PermissionState;
use crate::projects::MachineKind;
use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};
use tokio::sync::watch;

/// `ConnectionPhase` of `presentConnectionState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Available,
    Offline,
    Connecting,
    Reconnecting,
    Connected,
    Error,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvState {
    pub id: String,
    pub label: String,
    /// The http base this app reaches it at (`displayUrl`).
    pub url: String,
    /// The saved direct pairing's address, independent of the route that is live.
    pub direct_url: Option<String>,
    /// `server.getConfig.directEndpoints`, in the server's advertised order.
    pub direct_endpoints: Vec<String>,
    /// The resolved icon: the server's `environmentIcon` setting, else the detected machine.
    pub machine: MachineKind,
    /// `platform.machine` from the environment descriptor, when it reports one.
    pub detected_machine: Option<MachineKind>,
    /// The descriptor's `capabilities.environmentName`.
    pub environment_name: bool,
    /// The descriptor's `capabilities.environmentIcon`.
    pub environment_icon: bool,
    /// The host can bind a pairing code to this device's key and renew the session.
    pub direct_pairing: bool,
    pub phase: Phase,
    pub failure: Option<Failure>,
    /// Routes in this environment whose host refused this device's sign-in.
    pub refused_route_ids: BTreeSet<String>,
    pub attempt: u32,
    pub retry_at_ms: Option<u64>,
    /// The route the live connection uses.
    pub via: Option<Via>,
    /// A pairing saved on this device (the direct route).
    pub saved: bool,
    /// T3 Connect lists it for the signed-in account (the relay route).
    pub relay_listed: bool,
    /// The T3 Connect endpoint's http base, when it lists this environment.
    pub relay_url: Option<String>,
    pub server_version: Option<String>,
    pub offers_peer_links: bool,
    /// The live session's effective permissions; `Unknown` until it answers.
    pub permission: PermissionState,
    /// The socket lifetime `permission` belongs to.
    pub permission_generation: u64,
}

impl EnvState {
    pub fn new(id: String, label: String) -> Self {
        Self {
            id,
            label,
            url: String::new(),
            direct_url: None,
            direct_endpoints: Vec::new(),
            machine: MachineKind::Server,
            detected_machine: None,
            environment_name: false,
            environment_icon: false,
            direct_pairing: false,
            phase: Phase::Connecting,
            failure: None,
            refused_route_ids: BTreeSet::new(),
            attempt: 0,
            retry_at_ms: None,
            via: None,
            saved: false,
            relay_listed: false,
            relay_url: None,
            server_version: None,
            offers_peer_links: false,
            permission: PermissionState::Unknown,
            permission_generation: 0,
        }
    }

    pub fn note_route_connected(&mut self, route: &str) {
        self.refused_route_ids.remove(route);
    }

    pub fn note_route_failure(&mut self, route: &str, failure: &Failure) {
        if failure.reason == Reason::Authentication {
            self.refused_route_ids.insert(route.to_owned());
        }
    }

    /// Restores the device-local route metadata a restart needs. The credential is authoritative
    /// for the direct address; the saved metadata only fills in what a discarded credential used
    /// to show. A refused direct route stays unattempted until it is paired again.
    pub fn restore_routes(&mut self, prefs: &Prefs) {
        if self.direct_url.is_none() {
            self.direct_url = prefs.direct_url(&self.id).map(str::to_owned);
        }
        self.refused_route_ids = prefs.refused_routes(&self.id);
        if !self.saved && self.refused_route_ids.contains("direct") {
            self.phase = Phase::Error;
            let mut failure =
                Failure::new(Reason::Authentication, "the saved pairing was rejected");
            failure.hop = Some(Hop::Server);
            failure.via = Some(Via::Direct);
            self.failure = Some(failure);
        }
    }
}

struct Registry {
    entries: Mutex<Vec<EnvState>>,
    version: watch::Sender<u64>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| Registry {
        entries: Mutex::default(),
        version: watch::channel(0).0,
    })
}

fn changed() {
    registry().version.send_modify(|version| *version += 1);
}

pub fn subscribe() -> watch::Receiver<u64> {
    registry().version.subscribe()
}

pub fn snapshot() -> Vec<EnvState> {
    registry()
        .entries
        .lock()
        .map(|entries| entries.clone())
        .unwrap_or_default()
}

pub fn get(id: &str) -> Option<EnvState> {
    snapshot().into_iter().find(|entry| entry.id == id)
}

/// Adds or replaces an entry, keeping the order of the first insert.
pub fn put(state: EnvState) {
    if let Ok(mut entries) = registry().entries.lock() {
        match entries.iter_mut().find(|entry| entry.id == state.id) {
            Some(entry) => *entry = state,
            None => entries.push(state),
        }
    }
    changed();
}

/// Edits an entry; wakes listeners only when something differs.
pub fn update(id: &str, edit: impl FnOnce(&mut EnvState)) {
    let differs = registry().entries.lock().is_ok_and(|mut entries| {
        let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        let before = entry.clone();
        edit(entry);
        *entry != before
    });
    if differs {
        changed();
    }
}

pub fn remove(id: &str) {
    if let Ok(mut entries) = registry().entries.lock() {
        entries.retain(|entry| entry.id != id);
    }
    changed();
}

/// `presentConnectionState`'s phase for a failure that has not connected yet: the first try with
/// no failure is still "connecting".
pub fn pending_phase(attempt: u32, failure: &Option<Failure>) -> Phase {
    if attempt <= 1 && failure.is_none() {
        Phase::Connecting
    } else {
        Phase::Reconnecting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection_diagnosis::Reason;

    #[test]
    fn the_first_try_is_connecting_and_a_failed_one_reconnecting() {
        assert_eq!(pending_phase(0, &None), Phase::Connecting);
        assert_eq!(pending_phase(1, &None), Phase::Connecting);
        assert_eq!(pending_phase(2, &None), Phase::Reconnecting);
        let failure = Some(Failure::new(Reason::Network, "x"));
        assert_eq!(pending_phase(1, &failure), Phase::Reconnecting);
    }

    #[test]
    fn only_authentication_failures_refuse_their_own_route() {
        let mut state = EnvState::new("e".into(), "Mini".into());
        state.note_route_failure(
            "direct",
            &Failure::new(Reason::Authentication, "the saved pairing was rejected"),
        );
        assert!(state.refused_route_ids.contains("direct"));
        assert!(!state.refused_route_ids.contains("relay"));

        state.note_route_failure("relay", &Failure::new(Reason::Network, "offline"));
        assert!(!state.refused_route_ids.contains("relay"));

        state.note_route_connected("direct");
        assert!(state.refused_route_ids.is_empty());
    }

    #[test]
    fn restored_routes_keep_the_refused_address_without_its_credential() {
        let mut prefs = Prefs::default();
        prefs
            .direct_urls
            .insert("a".into(), "https://a.example".into());
        prefs
            .refused_routes
            .insert("a".into(), ["direct".to_owned()].into());

        let mut a = EnvState::new("a".into(), "A".into());
        a.restore_routes(&prefs);
        assert_eq!(a.direct_url.as_deref(), Some("https://a.example"));
        assert!(a.refused_route_ids.contains("direct"));
        assert!(!a.saved);
        assert_eq!(a.phase, Phase::Error);
        assert_eq!(
            a.failure.as_ref().map(|failure| failure.reason),
            Some(Reason::Authentication)
        );
        // The discarded credential is not resurrected as a dialable route.
        assert!(
            crate::routes::select_with_prefs(
                a.saved,
                false,
                false,
                &[],
                &std::collections::BTreeSet::new(),
            )
            .is_empty()
        );

        // The same route id in another environment is untouched.
        let mut b = EnvState::new("b".into(), "B".into());
        b.restore_routes(&prefs);
        assert!(b.direct_url.is_none());
        assert!(b.refused_route_ids.is_empty());
        assert_eq!(b.phase, Phase::Connecting);
    }

    #[test]
    fn a_saved_credential_keeps_its_address_over_route_metadata() {
        let mut prefs = Prefs::default();
        prefs
            .direct_urls
            .insert("a".into(), "https://old.example".into());
        let mut state = EnvState::new("a".into(), "A".into());
        state.direct_url = Some("https://saved.example".into());
        state.saved = true;
        state.restore_routes(&prefs);
        assert_eq!(state.direct_url.as_deref(), Some("https://saved.example"));
        assert_ne!(state.phase, Phase::Error);
    }

    #[test]
    fn put_keeps_order_and_update_edits_in_place() {
        put(EnvState::new("env-order-a".into(), "A".into()));
        put(EnvState::new("env-order-b".into(), "B".into()));
        update("env-order-a", |entry| entry.phase = Phase::Connected);
        let ids: Vec<_> = snapshot()
            .into_iter()
            .filter(|e| e.id.starts_with("env-order-"))
            .collect();
        assert_eq!(ids[0].id, "env-order-a");
        assert_eq!(ids[0].phase, Phase::Connected);
        remove("env-order-a");
        remove("env-order-b");
        assert!(get("env-order-a").is_none());
    }
}
