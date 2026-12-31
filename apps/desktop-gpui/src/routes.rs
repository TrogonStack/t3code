//! Which ways to reach an environment, in order, mirroring `packages/client-runtime`'s
//! `connection/resolver.ts`: the direct endpoint first (a saved session, 3 s to answer), the T3
//! Connect relay as the fallback for an environment the relay lists while signed in.

use std::collections::BTreeSet;
use std::time::Duration;

/// How long the direct route gets before the relay is tried, as in the resolver.
pub const DIRECT_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Direct,
    Relay,
}

impl Route {
    /// The stable id used by the saved route order.
    pub fn id(self) -> &'static str {
        match self {
            Route::Direct => "direct",
            Route::Relay => "relay",
        }
    }
}

pub fn select(saved_direct: bool, relay_listed: bool, signed_in: bool) -> Vec<Route> {
    let mut routes = Vec::new();
    if saved_direct {
        routes.push(Route::Direct);
    }
    if relay_listed && signed_in {
        routes.push(Route::Relay);
    }
    routes
}

/// `select` with the user's saved order and removed routes. Unknown ids in the order are
/// ignored; a route missing from it keeps its default place.
pub fn select_with_prefs(
    saved_direct: bool,
    relay_listed: bool,
    signed_in: bool,
    order: &[String],
    hidden: &BTreeSet<String>,
) -> Vec<Route> {
    let available = select(saved_direct, relay_listed, signed_in);
    let mut routes: Vec<Route> = order
        .iter()
        .filter_map(|id| available.iter().copied().find(|route| route.id() == id))
        .collect();
    for route in available {
        if !routes.contains(&route) {
            routes.push(route);
        }
    }
    routes.retain(|route| !hidden.contains(route.id()));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_pairing_is_tried_direct_before_the_relay() {
        assert_eq!(select(true, true, true), [Route::Direct, Route::Relay]);
    }

    #[test]
    fn a_relay_only_environment_needs_the_account() {
        assert_eq!(select(false, true, true), [Route::Relay]);
        assert_eq!(select(false, true, false), []);
    }

    #[test]
    fn a_saved_pairing_stays_direct_when_signed_out() {
        assert_eq!(select(true, true, false), [Route::Direct]);
        assert_eq!(select(true, false, true), [Route::Direct]);
    }

    #[test]
    fn saved_order_and_hidden_routes_apply_without_losing_the_other_route() {
        let order = vec!["relay".to_owned(), "direct".to_owned()];
        assert_eq!(
            select_with_prefs(true, true, true, &order, &BTreeSet::new()),
            [Route::Relay, Route::Direct]
        );
        let hidden = BTreeSet::from(["direct".to_owned()]);
        assert_eq!(
            select_with_prefs(true, true, true, &order, &hidden),
            [Route::Relay]
        );
        let stale = vec!["gone".to_owned()];
        assert_eq!(
            select_with_prefs(true, true, true, &stale, &BTreeSet::new()),
            [Route::Direct, Route::Relay]
        );
    }
}
