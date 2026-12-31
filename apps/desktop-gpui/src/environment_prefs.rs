//! What this device remembers per saved environment beyond its pairing: whether it is switched
//! off (`savedEnvironmentRegistry` `enabled`), its pin, the pull request sharing permission
//! (`pullRequestRoutingPermissions`), and the route order and routes the user removed. Kept in
//! `environment-prefs.json` beside `client-settings.json`.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use tokio::sync::watch;

/// A direct address the environment advertised while this app was connected through T3 Connect.
/// Kept so the route row and its provenance survive a restart.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LearnedRoute {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub network: Option<String>,
    /// Learned through the T3 Connect session, so a code can be minted for direct pairing.
    #[serde(default)]
    pub relay_learned: bool,
}

/// `PullRequestRoutingPermission` ("off" is the absence of an entry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharing {
    Off,
    Read,
    ReadWrite,
}

impl Sharing {
    pub const ALL: [Self; 3] = [Self::Off, Self::Read, Self::ReadWrite];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Read => "Read PRs",
            Self::ReadWrite => "Read and act",
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Read => "read",
            Self::ReadWrite => "read-write",
        }
    }

    fn from_wire(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.wire() == text)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefs {
    pub disabled: BTreeSet<String>,
    pub pinned: BTreeSet<String>,
    pub sharing: BTreeMap<String, Sharing>,
    /// The saved route order of each environment, by route id (`routes.ts` order).
    pub route_order: BTreeMap<String, Vec<String>>,
    /// Routes the user removed while another route kept the environment usable.
    pub hidden_routes: BTreeMap<String, BTreeSet<String>>,
    /// Addresses learned through a live route, in the server's advertised order.
    pub learned_routes: BTreeMap<String, Vec<LearnedRoute>>,
    /// Routes paired with a code minted over T3 Connect.
    pub paired_direct: BTreeMap<String, BTreeSet<String>>,
    /// The saved direct address of each environment. Kept after the pairing is forgotten so a
    /// refused route stays visible and can be paired again; never credential material.
    pub direct_urls: BTreeMap<String, String>,
    /// Routes whose host refused this device's sign-in, by environment id.
    pub refused_routes: BTreeMap<String, BTreeSet<String>>,
    /// The preferred advertised endpoint in Sharing & access, per environment.
    pub default_advertised_endpoints: BTreeMap<String, String>,
    pub dismissed_database_notices: BTreeSet<String>,
}

impl Prefs {
    pub fn enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id)
    }

    pub fn pinned(&self, id: &str) -> bool {
        self.pinned.contains(id)
    }

    pub fn sharing_of(&self, id: &str) -> Sharing {
        self.sharing.get(id).copied().unwrap_or(Sharing::Off)
    }

    pub fn route_order(&self, id: &str) -> Vec<String> {
        self.route_order.get(id).cloned().unwrap_or_default()
    }

    pub fn route_visible(&self, id: &str, route: &str) -> bool {
        !self
            .hidden_routes
            .get(id)
            .is_some_and(|hidden| hidden.contains(route))
    }

    pub fn learned_routes(&self, id: &str) -> Vec<LearnedRoute> {
        self.learned_routes.get(id).cloned().unwrap_or_default()
    }

    pub fn paired_direct(&self, id: &str, route: &str) -> bool {
        self.paired_direct
            .get(id)
            .is_some_and(|routes| routes.contains(route))
    }

    pub fn direct_url(&self, id: &str) -> Option<&str> {
        self.direct_urls.get(id).map(String::as_str)
    }

    pub fn refused_routes(&self, id: &str) -> BTreeSet<String> {
        self.refused_routes.get(id).cloned().unwrap_or_default()
    }

    pub fn route_refused(&self, id: &str, route: &str) -> bool {
        self.refused_routes
            .get(id)
            .is_some_and(|routes| routes.contains(route))
    }

    pub fn default_advertised_endpoint(&self, id: &str) -> Option<&str> {
        self.default_advertised_endpoints
            .get(id)
            .map(String::as_str)
    }

    fn clear_refusal(&mut self, id: &str, route: &str) {
        let empty = self.refused_routes.get_mut(id).is_some_and(|routes| {
            routes.remove(route);
            routes.is_empty()
        });
        if empty {
            self.refused_routes.remove(id);
        }
    }

    fn note_direct_route(&mut self, id: &str, url: &str) {
        self.direct_urls.insert(id.to_owned(), url.to_owned());
        self.clear_refusal(id, "direct");
    }

    pub fn parse(text: &str) -> Self {
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) else {
            return Self::default();
        };
        let read_ids = |key: &str| {
            map.get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        };
        let sharing = map
            .get("pullRequestRouting")
            .and_then(Value::as_object)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|(id, value)| {
                        let sharing = Sharing::from_wire(value.as_str()?)?;
                        (sharing != Sharing::Off).then(|| (id.clone(), sharing))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let route_order = string_arrays(&map, "routeOrder");
        let hidden_routes = string_set_map(&map, "hiddenRoutes");
        let learned_routes = map
            .get("learnedRoutes")
            .and_then(Value::as_object)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|(id, value)| {
                        let routes: Vec<LearnedRoute> = value
                            .as_array()?
                            .iter()
                            .filter_map(|route| serde_json::from_value(route.clone()).ok())
                            .collect();
                        (!routes.is_empty()).then(|| (id.clone(), routes))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let paired_direct = map
            .get("pairedDirect")
            .and_then(Value::as_object)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|(id, value)| {
                        let routes: BTreeSet<String> = value
                            .as_array()?
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect();
                        (!routes.is_empty()).then(|| (id.clone(), routes))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let direct_urls = string_map(&map, "directUrls")
            .into_iter()
            .filter_map(|(id, url)| direct_origin(&url).map(|origin| (id, origin)))
            .collect();
        let refused_routes = string_set_map(&map, "refusedRoutes");
        let default_advertised_endpoints = string_map(&map, "defaultAdvertisedEndpoints");
        Self {
            disabled: read_ids("disabled"),
            pinned: read_ids("pinned"),
            sharing,
            route_order,
            hidden_routes,
            learned_routes,
            paired_direct,
            direct_urls,
            refused_routes,
            default_advertised_endpoints,
            dismissed_database_notices: read_ids("dismissedDatabaseNotices"),
        }
    }

    pub fn to_json(&self) -> String {
        let routing: Map<String, Value> = self
            .sharing
            .iter()
            .map(|(id, sharing)| (id.clone(), json!(sharing.wire())))
            .collect();
        let order: Map<String, Value> = self
            .route_order
            .iter()
            .map(|(id, order)| (id.clone(), json!(order)))
            .collect();
        let hidden: Map<String, Value> = self
            .hidden_routes
            .iter()
            .map(|(id, routes)| (id.clone(), json!(routes)))
            .collect();
        let learned: Map<String, Value> = self
            .learned_routes
            .iter()
            .map(|(id, routes)| (id.clone(), json!(routes)))
            .collect();
        let paired: Map<String, Value> = self
            .paired_direct
            .iter()
            .map(|(id, routes)| (id.clone(), json!(routes)))
            .collect();
        let refused: Map<String, Value> = self
            .refused_routes
            .iter()
            .map(|(id, routes)| (id.clone(), json!(routes)))
            .collect();
        json!({
            "disabled": self.disabled,
            "pinned": self.pinned,
            "pullRequestRouting": routing,
            "routeOrder": order,
            "hiddenRoutes": hidden,
            "learnedRoutes": learned,
            "pairedDirect": paired,
            "directUrls": self.direct_urls,
            "refusedRoutes": refused,
            "defaultAdvertisedEndpoints": self.default_advertised_endpoints,
            "dismissedDatabaseNotices": self.dismissed_database_notices,
        })
        .to_string()
    }
}

fn string_arrays(map: &Map<String, Value>, key: &str) -> BTreeMap<String, Vec<String>> {
    map.get(key)
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(id, value)| {
                    let values: Vec<String> = value
                        .as_array()?
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                    (!values.is_empty()).then(|| (id.clone(), values))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn string_map(map: &Map<String, Value>, key: &str) -> BTreeMap<String, String> {
    map.get(key)
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(id, value)| {
                    let value = value.as_str()?;
                    (!value.is_empty()).then(|| (id.clone(), value.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn string_set_map(map: &Map<String, Value>, key: &str) -> BTreeMap<String, BTreeSet<String>> {
    map.get(key)
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(id, value)| {
                    let values: BTreeSet<String> = value
                        .as_array()?
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                    (!values.is_empty()).then(|| (id.clone(), values))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn path() -> Option<PathBuf> {
    if crate::client_storage::memory_only() {
        return None;
    }
    crate::settings::DeviceSettings::path()?
        .parent()
        .map(|dir| dir.join("environment-prefs.json"))
}

fn cache() -> &'static Mutex<Option<Prefs>> {
    static CACHE: OnceLock<Mutex<Option<Prefs>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn read() -> Prefs {
    path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| Prefs::parse(&text))
        .unwrap_or_default()
}

pub fn load() -> Prefs {
    let Ok(mut cached) = cache().lock() else {
        return Prefs::default();
    };
    cached.get_or_insert_with(read).clone()
}

pub fn update(edit: impl FnOnce(&mut Prefs)) {
    let Ok(mut cached) = cache().lock() else {
        return;
    };
    let prefs = cached.get_or_insert_with(read);
    edit(prefs);
    if let Some(path) = path() {
        let _ = std::fs::write(path, prefs.to_json());
    }
    drop(cached);
    changes().send_modify(|version| *version += 1);
}

pub fn subscribe() -> watch::Receiver<u64> {
    changes().subscribe()
}

fn changes() -> &'static watch::Sender<u64> {
    static CHANGES: OnceLock<watch::Sender<u64>> = OnceLock::new();
    CHANGES.get_or_init(|| watch::channel(0).0)
}

pub fn set_enabled(id: &str, enabled: bool) {
    update(|prefs| {
        if enabled {
            prefs.disabled.remove(id);
        } else {
            prefs.disabled.insert(id.to_owned());
        }
    });
}

pub fn set_pinned(id: &str, pinned: bool) {
    update(|prefs| {
        if pinned {
            prefs.pinned.insert(id.to_owned());
        } else {
            prefs.pinned.remove(id);
        }
    });
}

pub fn set_route_order(id: &str, order: Vec<String>) {
    update(|prefs| {
        if order.is_empty() {
            prefs.route_order.remove(id);
        } else {
            prefs.route_order.insert(id.to_owned(), order);
        }
    });
}

pub fn set_route_hidden(id: &str, route: &str, hidden: bool) {
    update(|prefs| {
        let routes = prefs.hidden_routes.entry(id.to_owned()).or_default();
        if hidden {
            routes.insert(route.to_owned());
        } else {
            routes.remove(route);
        }
        if routes.is_empty() {
            prefs.hidden_routes.remove(id);
        }
    });
}

pub fn set_learned_routes(id: &str, routes: Vec<LearnedRoute>) {
    update(|prefs| {
        if routes.is_empty() {
            prefs.learned_routes.remove(id);
        } else {
            prefs.learned_routes.insert(id.to_owned(), routes);
        }
    });
}

fn direct_origin(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host().is_some())
        .then(|| url.origin().ascii_serialization())
}

pub fn set_route_refused(id: &str, route: &str, refused: bool) {
    if load().route_refused(id, route) == refused {
        return;
    }
    update(|prefs| {
        if refused && prefs.route_visible(id, route) {
            prefs
                .refused_routes
                .entry(id.to_owned())
                .or_default()
                .insert(route.to_owned());
        } else {
            prefs.clear_refusal(id, route);
        }
    });
}

/// Remembers a repaired direct route. A successful pairing is an intentional repair, so the
/// previous refusal no longer describes it.
pub fn remember_direct_route(id: &str, url: &str) {
    let Some(url) = direct_origin(url) else {
        return;
    };
    let current = load();
    if current.direct_url(id) == Some(url.as_str()) && !current.route_refused(id, "direct") {
        return;
    }
    update(|prefs| {
        if prefs.route_visible(id, "direct") {
            prefs.note_direct_route(id, &url);
        }
    });
}

pub fn remember_refused_direct_route(id: &str, url: &str) {
    let Some(url) = direct_origin(url) else {
        return;
    };
    update(|prefs| {
        if prefs.route_visible(id, "direct") {
            prefs.direct_urls.insert(id.to_owned(), url);
            prefs
                .refused_routes
                .entry(id.to_owned())
                .or_default()
                .insert("direct".to_owned());
        }
    });
}

pub fn remove_route(id: &str, route: &str) {
    update(|prefs| {
        prefs
            .hidden_routes
            .entry(id.to_owned())
            .or_default()
            .insert(route.to_owned());
        prefs.clear_refusal(id, route);
        if route == "direct" {
            prefs.direct_urls.remove(id);
        }
    });
}

pub fn record_direct_pairing(id: &str, learned_id: &str) {
    update(|prefs| {
        let url = prefs
            .learned_routes
            .get(id)
            .and_then(|routes| routes.iter().find(|route| route.id == learned_id))
            .and_then(|route| direct_origin(&route.url));
        match url {
            Some(url) => prefs.note_direct_route(id, &url),
            None => prefs.clear_refusal(id, "direct"),
        }
        record_paired_route(prefs, id, learned_id);
    });
}

fn record_paired_route(prefs: &mut Prefs, id: &str, learned_id: &str) {
    prefs
        .paired_direct
        .entry(id.to_owned())
        .or_default()
        .insert("direct".to_owned());
    if let Some(hidden) = prefs.hidden_routes.get_mut(id) {
        hidden.remove("direct");
    }
    if let Some(learned) = prefs.learned_routes.get_mut(id) {
        learned.retain(|route| route.id != learned_id);
    }
    prefs.clear_refusal(id, learned_id);
}

pub fn set_sharing(id: &str, sharing: Sharing) {
    update(|prefs| {
        if sharing == Sharing::Off {
            prefs.sharing.remove(id);
        } else {
            prefs.sharing.insert(id.to_owned(), sharing);
        }
    });
}

pub fn set_default_advertised_endpoint(id: &str, endpoint_key: Option<String>) {
    update(|prefs| {
        if let Some(endpoint_key) = endpoint_key.filter(|key| !key.is_empty()) {
            prefs
                .default_advertised_endpoints
                .insert(id.to_owned(), endpoint_key);
        } else {
            prefs.default_advertised_endpoints.remove(id);
        }
    });
}

/// Forgets everything kept for a removed environment.
pub fn forget(id: &str) {
    update(|prefs| {
        prefs.disabled.remove(id);
        prefs.pinned.remove(id);
        prefs.sharing.remove(id);
        prefs.route_order.remove(id);
        prefs.hidden_routes.remove(id);
        prefs.learned_routes.remove(id);
        prefs.paired_direct.remove(id);
        prefs.direct_urls.remove(id);
        prefs.refused_routes.remove(id);
        prefs.default_advertised_endpoints.remove(id);
        prefs.dismissed_database_notices.remove(id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_treats_off_as_absent() {
        let mut prefs = Prefs::default();
        prefs.disabled.insert("a".into());
        prefs.sharing.insert("b".into(), Sharing::ReadWrite);
        prefs
            .default_advertised_endpoints
            .insert("a".into(), "desktop-core:lan:http".into());
        prefs.dismissed_database_notices.insert("a".into());
        let back = Prefs::parse(&prefs.to_json());
        assert_eq!(back, prefs);
        assert!(!back.enabled("a"));
        assert!(back.enabled("b"));
        assert_eq!(
            back.default_advertised_endpoint("a"),
            Some("desktop-core:lan:http")
        );
        assert_eq!(back.sharing_of("zzz"), Sharing::Off);
        let parsed = Prefs::parse(r#"{"pullRequestRouting":{"x":"off","y":"read","z":"bogus"}}"#);
        assert_eq!(parsed.sharing.len(), 1);
        assert_eq!(parsed.sharing_of("y"), Sharing::Read);
    }

    #[test]
    fn garbage_reads_as_defaults() {
        assert_eq!(Prefs::parse("nope"), Prefs::default());
        assert_eq!(Prefs::parse("[]"), Prefs::default());
    }

    #[test]
    fn pins_and_route_mutations_round_trip() {
        let mut prefs = Prefs::default();
        prefs.pinned.insert("a".into());
        prefs
            .route_order
            .insert("a".into(), vec!["relay".to_owned(), "direct".to_owned()]);
        prefs
            .hidden_routes
            .insert("a".into(), BTreeSet::from(["direct".to_owned()]));
        let back = Prefs::parse(&prefs.to_json());
        assert_eq!(back, prefs);
        assert!(back.pinned("a"));
        assert!(!back.route_visible("a", "direct"));
        assert!(back.route_visible("a", "relay"));
        assert_eq!(back.route_order("a"), ["relay", "direct"]);
    }

    #[test]
    fn learned_and_paired_routes_round_trip() {
        let mut prefs = Prefs::default();
        prefs.learned_routes.insert(
            "a".into(),
            vec![LearnedRoute {
                id: "learned:a:https://box.example".into(),
                url: "https://box.example/".into(),
                network: Some("tailscale".into()),
                relay_learned: true,
            }],
        );
        prefs
            .paired_direct
            .insert("a".into(), BTreeSet::from(["direct".to_owned()]));
        let back = Prefs::parse(&prefs.to_json());
        assert_eq!(back, prefs);
        assert_eq!(back.learned_routes("a").len(), 1);
        assert!(back.paired_direct("a", "direct"));
        assert!(!back.paired_direct("a", "relay"));
    }

    #[test]
    fn refused_direct_routes_round_trip_per_environment() {
        let mut prefs = Prefs::default();
        prefs
            .direct_urls
            .insert("a".into(), "https://a.example".into());
        prefs
            .direct_urls
            .insert("b".into(), "https://b.example".into());
        prefs
            .refused_routes
            .insert("a".into(), BTreeSet::from(["direct".to_owned()]));
        let back = Prefs::parse(&prefs.to_json());
        assert_eq!(back, prefs);
        assert_eq!(back.direct_url("a"), Some("https://a.example"));
        assert_eq!(back.direct_url("b"), Some("https://b.example"));
        assert!(back.route_refused("a", "direct"));
        assert!(!back.route_refused("b", "direct"));
        assert_eq!(
            back.refused_routes("a"),
            BTreeSet::from(["direct".to_owned()])
        );
        assert!(back.refused_routes("b").is_empty());
    }

    #[test]
    fn pairing_repairs_a_refused_direct_route() {
        let id = "prefs-repair-direct";
        forget(id);
        remember_direct_route(id, "https://old.example");
        set_route_refused(id, "direct", true);
        set_learned_routes(
            id,
            vec![LearnedRoute {
                id: "learned:prefs-repair-direct:https://new.example".into(),
                url: "https://new.example/".into(),
                network: None,
                relay_learned: true,
            }],
        );
        record_direct_pairing(id, "learned:prefs-repair-direct:https://new.example");
        let prefs = load();
        assert_eq!(prefs.direct_url(id), Some("https://new.example"));
        assert!(!prefs.route_refused(id, "direct"));
        assert!(prefs.paired_direct(id, "direct"));
        forget(id);
    }

    #[test]
    fn updates_wake_subscribers() {
        let mut changes = subscribe();
        let before = *changes.borrow();
        set_pinned("prefs-wake-test", true);
        assert!(changes.has_changed().is_ok_and(|changed| changed));
        assert_ne!(*changes.borrow_and_update(), before);
    }
}
