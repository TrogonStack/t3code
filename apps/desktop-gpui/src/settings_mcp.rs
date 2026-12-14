//! Settings > Sharing & access > "Use in another app (MCP)"
//! (`UseInAnotherAppDialog.tsx`, `mcpApps.ts`): the app targets, the MCP routes the selected
//! environment advertises, and the access levels an app can be approved at. The dialog only draws
//! this model and mints the approval code through the existing auth-access HTTP mutation.

use crate::permissions::PermissionState;
use crate::providers::ManagedPolicy;
use crate::settings_access::{
    self, AdvertisedEndpoint, EndpointInventory, EndpointReachability, EndpointStatus,
};
use crate::settings_links::{self, PeerLinkAccess};
use serde_json::{Value, json};

pub const MCP_APPROVAL_LABEL: &str = "App sign-in";

/// How a target receives the environment's MCP URL. `{url}` is replaced with the raw URL and
/// `{encoded_url}` with its `encodeURIComponent` form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpHandoff {
    Open {
        link: &'static str,
    },
    CopyUrl {
        link: &'static str,
    },
    CopyMessage {
        link: &'static str,
        message: &'static str,
        /// An installed app's link, with `{encoded_message}` replaced by the message.
        app_link: Option<&'static str>,
    },
    Commands {
        commands: &'static [&'static str],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct McpTarget {
    pub id: &'static str,
    pub name: &'static str,
    pub handoff: McpHandoff,
    pub steps: &'static [&'static str],
    pub note: Option<&'static str>,
    pub docs: Option<&'static str>,
}

impl McpTarget {
    /// Hosted apps run outside this machine, so they need a public HTTPS route. Command targets
    /// run where the user puts them and can use a local or private HTTPS route.
    pub fn requires_public_route(&self) -> bool {
        !matches!(self.handoff, McpHandoff::Commands { .. })
    }
}

/// `MCP_APPS`, minus entries the web keeps hidden. Logos stay a web asset; native shows the
/// target name and setup kind.
pub const TARGETS: &[McpTarget] = &[
    McpTarget {
        id: "poke",
        name: "Poke",
        handoff: McpHandoff::Open {
            link: "https://poke.com/integrations/new?name=T3%20Code&url={encoded_url}",
        },
        steps: &[
            "Open poke.com/integrations/new.",
            "Paste the URL and add the integration.",
        ],
        note: None,
        docs: Some("https://poke.com/docs/mcp-servers"),
    },
    McpTarget {
        id: "claude",
        name: "Claude",
        handoff: McpHandoff::Open {
            link: "https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=T3%20Code&connectorUrl={encoded_url}",
        },
        steps: &[
            "In Claude, open Customize, then Connectors.",
            "Choose Add custom connector and paste the URL.",
            "The Free plan allows one custom connector.",
        ],
        note: None,
        docs: Some("https://claude.com/docs/connectors/building/directory-vs-custom"),
    },
    McpTarget {
        id: "chatgpt",
        name: "ChatGPT",
        handoff: McpHandoff::CopyUrl {
            link: "https://chatgpt.com/plugins",
        },
        steps: &[
            "Open chatgpt.com/plugins on the web, then + and Add custom MCP server.",
            "Paste the URL. Choose OAuth.",
            "Create it as a plugin, then install it.",
        ],
        note: None,
        docs: Some("https://developers.openai.com/api/docs/guides/custom-mcp-server"),
    },
    McpTarget {
        id: "grok-bot",
        name: "Grok Bot",
        handoff: McpHandoff::CopyMessage {
            link: "https://x.ai/bot",
            message: "Add the MCP server {url} and connect it.",
            app_link: Some("grokbot://app/v1/prompt?text={encoded_message}"),
        },
        steps: &["Send this message to any of your Grok Bots."],
        note: Some("Shared with all your Grok Bots."),
        docs: Some("https://docs.x.ai/grok-bot/computer-and-apps"),
    },
    McpTarget {
        id: "muse",
        name: "Muse",
        handoff: McpHandoff::CopyMessage {
            link: "https://muse.ai",
            message: "Create a custom connector for the MCP server {url}.",
            app_link: None,
        },
        steps: &["Send this message to Muse."],
        note: None,
        docs: Some("https://www.meta.com/help/artificial-intelligence/1687253048996149/"),
    },
    McpTarget {
        id: "instinct",
        name: "Instinct",
        handoff: McpHandoff::CopyMessage {
            link: "https://app.instinct.com",
            message: "Connect the MCP server {url}.",
            app_link: None,
        },
        steps: &["In Instinct, open Settings, then MCP connections, if your account has it."],
        note: None,
        docs: None,
    },
    McpTarget {
        id: "openclaw",
        name: "OpenClaw",
        handoff: McpHandoff::Commands {
            commands: &[
                "openclaw gateway stop",
                "openclaw mcp add t3code --url {url} --transport streamable-http --auth oauth",
                "openclaw mcp login t3code",
                "openclaw gateway start",
            ],
        },
        steps: &[
            "Open the Control UI, then + and Plugins, and choose Add MCP server.",
            "Paste the URL, and choose Streamable HTTP and OAuth.",
            "Select Sign in for it under Settings → MCP.",
        ],
        note: None,
        docs: Some("https://docs.openclaw.ai/tools/mcp"),
    },
    McpTarget {
        id: "hermes-agent",
        name: "Hermes Agent",
        handoff: McpHandoff::Commands {
            commands: &["hermes mcp add t3code --url {url} --auth oauth --connect-timeout 315"],
        },
        steps: &[
            "Add t3code under mcp_servers in ~/.hermes/config.yaml, with the URL and auth: oauth.",
            "Run hermes mcp login t3code.",
        ],
        note: Some("On a remote host, paste the final URL back when asked."),
        docs: Some("https://hermes-agent.nousresearch.com/docs/user-guide/features/mcp"),
    },
];

pub const OTHER_STEPS: &[&str] = &["Add a remote MCP server with OAuth."];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpChoice {
    App(&'static str),
    Other,
}

impl McpChoice {
    pub fn target(&self) -> Option<&'static McpTarget> {
        match self {
            Self::App(id) => target(id),
            Self::Other => None,
        }
    }
}

pub fn target(id: &str) -> Option<&'static McpTarget> {
    TARGETS.iter().find(|target| target.id == id)
}

fn expand(template: &str, mcp_url: &str) -> String {
    let encoded = encode(mcp_url);
    template
        .replace("{encoded_url}", &encoded)
        .replace("{url}", mcp_url)
}

fn encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// The primary handoff for `target`, or `None` when its setup is a list of commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpPrimaryAction {
    Open {
        label: String,
        link: String,
        app_link: Option<String>,
        copy: Option<String>,
        copy_title: &'static str,
    },
}

pub fn primary_action(target: &McpTarget, mcp_url: &str) -> Option<McpPrimaryAction> {
    match target.handoff {
        McpHandoff::Open { link } => Some(McpPrimaryAction::Open {
            label: format!("Open in {}", target.name),
            link: expand(link, mcp_url),
            app_link: None,
            copy: None,
            copy_title: "URL copied",
        }),
        McpHandoff::CopyUrl { link } => Some(McpPrimaryAction::Open {
            label: format!("Copy URL and open {}", target.name),
            link: link.to_owned(),
            app_link: None,
            copy: Some(mcp_url.to_owned()),
            copy_title: "URL copied",
        }),
        McpHandoff::CopyMessage {
            link,
            message,
            app_link,
        } => {
            let message = expand(message, mcp_url);
            let encoded_message = encode(&message);
            Some(McpPrimaryAction::Open {
                label: format!("Copy message and open {}", target.name),
                link: link.to_owned(),
                app_link: app_link
                    .map(|template| template.replace("{encoded_message}", &encoded_message)),
                copy: Some(message),
                copy_title: "Message copied",
            })
        }
        McpHandoff::Commands { .. } => None,
    }
}

pub fn commands(target: &McpTarget, mcp_url: &str) -> Vec<String> {
    match target.handoff {
        McpHandoff::Commands { commands } => commands
            .iter()
            .map(|command| expand(command, mcp_url))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn message(target: &McpTarget, mcp_url: &str) -> Option<String> {
    match target.handoff {
        McpHandoff::CopyMessage { message, .. } => Some(expand(message, mcp_url)),
        _ => None,
    }
}

/// A route the selected environment itself advertises that an MCP client can use. Plain-HTTP
/// LAN/Tailscale addresses are excluded because OAuth only completes over HTTPS or loopback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpRoute {
    pub endpoint_id: String,
    pub preference_key: String,
    pub label: String,
    pub reachability: EndpointReachability,
    pub url: String,
}

impl McpRoute {
    /// An active T3 Connect tunnel reported by the selected environment's own link state.
    pub fn tunnel(url: String) -> Option<Self> {
        let mut parsed = url::Url::parse(&url).ok()?;
        if parsed.scheme() != "https"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return None;
        }
        parsed.set_path("/mcp");
        parsed.set_query(None);
        parsed.set_fragment(None);
        Some(Self {
            endpoint_id: "t3-connect:mcp".to_owned(),
            preference_key: "t3-connect:mcp".to_owned(),
            label: "T3 Connect".to_owned(),
            reachability: EndpointReachability::Public,
            url: parsed.to_string(),
        })
    }

    fn from_endpoint(endpoint: &AdvertisedEndpoint) -> Option<Self> {
        if endpoint.status == EndpointStatus::Unavailable {
            return None;
        }
        let mut url = url::Url::parse(&endpoint.http_base_url).ok()?;
        if !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let loopback = settings_access::is_loopback_url(&url);
        if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
            return None;
        }
        url.set_path("/mcp");
        url.set_query(None);
        url.set_fragment(None);
        Some(Self {
            endpoint_id: endpoint.id.clone(),
            preference_key: endpoint.preference_key(),
            label: endpoint.label.clone(),
            reachability: endpoint.reachability,
            url: url.to_string(),
        })
    }

    /// Hosted apps run in a vendor's cloud, so only a public HTTPS route reaches them.
    pub fn public_https(&self) -> bool {
        self.reachability == EndpointReachability::Public && self.url.starts_with("https://")
    }
}

/// Builds routes from the selected environment only. It never reads the app's own origin or a
/// different environment's config.
pub fn routes(
    environment: &crate::settings_labs::Environment,
    direct: &[settings_access::ServerDirectEndpoint],
) -> Vec<McpRoute> {
    if !environment.connected {
        return Vec::new();
    }
    let inventory: EndpointInventory = settings_access::inventory(environment, direct);
    inventory
        .all
        .iter()
        .filter_map(McpRoute::from_endpoint)
        .collect()
}

/// The target's usable routes, in the same order the endpoint picker shows them.
pub fn target_routes<'a>(target: Option<&McpTarget>, routes: &'a [McpRoute]) -> Vec<&'a McpRoute> {
    routes
        .iter()
        .filter(|route| {
            target.is_none_or(|target| !target.requires_public_route() || route.public_https())
        })
        .collect()
}

/// An explicit choice, the saved endpoint preference, a public route, then the first route.
pub fn select_route<'a>(
    routes: &[&'a McpRoute],
    selected_id: Option<&str>,
    default_key: Option<&str>,
) -> Option<&'a McpRoute> {
    selected_id
        .and_then(|id| routes.iter().copied().find(|route| route.endpoint_id == id))
        .or_else(|| {
            default_key.and_then(|key| {
                routes
                    .iter()
                    .copied()
                    .find(|route| route.preference_key == key)
            })
        })
        .or_else(|| routes.iter().copied().find(|route| route.public_https()))
        .or_else(|| routes.first().copied())
}

pub fn approval_payload(access: PeerLinkAccess) -> Value {
    json!({ "label": MCP_APPROVAL_LABEL, "access": access.wire() })
}

/// The web's Access step order and defaults (`DEFAULT_LEVELS`).
pub const DEFAULT_ACCESS: &[PeerLinkAccess] = &[
    PeerLinkAccess::Auto,
    PeerLinkAccess::AutoAcceptEdits,
    PeerLinkAccess::ApprovalRequired,
    PeerLinkAccess::ReadOnly,
];

/// Why `access` cannot be granted, or `None` when it can. Mirrors `useGrantableLevels`.
pub fn access_denial(
    permission: &PermissionState,
    connected: bool,
    policy: Option<&ManagedPolicy>,
    access: PeerLinkAccess,
    environment_label: &str,
) -> Option<String> {
    if let Some(denial) = policy.and_then(ManagedPolicy::remote_clients_denial) {
        return Some(denial);
    }
    if !connected || !permission.grants(crate::permissions::ScopeRequirement::AccessWrite) {
        return Some(format!(
            "This device needs the Manage access permission on {environment_label}."
        ));
    }
    if !settings_links::may_pair_through(permission, access) {
        return Some(format!(
            "This device cannot grant this on {environment_label}."
        ));
    }
    let runtime = match access {
        PeerLinkAccess::ReadOnly => None,
        PeerLinkAccess::ApprovalRequired => Some("approval-required"),
        PeerLinkAccess::AutoAcceptEdits => Some("auto-accept-edits"),
        PeerLinkAccess::Auto => Some("auto"),
        PeerLinkAccess::FullAccess => Some("full-access"),
    };
    runtime.and_then(|mode| crate::settings_threads::managed_runtime_mode_denial(policy, mode))
}

pub fn default_access(
    permission: &PermissionState,
    connected: bool,
    policy: Option<&ManagedPolicy>,
    environment_label: &str,
) -> Option<PeerLinkAccess> {
    DEFAULT_ACCESS.iter().copied().find(|access| {
        access_denial(permission, connected, policy, *access, environment_label).is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::SessionGrants;
    use crate::projects::MachineKind;
    use crate::settings_access::{DirectEndpointKind, ServerDirectEndpoint};
    use crate::settings_labs::Environment;

    fn environment(display_url: &str) -> Environment {
        Environment {
            id: "linked".to_owned(),
            label: "Linked".to_owned(),
            address: String::new(),
            display_url: display_url.to_owned(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission: PermissionState::Unknown,
        }
    }

    fn direct(kind: DirectEndpointKind, url: &str) -> ServerDirectEndpoint {
        ServerDirectEndpoint {
            kind,
            http_base_url: url.to_owned(),
        }
    }

    fn permission(scopes: &[&str]) -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(
            scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        ))
    }

    fn full_permission() -> PermissionState {
        permission(
            &settings_access::SCOPE_OPTIONS
                .iter()
                .map(|(scope, _)| *scope)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn target_handoffs_expand_the_selected_route_without_placeholders() {
        let url = "https://linked.example/mcp";
        let claude = target("claude").expect("Claude");
        let Some(McpPrimaryAction::Open { link, copy, .. }) = primary_action(claude, url) else {
            panic!("open action");
        };
        assert!(copy.is_none());
        assert!(link.starts_with("https://claude.ai/"));
        assert!(link.contains("connectorUrl=https%3A%2F%2Flinked.example%2Fmcp"));
        assert!(!link.contains("{url}"));

        let openclaw = target("openclaw").expect("OpenClaw");
        let commands = commands(openclaw, url);
        assert_eq!(commands.len(), 4);
        assert!(commands.iter().any(|command| command.contains(url)));
        assert!(commands.iter().all(|command| !command.contains("{url}")));

        let grok = target("grok-bot").expect("Grok");
        assert_eq!(
            message(grok, url).as_deref(),
            Some("Add the MCP server https://linked.example/mcp and connect it.")
        );
        let Some(McpPrimaryAction::Open { app_link, .. }) = primary_action(grok, url) else {
            panic!("Grok action");
        };
        assert_eq!(
            app_link.as_deref(),
            Some(
                "grokbot://app/v1/prompt?text=Add%20the%20MCP%20server%20https%3A%2F%2Flinked.example%2Fmcp%20and%20connect%20it."
            )
        );
    }

    #[test]
    fn route_inventory_uses_only_the_selected_environment_and_oauth_safe_routes() {
        let mut env = environment("https://linked.example/base");
        let mcp_routes = routes(
            &env,
            &[direct(DirectEndpointKind::Lan, "http://192.168.1.42:3773/")],
        );
        assert_eq!(mcp_routes.len(), 1);
        assert_eq!(mcp_routes[0].url, "https://linked.example/mcp");
        assert!(mcp_routes[0].public_https());

        env.display_url = "http://127.0.0.1:3773".to_owned();
        let local = routes(&env, &[]);
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].url, "http://127.0.0.1:3773/mcp");
        assert!(!local[0].public_https());

        env.display_url = "http://192.168.1.42:3773".to_owned();
        assert!(routes(&env, &[]).is_empty());

        let tunnel =
            McpRoute::tunnel("https://tunnel.example.test/mcp".to_owned()).expect("tunnel route");
        assert_eq!(tunnel.url, "https://tunnel.example.test/mcp");
        assert!(tunnel.public_https());
        assert!(McpRoute::tunnel("http://tunnel.example.test".to_owned()).is_none());
    }

    #[test]
    fn cloud_targets_need_a_public_route_while_commands_can_use_loopback() {
        let loopback = McpRoute {
            endpoint_id: "desktop-loopback:3773".to_owned(),
            preference_key: "desktop-core:loopback:http".to_owned(),
            label: "This machine".to_owned(),
            reachability: EndpointReachability::Loopback,
            url: "http://127.0.0.1:3773/mcp".to_owned(),
        };
        let routes = [loopback];
        assert!(target_routes(target("claude"), &routes).is_empty());
        assert_eq!(target_routes(target("openclaw"), &routes), vec![&routes[0]]);
        assert_eq!(target_routes(None, &routes), vec![&routes[0]]);
    }

    #[test]
    fn access_denials_cover_read_only_policy_and_scope_limits() {
        let read_only = permission(&["orchestration:read", "access:read"]);
        assert_eq!(
            access_denial(&read_only, true, None, PeerLinkAccess::ReadOnly, "Linked"),
            Some("This device needs the Manage access permission on Linked.".to_owned())
        );
        let policy: ManagedPolicy = serde_json::from_value(serde_json::json!({
            "organization": "Example Org",
            "lockedSettings": [],
            "limits": {"clients": ["desktop", "local-browser"]}
        }))
        .expect("managed policy");
        assert_eq!(
            access_denial(
                &full_permission(),
                true,
                Some(&policy),
                PeerLinkAccess::Auto,
                "Linked"
            ),
            Some("Example Org's policy does not allow connecting from other devices.".to_owned())
        );
        let limited = permission(&[
            "access:write",
            "orchestration:read",
            "orchestration:operate",
        ]);
        assert!(access_denial(&limited, true, None, PeerLinkAccess::Auto, "Linked").is_none());
        assert!(
            access_denial(&limited, true, None, PeerLinkAccess::FullAccess, "Linked").is_some()
        );
        assert!(access_denial(&limited, false, None, PeerLinkAccess::ReadOnly, "Linked").is_some());
        assert_eq!(
            access_denial(
                &full_permission(),
                true,
                None,
                PeerLinkAccess::ReadOnly,
                "Linked"
            ),
            None
        );
    }

    #[test]
    fn approval_payload_uses_the_mcp_access_contract() {
        assert_eq!(
            approval_payload(PeerLinkAccess::Auto),
            serde_json::json!({"label": "App sign-in", "access": "auto"})
        );
    }
}
