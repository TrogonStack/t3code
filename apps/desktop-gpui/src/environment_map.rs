//! The Environments map model (`EnvironmentsMap.tsx`): every machine this app knows, the routes
//! it has to each one, and the details a selected machine shows. The panel only draws this.

use crate::environment_prefs::Prefs;
use crate::environment_presentation::{self, RouteRow, Tone};
use crate::environment_state::EnvState;
use crate::projects::MachineKind;
use crate::relay::RelayEnvironment;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Environment,
    /// On the account's T3 Connect inventory but not added to this app.
    Connect,
    /// Known only through another machine's peer link.
    Linked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapNode {
    pub id: String,
    pub label: String,
    pub kind: NodeKind,
    pub machine: MachineKind,
    pub status: String,
    pub tone: Tone,
    pub enabled: bool,
    pub routes: Vec<RouteRow>,
    /// Where a Connect or link-only machine can be paired.
    pub address: Option<String>,
    /// The machines whose links named this one.
    pub linked_from: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedMachine {
    pub environment_id: String,
    pub label: String,
    pub urls: Vec<String>,
    pub from_label: String,
}

pub fn build(
    environments: &[EnvState],
    prefs: &Prefs,
    connect: &[RelayEnvironment],
    linked: &[LinkedMachine],
) -> Vec<MapNode> {
    let known: std::collections::BTreeSet<&str> = environments
        .iter()
        .map(|environment| environment.id.as_str())
        .collect();
    let mut nodes: Vec<MapNode> = environments
        .iter()
        .map(|environment| {
            let enabled = prefs.enabled(&environment.id);
            let (status, tone) = environment_presentation::status(environment, enabled);
            MapNode {
                id: environment.id.clone(),
                label: environment.label.clone(),
                kind: NodeKind::Environment,
                machine: environment.machine,
                status,
                tone,
                enabled,
                routes: environment_presentation::routes_with_prefs(environment, prefs),
                address: None,
                linked_from: Vec::new(),
            }
        })
        .collect();
    let mut seen_connect = std::collections::BTreeSet::new();
    for machine in connect {
        if known.contains(machine.environment_id.as_str()) {
            continue;
        }
        if !seen_connect.insert(machine.environment_id.as_str()) {
            continue;
        }
        nodes.push(MapNode {
            id: machine.environment_id.clone(),
            label: machine.label.clone(),
            kind: NodeKind::Connect,
            machine: MachineKind::Server,
            status: "Not added \u{b7} T3 Connect".into(),
            tone: Tone::Muted,
            enabled: false,
            routes: Vec::new(),
            address: Some(machine.endpoint.http_base_url.clone()),
            linked_from: Vec::new(),
        });
    }
    let connect_ids: std::collections::BTreeSet<&str> = connect
        .iter()
        .map(|machine| machine.environment_id.as_str())
        .collect();
    for machine in linked {
        if known.contains(machine.environment_id.as_str())
            || connect_ids.contains(machine.environment_id.as_str())
        {
            continue;
        }
        if let Some(existing) = nodes
            .iter_mut()
            .find(|node| node.id == machine.environment_id)
        {
            if !existing.linked_from.contains(&machine.from_label) {
                existing.linked_from.push(machine.from_label.clone());
            }
            continue;
        }
        nodes.push(MapNode {
            id: machine.environment_id.clone(),
            label: machine.label.clone(),
            kind: NodeKind::Linked,
            machine: MachineKind::Server,
            status: "Known only through a link".into(),
            tone: Tone::Muted,
            enabled: false,
            routes: Vec::new(),
            address: machine.urls.first().cloned(),
            linked_from: vec![machine.from_label.clone()],
        });
    }
    nodes
}

/// The node a click selected, or the first environment when it disappeared.
pub fn selection<'a>(nodes: &'a [MapNode], selected: Option<&str>) -> Option<&'a MapNode> {
    selected
        .and_then(|id| nodes.iter().find(|node| node.id == id))
        .or_else(|| nodes.first())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment_prefs::LearnedRoute;
    use crate::environment_state::Phase;

    fn env(id: &str, label: &str) -> EnvState {
        let mut state = EnvState::new(id.into(), label.into());
        state.url = format!("http://{id}.example:3773");
        state.saved = true;
        state.phase = Phase::Connected;
        state
    }

    fn relay(id: &str, label: &str) -> RelayEnvironment {
        RelayEnvironment {
            environment_id: id.into(),
            label: label.into(),
            endpoint: crate::relay::ManagedEndpoint {
                http_base_url: format!("https://{id}.relay.example"),
                ws_base_url: format!("wss://{id}.relay.example"),
                provider_kind: None,
            },
        }
    }

    #[test]
    fn a_connect_machine_already_saved_is_not_drawn_twice() {
        let environments = vec![env("saved", "Saved")];
        let connect = vec![
            relay("saved", "Saved"),
            relay("cloud", "Cloud"),
            relay("cloud", "Cloud"),
        ];
        let nodes = build(&environments, &Prefs::default(), &connect, &[]);
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[1].id, "cloud");
        assert_eq!(nodes[1].kind, NodeKind::Connect);
        assert_eq!(
            nodes[1].address.as_deref(),
            Some("https://cloud.relay.example")
        );
    }

    #[test]
    fn link_only_machines_name_the_machine_that_knows_them() {
        let linked = vec![LinkedMachine {
            environment_id: "target".into(),
            label: "Target".into(),
            urls: vec!["https://target.example".into()],
            from_label: "Host".into(),
        }];
        let nodes = build(&[], &Prefs::default(), &[], &linked);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].kind, NodeKind::Linked);
        assert_eq!(nodes[0].linked_from, vec!["Host".to_owned()]);
        assert_eq!(nodes[0].address.as_deref(), Some("https://target.example"));
    }

    #[test]
    fn learned_routes_keep_their_provenance_in_the_map() {
        let mut prefs = Prefs::default();
        prefs.learned_routes.insert(
            "saved".into(),
            vec![LearnedRoute {
                id: "learned:saved:https://saved.example".into(),
                url: "https://saved.example/".into(),
                network: None,
                relay_learned: true,
            }],
        );
        let nodes = build(&[env("saved", "Saved")], &prefs, &[], &[]);
        let route = nodes[0]
            .routes
            .iter()
            .find(|route| route.learned)
            .expect("learned route");
        assert_eq!(route.provenance_label(), Some("found automatically"));
        assert!(route.relay_learned);
    }
}
