//! The Tools tab's data: the MCP gateway inventory, the servers agents configure themselves,
//! and the web's grouping, notes and discovery rules (`toolsSettings.logic.ts`).

use crate::settings::{SearchItem, Section};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

pub mod mcp_server_form;

/// Call tokens of the Tools tab start here. The next bit is free above every other tab.
pub const TOKEN_BASE: u64 = 1 << 62;
pub const TOKEN_LIMIT: u64 = 1 << 63;

pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "Tools token range exhausted");
    token
}

pub const TOOLS_ITEMS: &[SearchItem] = &[SearchItem {
    id: "mcp-servers",
    title: "MCP servers",
    section: Section::Tools,
    terms: "tools mcp server add edit remove sign in sign out oauth gateway connector token revoke import mcp servers claude codex grok cursor kiro antigravity config",
    desktop_only: false,
}];

/// The settings the Tools tab reads from `server.getConfig`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolsConfig {
    pub mcp_gateway_enabled: bool,
    pub mcp_servers: HashMap<String, McpServerConfig>,
}

impl ToolsConfig {
    pub fn from_settings(settings: &Value) -> Self {
        let mcp_servers = settings
            .get("mcpServers")
            .and_then(Value::as_object)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|(name, config)| {
                        serde_json::from_value::<McpServerConfig>(config.clone())
                            .ok()
                            .map(|config| (name.clone(), config))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            mcp_gateway_enabled: settings
                .get("mcpGatewayEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            mcp_servers,
        }
    }
}

/// One environment's slice of `server.getConfig` for the Tools tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvironmentToolsConfig {
    pub tools: ToolsConfig,
    pub managed_policy: Option<crate::providers::ManagedPolicy>,
}

impl EnvironmentToolsConfig {
    pub fn from_config(config: &Value) -> Self {
        let settings = config.get("settings").unwrap_or(&Value::Null);
        let managed_policy = config
            .get("managedPolicy")
            .cloned()
            .and_then(|policy| serde_json::from_value(policy).ok());
        Self {
            tools: ToolsConfig::from_settings(settings),
            managed_policy,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpVariable {
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub sensitive: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub value_redacted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_as: Option<McpVariableStoredAs>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpVariableStoredAs {
    pub server: String,
    pub variable: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthSecretStoredAs {
    pub server: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthSecret {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub sensitive: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub value_redacted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_as: Option<McpOAuthSecretStoredAs>,
}

/// A client the user registered with an MCP server's OAuth provider.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuth {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<McpOAuthSecret>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum McpTransport {
    #[serde(rename = "stdio")]
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: Vec<McpVariable>,
    },
    #[serde(rename = "http")]
    Http {
        url: String,
        #[serde(default)]
        headers: Vec<McpVariable>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        oauth: Option<McpOAuth>,
    },
}

impl McpTransport {
    pub fn variables(&self) -> &[McpVariable] {
        match self {
            Self::Stdio { env, .. } => env,
            Self::Http { headers, .. } => headers,
        }
    }

    pub fn is_stdio(&self) -> bool {
        matches!(self, Self::Stdio { .. })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct McpServerConfig {
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    pub transport: McpTransport,
}

fn is_false(value: &bool) -> bool {
    !*value
}

const fn enabled_by_default() -> bool {
    true
}

/// `mcpServerTransportSummary` (agentTools.ts): the URL or command line, never a secret.
pub fn transport_summary(transport: &McpTransport) -> String {
    match transport {
        McpTransport::Stdio { command, args, .. } => std::iter::once(command)
            .chain(args)
            .cloned()
            .collect::<Vec<_>>()
            .join(" "),
        McpTransport::Http { url, .. } => url.clone(),
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum McpUnavailable {
    TurnedOff,
    LabsOff,
    RunsLocally,
    InsecureAddress,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum McpSignIn {
    SignedIn,
    SignedOut,
    NoSignIn,
    Unreachable,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpGatewayServer {
    pub name: String,
    /// URL or command line, never a secret.
    pub summary: String,
    #[serde(default)]
    pub unavailable: Option<McpUnavailable>,
    #[serde(default)]
    pub icon: Option<String>,
    pub sign_in: McpSignIn,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct McpGatewayServers {
    /// The MCP gateway Labs setting.
    pub enabled: bool,
    pub servers: Vec<McpGatewayServer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum McpServerGroup {
    SignedIn,
    NeedsSignIn,
    Other,
}

impl McpServerGroup {
    pub const ORDER: [Self; 3] = [Self::SignedIn, Self::NeedsSignIn, Self::Other];

    pub fn label(self) -> &'static str {
        match self {
            Self::SignedIn => "Signed in",
            Self::NeedsSignIn => "Needs sign-in",
            Self::Other => "Other servers",
        }
    }
}

/// `classifyMcpServerGroup`: Labs-off does not change the grouping, only the section banner.
pub fn classify_group(server: &McpGatewayServer) -> McpServerGroup {
    if server.sign_in == McpSignIn::SignedIn {
        return McpServerGroup::SignedIn;
    }
    let unavailable = match server.unavailable {
        Some(McpUnavailable::LabsOff) => None,
        other => other,
    };
    if server.sign_in == McpSignIn::SignedOut && unavailable.is_none() {
        McpServerGroup::NeedsSignIn
    } else {
        McpServerGroup::Other
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpNoteTone {
    Ready,
    Muted,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpNoteKind {
    SignedInTurnedOff,
    SignedInLocal,
    SignedInInsecure,
    Unreachable,
    Headers,
    NoSignIn,
    Local,
    Insecure,
    TurnedOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct McpServerNote {
    pub kind: McpNoteKind,
    pub tone: McpNoteTone,
}

impl McpServerNote {
    pub fn label(self) -> &'static str {
        match self.kind {
            McpNoteKind::SignedInTurnedOff | McpNoteKind::TurnedOff => "Turned off",
            McpNoteKind::SignedInLocal | McpNoteKind::Local => "Local",
            McpNoteKind::SignedInInsecure | McpNoteKind::Insecure => "Plain HTTP",
            McpNoteKind::Unreachable => "Unreachable",
            McpNoteKind::Headers => "Uses headers",
            McpNoteKind::NoSignIn => "No sign-in",
        }
    }

    pub fn detail(self) -> &'static str {
        match self.kind {
            McpNoteKind::SignedInTurnedOff => {
                "Turned off in settings. T3 Code still holds its sign-in."
            }
            McpNoteKind::SignedInLocal => "Runs on this machine. T3 Code still holds its sign-in.",
            McpNoteKind::SignedInInsecure => {
                "Plain HTTP to another machine; T3 Code won't send it a sign-in. T3 Code still holds its sign-in."
            }
            McpNoteKind::Unreachable => "Couldn't reach it to check for a sign-in.",
            McpNoteKind::Headers => "Uses the headers set here. Every agent gets it.",
            McpNoteKind::NoSignIn => "Needs no sign-in. Every agent gets it.",
            McpNoteKind::Local => "Runs on this machine; agents start it themselves.",
            McpNoteKind::Insecure => {
                "Plain HTTP to another machine; T3 Code won't send it a sign-in."
            }
            McpNoteKind::TurnedOff => "Turned off in settings.",
        }
    }
}

/// `mcpServerNote`: short row status when the group heading does not explain the state.
pub fn mcp_server_note(
    server: &McpGatewayServer,
    config: Option<&McpServerConfig>,
) -> Option<McpServerNote> {
    if server.sign_in == McpSignIn::SignedIn {
        return match server.unavailable {
            Some(McpUnavailable::TurnedOff) => Some(McpServerNote {
                kind: McpNoteKind::SignedInTurnedOff,
                tone: McpNoteTone::Warning,
            }),
            Some(McpUnavailable::RunsLocally) => Some(McpServerNote {
                kind: McpNoteKind::SignedInLocal,
                tone: McpNoteTone::Warning,
            }),
            Some(McpUnavailable::InsecureAddress) => Some(McpServerNote {
                kind: McpNoteKind::SignedInInsecure,
                tone: McpNoteTone::Warning,
            }),
            _ => None,
        };
    }

    if classify_group(server) == McpServerGroup::NeedsSignIn {
        return None;
    }

    match server.unavailable {
        Some(McpUnavailable::TurnedOff) => Some(McpServerNote {
            kind: McpNoteKind::TurnedOff,
            tone: McpNoteTone::Muted,
        }),
        Some(McpUnavailable::RunsLocally) => Some(McpServerNote {
            kind: McpNoteKind::Local,
            tone: McpNoteTone::Ready,
        }),
        Some(McpUnavailable::InsecureAddress) => Some(McpServerNote {
            kind: McpNoteKind::Insecure,
            tone: McpNoteTone::Warning,
        }),
        _ => match server.sign_in {
            McpSignIn::Unreachable => Some(McpServerNote {
                kind: McpNoteKind::Unreachable,
                tone: McpNoteTone::Error,
            }),
            McpSignIn::NoSignIn => {
                let headers = config.is_some_and(|config| {
                    matches!(&config.transport, McpTransport::Http { headers, .. } if !headers.is_empty())
                });
                Some(McpServerNote {
                    kind: if headers {
                        McpNoteKind::Headers
                    } else {
                        McpNoteKind::NoSignIn
                    },
                    tone: McpNoteTone::Ready,
                })
            }
            _ => None,
        },
    }
}

fn server_sort_rank(server: &McpGatewayServer) -> u8 {
    if server.sign_in == McpSignIn::SignedIn {
        return match server.unavailable {
            None | Some(McpUnavailable::LabsOff) => 0,
            _ => 1,
        };
    }
    match server.unavailable {
        Some(McpUnavailable::TurnedOff) => 3,
        Some(McpUnavailable::InsecureAddress) => 2,
        Some(McpUnavailable::RunsLocally) => 1,
        _ => u8::from(server.sign_in != McpSignIn::Unreachable),
    }
}

pub struct GroupedMcpServers<'a> {
    pub group: McpServerGroup,
    pub servers: Vec<&'a McpGatewayServer>,
}

/// `groupMcpServers`: grouping in web order, each group sorted by state then name.
pub fn group_mcp_servers(servers: &[McpGatewayServer]) -> (Vec<GroupedMcpServers<'_>>, bool) {
    let mut groups = Vec::new();
    for group in McpServerGroup::ORDER {
        let mut members: Vec<&McpGatewayServer> = servers
            .iter()
            .filter(|server| classify_group(server) == group)
            .collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by(|left, right| {
            server_sort_rank(left)
                .cmp(&server_sort_rank(right))
                .then_with(|| left.name.cmp(&right.name))
        });
        groups.push(GroupedMcpServers {
            group,
            servers: members,
        });
    }
    let show_headers =
        groups.len() > 1 || (groups.len() == 1 && groups[0].group != McpServerGroup::Other);
    (groups, show_headers)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatewayOffImpact {
    SignInAndUse,
    SignIn,
    Use,
}

/// `gatewayOffImpact`: which OAuth-backed servers the Labs switch being off affects.
pub fn gateway_off_impact(enabled: bool, servers: &[McpGatewayServer]) -> Option<GatewayOffImpact> {
    if enabled {
        return None;
    }
    let (mut signed_in, mut signed_out) = (false, false);
    for server in servers {
        if server.unavailable != Some(McpUnavailable::LabsOff) {
            continue;
        }
        match server.sign_in {
            McpSignIn::SignedIn => signed_in = true,
            McpSignIn::SignedOut => signed_out = true,
            _ => {}
        }
    }
    match (signed_in, signed_out) {
        (true, true) => Some(GatewayOffImpact::SignInAndUse),
        (false, true) => Some(GatewayOffImpact::SignIn),
        (true, false) => Some(GatewayOffImpact::Use),
        (false, false) => None,
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentMcpServerSource {
    /// The agent, as the user knows it: "Claude", "Codex", "Grok Build".
    pub agent: String,
    /// The provider driver that runs that agent, for its icon.
    pub driver: String,
    pub file: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub disabled: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentMcpServer {
    pub name: String,
    /// Absent when T3 cannot run it: `sse` servers predate the HTTP transport T3 speaks.
    #[serde(default)]
    pub transport: Option<McpTransport>,
    #[serde(default)]
    pub unsupported: Option<String>,
    #[serde(default)]
    pub values_to_enter: Vec<String>,
    #[serde(default)]
    pub dropped: Vec<String>,
    pub sources: Vec<AgentMcpServerSource>,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct AgentMcpServers {
    pub servers: Vec<AgentMcpServer>,
}

const MCP_SERVER_NAME_MAX_CHARS: usize = 48;
const RESERVED_MCP_SERVER_NAMES: [&str; 2] = ["t3-code", "t3-code-direct"];

fn mcp_server_name_base(name: &str) -> String {
    let lower = name.to_lowercase();
    let mut replaced = String::with_capacity(lower.len());
    let mut in_invalid = false;
    for ch in lower.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-' {
            replaced.push(ch);
            in_invalid = false;
        } else if !in_invalid {
            replaced.push('-');
            in_invalid = true;
        }
    }
    let start = replaced
        .trim_start_matches(|ch: char| !ch.is_ascii_lowercase())
        .trim_end_matches('-');
    let base: String = start.chars().take(MCP_SERVER_NAME_MAX_CHARS).collect();
    if base.is_empty() {
        "server".to_owned()
    } else {
        base
    }
}

fn numbered_mcp_server_name(base: &str, suffix: u64) -> String {
    let suffix = suffix.to_string();
    let keep = MCP_SERVER_NAME_MAX_CHARS.saturating_sub(suffix.len() + 1);
    format!("{}-{suffix}", base.chars().take(keep).collect::<String>())
}

pub fn suggested_mcp_server_name(name: &str, servers: &HashMap<String, McpServerConfig>) -> String {
    let base = mcp_server_name_base(name);
    let available =
        |name: &str| !RESERVED_MCP_SERVER_NAMES.contains(&name) && !servers.contains_key(name);
    if available(&base) {
        return base;
    }
    (2..)
        .map(|suffix| numbered_mcp_server_name(&base, suffix))
        .find(|name| available(name))
        .expect("finite server names")
}

/// `isSuggestedMcpServerName`: whether an import could pick `candidate` for `name`.
pub fn is_suggested_mcp_server_name(name: &str, candidate: &str) -> bool {
    if RESERVED_MCP_SERVER_NAMES.contains(&candidate) {
        return false;
    }
    let base = mcp_server_name_base(name);
    if candidate == base {
        return true;
    }
    let Some((prefix, suffix)) = candidate.rsplit_once('-') else {
        return false;
    };
    let Ok(suffix) = suffix.parse::<u64>() else {
        return false;
    };
    suffix >= 2 && prefix == base && candidate == numbered_mcp_server_name(&base, suffix)
}

fn same_address(found: &McpTransport, saved: &McpTransport) -> bool {
    match (found, saved) {
        (McpTransport::Http { url: found, .. }, McpTransport::Http { url: saved, .. }) => {
            found == saved
        }
        (
            McpTransport::Stdio {
                command: found_command,
                args: found_args,
                ..
            },
            McpTransport::Stdio {
                command: saved_command,
                args: saved_args,
                ..
            },
        ) => found_command == saved_command && found_args == saved_args,
        _ => false,
    }
}

fn same_variables(found: &McpTransport, saved: &McpTransport) -> bool {
    let ours = saved.variables();
    let theirs = found.variables();
    ours.len() == theirs.len()
        && theirs.iter().all(|variable| {
            ours.iter().any(|own| {
                own.name == variable.name && (variable.sensitive || own.value == variable.value)
            })
        })
}

/// `isAgentMcpServerInT3`: T3 has the server under an import's name with the same transport.
pub fn is_agent_mcp_server_in_t3(
    server: &AgentMcpServer,
    configs: &HashMap<String, McpServerConfig>,
) -> bool {
    let Some(transport) = &server.transport else {
        return false;
    };
    configs.iter().any(|(name, config)| {
        is_suggested_mcp_server_name(&server.name, name)
            && same_address(transport, &config.transport)
            && same_variables(transport, &config.transport)
    })
}

fn file_display_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let name = match trimmed.rfind(['/', '\\']) {
        Some(index) => &trimmed[index + 1..],
        None => trimmed,
    };
    if name.is_empty() {
        path.to_owned()
    } else {
        name.to_owned()
    }
}

/// `formatAgentSourcesCompact`: agent names, with project folder names where there is one.
pub fn format_agent_sources_compact(sources: &[AgentMcpServerSource]) -> String {
    let mut labels = Vec::new();
    for source in sources {
        let label = match &source.project {
            Some(project) => format!("{} · {}", source.agent, file_display_name(project)),
            None => source.agent.clone(),
        };
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels.join(", ")
}

/// `formatAgentSourcesDetail`: one line per config file, for the row tooltip.
pub fn format_agent_sources_detail(sources: &[AgentMcpServerSource]) -> String {
    let mut lines = Vec::new();
    for source in sources {
        let line = match &source.project {
            Some(project) => format!("{} · {} ({})", source.agent, project, source.file),
            None => format!("{} ({})", source.agent, source.file),
        };
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn server(
        name: &str,
        sign_in: McpSignIn,
        unavailable: Option<McpUnavailable>,
    ) -> McpGatewayServer {
        McpGatewayServer {
            name: name.to_owned(),
            summary: format!("https://{name}.example"),
            unavailable,
            icon: None,
            sign_in,
        }
    }

    #[test]
    fn gateway_decodes_the_contract_envelope() {
        let value = json!({
            "enabled": true,
            "servers": [{
                "name": "linear",
                "summary": "https://mcp.linear.app/mcp",
                "signIn": "signed-in",
                "icon": "data:image/png;base64,AA=="
            }, {
                "name": "local",
                "summary": "npx server",
                "signIn": "no-sign-in",
                "unavailable": "runs-locally"
            }]
        });
        let decoded: McpGatewayServers = serde_json::from_value(value).expect("gateway");
        assert!(decoded.enabled);
        assert_eq!(decoded.servers[0].sign_in, McpSignIn::SignedIn);
        assert_eq!(
            decoded.servers[0].icon.as_deref(),
            Some("data:image/png;base64,AA==")
        );
        assert_eq!(
            decoded.servers[1].unavailable,
            Some(McpUnavailable::RunsLocally)
        );
    }

    #[test]
    fn groups_follow_the_web_order_and_sort_state_before_name() {
        let servers = vec![
            server("zeta", McpSignIn::SignedOut, None),
            server("beta", McpSignIn::SignedIn, Some(McpUnavailable::TurnedOff)),
            server("alpha", McpSignIn::SignedIn, None),
            server(
                "local",
                McpSignIn::NoSignIn,
                Some(McpUnavailable::RunsLocally),
            ),
            server("unreachable", McpSignIn::Unreachable, None),
        ];
        let (groups, show_headers) = group_mcp_servers(&servers);
        assert!(show_headers);
        let names: Vec<Vec<&str>> = groups
            .iter()
            .map(|group| {
                assert_eq!(group.group, classify_group(group.servers[0]));
                group
                    .servers
                    .iter()
                    .map(|server| server.name.as_str())
                    .collect()
            })
            .collect();
        assert_eq!(
            names,
            vec![
                vec!["alpha", "beta"],
                vec!["zeta"],
                vec!["unreachable", "local"]
            ]
        );
    }

    #[test]
    fn one_other_group_has_no_header_like_the_web() {
        let servers = vec![server("one", McpSignIn::NoSignIn, None)];
        let (groups, show_headers) = group_mcp_servers(&servers);
        assert_eq!(groups.len(), 1);
        assert!(!show_headers);
        let servers = vec![server("one", McpSignIn::SignedOut, None)];
        let (groups, show_headers) = group_mcp_servers(&servers);
        assert_eq!(groups[0].group, McpServerGroup::NeedsSignIn);
        assert!(show_headers);
    }

    #[test]
    fn labs_off_only_changes_the_banner_not_the_groups_or_notes() {
        let signed_in = server("a", McpSignIn::SignedIn, Some(McpUnavailable::LabsOff));
        let signed_out = server("b", McpSignIn::SignedOut, Some(McpUnavailable::LabsOff));
        assert_eq!(classify_group(&signed_in), McpServerGroup::SignedIn);
        assert_eq!(classify_group(&signed_out), McpServerGroup::NeedsSignIn);
        assert_eq!(mcp_server_note(&signed_in, None), None);
        assert_eq!(mcp_server_note(&signed_out, None), None);
        assert_eq!(
            gateway_off_impact(false, &[signed_in.clone(), signed_out.clone()]),
            Some(GatewayOffImpact::SignInAndUse)
        );
        assert_eq!(
            gateway_off_impact(false, &[signed_out]),
            Some(GatewayOffImpact::SignIn)
        );
        assert_eq!(
            gateway_off_impact(false, &[signed_in]),
            Some(GatewayOffImpact::Use)
        );
        assert_eq!(gateway_off_impact(true, &[]), None);
    }

    #[test]
    fn notes_explain_states_the_group_heading_cannot() {
        let config = McpServerConfig {
            enabled: true,
            transport: McpTransport::Http {
                url: "https://example.test".to_owned(),
                headers: vec![McpVariable {
                    name: "Authorization".to_owned(),
                    value: String::new(),
                    sensitive: true,
                    value_redacted: true,
                    stored_as: None,
                }],
                oauth: None,
            },
        };
        let no_sign_in = server("headers", McpSignIn::NoSignIn, None);
        assert_eq!(
            mcp_server_note(&no_sign_in, Some(&config)).map(|note| note.kind),
            Some(McpNoteKind::Headers)
        );
        let plain = server(
            "plain",
            McpSignIn::NoSignIn,
            Some(McpUnavailable::InsecureAddress),
        );
        assert_eq!(
            mcp_server_note(&plain, None).map(|note| note.kind),
            Some(McpNoteKind::Insecure)
        );
        let unreachable = server("down", McpSignIn::Unreachable, None);
        assert_eq!(
            mcp_server_note(&unreachable, None).map(|note| note.kind),
            Some(McpNoteKind::Unreachable)
        );
        let signed_in = server(
            "local",
            McpSignIn::SignedIn,
            Some(McpUnavailable::RunsLocally),
        );
        assert_eq!(
            mcp_server_note(&signed_in, None).map(|note| note.kind),
            Some(McpNoteKind::SignedInLocal)
        );
    }

    #[test]
    fn config_reads_mcp_servers_and_the_gateway_flag() {
        let config = ToolsConfig::from_settings(&json!({
            "mcpGatewayEnabled": true,
            "mcpServers": {
                "linear": {"transport": {"type": "http", "url": "https://mcp.linear.app/mcp"}},
                "local": {
                    "enabled": false,
                    "transport": {"type": "stdio", "command": "npx", "args": ["-y", "server"]}
                }
            }
        }));
        assert!(config.mcp_gateway_enabled);
        assert!(config.mcp_servers["linear"].enabled);
        assert_eq!(
            transport_summary(&config.mcp_servers["local"].transport),
            "npx -y server"
        );
        assert!(!config.mcp_servers["local"].enabled);
    }

    fn agent(name: &str, transport: Option<McpTransport>) -> AgentMcpServer {
        AgentMcpServer {
            name: name.to_owned(),
            transport,
            unsupported: None,
            values_to_enter: Vec::new(),
            dropped: Vec::new(),
            sources: vec![AgentMcpServerSource {
                agent: "Claude".to_owned(),
                driver: "claudeAgent".to_owned(),
                file: "~/.claude.json".to_owned(),
                project: Some("/Users/me/work/app".to_owned()),
                disabled: None,
            }],
            icon: None,
        }
    }

    #[test]
    fn discovered_servers_match_the_import_name_and_transport() {
        let http = McpTransport::Http {
            url: "https://mcp.linear.app/mcp".to_owned(),
            headers: Vec::new(),
            oauth: None,
        };
        let configs = HashMap::from([(
            "linear".to_owned(),
            McpServerConfig {
                enabled: true,
                transport: http.clone(),
            },
        )]);
        assert!(is_suggested_mcp_server_name("Linear", "linear"));
        assert!(is_suggested_mcp_server_name("Linear", "linear-2"));
        assert!(!is_suggested_mcp_server_name("Linear", "linear-1"));
        assert!(!is_suggested_mcp_server_name("t3-code", "t3-code"));
        assert!(is_agent_mcp_server_in_t3(
            &agent("Linear", Some(http)),
            &configs
        ));
    }

    #[test]
    fn discovered_servers_do_not_match_a_different_server_or_secret() {
        let found = McpTransport::Http {
            url: "https://mcp.linear.app/mcp".to_owned(),
            headers: vec![McpVariable {
                name: "Authorization".to_owned(),
                value: "${LINEAR_KEY}".to_owned(),
                sensitive: true,
                value_redacted: false,
                stored_as: None,
            }],
            oauth: None,
        };
        let mut configs = HashMap::from([(
            "linear".to_owned(),
            McpServerConfig {
                enabled: true,
                transport: McpTransport::Http {
                    url: "https://mcp.linear.app/mcp".to_owned(),
                    headers: vec![McpVariable {
                        name: "Authorization".to_owned(),
                        value: "a written secret".to_owned(),
                        sensitive: true,
                        value_redacted: false,
                        stored_as: None,
                    }],
                    oauth: None,
                },
            },
        )]);
        assert!(is_agent_mcp_server_in_t3(
            &agent("Linear", Some(found.clone())),
            &configs
        ));
        configs.insert(
            "linear".to_owned(),
            McpServerConfig {
                enabled: true,
                transport: McpTransport::Http {
                    url: "https://other.example/mcp".to_owned(),
                    headers: Vec::new(),
                    oauth: None,
                },
            },
        );
        assert!(!is_agent_mcp_server_in_t3(
            &agent("Linear", Some(found)),
            &configs
        ));
    }

    #[test]
    fn agent_sources_are_compact_and_keep_their_full_origin() {
        let sources = vec![
            AgentMcpServerSource {
                agent: "Claude".to_owned(),
                driver: "claudeAgent".to_owned(),
                file: "~/.claude.json".to_owned(),
                project: Some("/Users/me/work/app".to_owned()),
                disabled: None,
            },
            AgentMcpServerSource {
                agent: "Codex".to_owned(),
                driver: "codex".to_owned(),
                file: "~/.codex/config.toml".to_owned(),
                project: None,
                disabled: None,
            },
        ];
        assert_eq!(
            format_agent_sources_compact(&sources),
            "Claude · app, Codex"
        );
        assert_eq!(
            format_agent_sources_detail(&sources),
            "Claude · /Users/me/work/app (~/.claude.json)\nCodex (~/.codex/config.toml)"
        );
    }

    #[test]
    fn tool_search_entry_only_exists_on_tools() {
        assert_eq!(TOOLS_ITEMS[0].section, Section::Tools);
        assert_eq!(TOOLS_ITEMS[0].title, "MCP servers");
        assert!(TOOLS_ITEMS[0].terms.contains("import mcp servers"));
    }
}
