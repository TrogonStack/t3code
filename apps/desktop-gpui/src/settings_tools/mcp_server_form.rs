//! The Add/Edit/import MCP server form's model (`mcpServerForm.logic.ts`): drafts, validation
//! and the settings-shaped config a save produces. The panel owns the write and sign-in.

use super::{AgentMcpServer, McpOAuth, McpOAuthSecret, McpServerConfig, McpTransport, McpVariable};
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use url::Url;

const MCP_SERVER_NAME_MAX_CHARS: usize = 48;
const RESERVED_MCP_SERVER_NAMES: [&str; 2] = ["t3-code", "t3-code-direct"];
const VARIABLE_NAME: &str = r"^[^\s=:]+$";
const ENVIRONMENT_REFERENCE: &str = r"\$\{(?:env:)?[A-Za-z_][A-Za-z0-9_]*(?::-[^}]*)?\}";

static NEXT_VARIABLE_ID: AtomicU64 = AtomicU64::new(1);

fn variable_name_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(VARIABLE_NAME).expect("variable name pattern"))
}

fn environment_reference_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN
        .get_or_init(|| Regex::new(ENVIRONMENT_REFERENCE).expect("environment reference pattern"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpServerKind {
    Stdio,
    Http,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpVariableDraft {
    pub id: u64,
    pub name: String,
    pub value: String,
    pub sensitive: bool,
    /// The name the environment saved a redacted value under.
    pub saved_as: Option<String>,
}

impl McpVariableDraft {
    pub fn new() -> Self {
        Self {
            id: NEXT_VARIABLE_ID.fetch_add(1, Ordering::Relaxed),
            name: String::new(),
            value: String::new(),
            sensitive: true,
            saved_as: None,
        }
    }

    fn from_variable(variable: &McpVariable) -> Self {
        Self {
            id: NEXT_VARIABLE_ID.fetch_add(1, Ordering::Relaxed),
            name: variable.name.clone(),
            value: variable.value.clone(),
            sensitive: variable.sensitive,
            saved_as: variable.value_redacted.then(|| variable.name.clone()),
        }
    }

    /// A redacted value the user has not replaced: the server keeps it when it comes back empty.
    pub fn keeps_saved_value(&self) -> bool {
        self.saved_as.is_some() && self.value.is_empty()
    }

    fn config(&self, server_name: &str) -> McpVariable {
        let name = self.name.trim().to_owned();
        if let Some(saved_as) = self.saved_as.as_deref()
            && self.value.is_empty()
        {
            return McpVariable {
                name: name.clone(),
                value: String::new(),
                sensitive: true,
                value_redacted: true,
                stored_as: (saved_as != name).then(|| super::McpVariableStoredAs {
                    server: server_name.to_owned(),
                    variable: saved_as.to_owned(),
                }),
            };
        }
        McpVariable {
            name,
            value: self.value.clone(),
            sensitive: self.sensitive,
            value_redacted: false,
            stored_as: None,
        }
    }
}

impl Default for McpVariableDraft {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpOAuthDraft {
    pub manual: bool,
    pub client_id: String,
    /// Typed here; empty keeps a saved one.
    pub client_secret: String,
    pub secret_saved: bool,
    pub issuer: String,
    pub token_endpoint: String,
}

impl McpOAuthDraft {
    fn from_oauth(oauth: Option<&McpOAuth>) -> Self {
        let Some(oauth) = oauth else {
            return Self::default();
        };
        let client_secret = oauth.client_secret.as_ref();
        Self {
            manual: true,
            client_id: oauth.client_id.clone(),
            client_secret: client_secret
                .filter(|secret| !secret.value_redacted)
                .map(|secret| secret.value.clone())
                .unwrap_or_default(),
            secret_saved: client_secret.is_some_and(|secret| secret.value_redacted),
            issuer: oauth.issuer.clone().unwrap_or_default(),
            token_endpoint: oauth.token_endpoint.clone().unwrap_or_default(),
        }
    }

    fn config(&self) -> Option<McpOAuth> {
        let client_id = self.client_id.trim();
        if !self.manual || client_id.is_empty() {
            return None;
        }
        let client_secret = if !self.client_secret.is_empty() {
            Some(McpOAuthSecret {
                value: self.client_secret.clone(),
                sensitive: true,
                value_redacted: false,
                stored_as: None,
            })
        } else if self.secret_saved {
            Some(McpOAuthSecret {
                value: String::new(),
                sensitive: true,
                value_redacted: true,
                stored_as: None,
            })
        } else {
            None
        };
        let optional = |value: &str| {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        Some(McpOAuth {
            client_id: client_id.to_owned(),
            issuer: optional(&self.issuer),
            token_endpoint: optional(&self.token_endpoint),
            client_secret,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerDraft {
    pub name: String,
    pub kind: McpServerKind,
    pub command: String,
    /// One argument per line, so an argument can hold spaces.
    pub args: String,
    /// Kept exactly while `args` is untouched.
    pub saved_args: Option<Vec<String>>,
    pub url: String,
    pub variables: Vec<McpVariableDraft>,
    pub oauth: McpOAuthDraft,
}

impl McpServerDraft {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: McpServerKind::Stdio,
            command: String::new(),
            args: String::new(),
            saved_args: None,
            url: String::new(),
            variables: Vec::new(),
            oauth: McpOAuthDraft::default(),
        }
    }

    pub fn from_transport(name: impl Into<String>, transport: &McpTransport) -> Self {
        let mut draft = Self::new(name);
        match transport {
            McpTransport::Stdio { command, args, env } => {
                draft.kind = McpServerKind::Stdio;
                draft.command = command.clone();
                draft.args = args.join("\n");
                draft.saved_args = Some(args.clone());
                draft.variables = env.iter().map(McpVariableDraft::from_variable).collect();
            }
            McpTransport::Http {
                url,
                headers,
                oauth,
            } => {
                draft.kind = McpServerKind::Http;
                draft.url = url.clone();
                draft.variables = headers
                    .iter()
                    .map(McpVariableDraft::from_variable)
                    .collect();
                draft.oauth = McpOAuthDraft::from_oauth(oauth.as_ref());
            }
        }
        draft
    }

    /// The first field stopping a save. `taken` excludes this server's own name on edit.
    pub fn problem(&self, taken: &HashSet<String>) -> Option<McpServerFormProblem> {
        let name = self.name.trim();
        if !is_server_name(name) {
            return Some(McpServerFormProblem::Name(McpNameProblem::Invalid));
        }
        if taken.contains(name) {
            return Some(McpServerFormProblem::Name(McpNameProblem::Taken));
        }
        match self.kind {
            McpServerKind::Stdio if self.command.trim().is_empty() => {
                return Some(McpServerFormProblem::Command);
            }
            McpServerKind::Http => {
                let url = self.url.trim();
                if url.is_empty() {
                    return Some(McpServerFormProblem::Url(McpUrlProblem::Missing));
                }
                if !is_http_url(url) {
                    return Some(McpServerFormProblem::Url(McpUrlProblem::Invalid));
                }
                if self.oauth.manual {
                    if self.oauth.client_id.trim().is_empty() {
                        return Some(McpServerFormProblem::ClientId);
                    }
                    if !is_optional_http_url(&self.oauth.issuer) {
                        return Some(McpServerFormProblem::Issuer);
                    }
                    if !is_optional_http_url(&self.oauth.token_endpoint) {
                        return Some(McpServerFormProblem::TokenEndpoint);
                    }
                }
            }
            McpServerKind::Stdio => {}
        }
        let mut seen = HashSet::new();
        for variable in &self.variables {
            let variable_name = variable.name.trim();
            if !variable_name_pattern().is_match(variable_name) {
                return Some(McpServerFormProblem::Variable {
                    id: variable.id,
                    reason: McpVariableProblem::Name,
                });
            }
            let key = if self.kind == McpServerKind::Http {
                variable_name.to_lowercase()
            } else {
                variable_name.to_owned()
            };
            if !seen.insert(key) {
                return Some(McpServerFormProblem::Variable {
                    id: variable.id,
                    reason: McpVariableProblem::Duplicate,
                });
            }
            if variable.value.is_empty() && variable.sensitive && !variable.keeps_saved_value() {
                return Some(McpServerFormProblem::Variable {
                    id: variable.id,
                    reason: McpVariableProblem::Value,
                });
            }
        }
        None
    }

    fn config(&self, previous: Option<&McpServerConfig>) -> McpServerConfig {
        let saved_under = self.name.trim();
        let variables: Vec<McpVariable> = self
            .variables
            .iter()
            .map(|variable| variable.config(saved_under))
            .collect();
        let transport = match self.kind {
            McpServerKind::Stdio => McpTransport::Stdio {
                command: self.command.trim().to_owned(),
                args: self.arguments(),
                env: variables,
            },
            McpServerKind::Http => McpTransport::Http {
                url: self.url.trim().to_owned(),
                headers: variables,
                oauth: self.oauth.config(),
            },
        };
        McpServerConfig {
            enabled: previous.map_or(true, |config| config.enabled),
            transport,
        }
    }

    fn arguments(&self) -> Vec<String> {
        if let Some(saved) = &self.saved_args
            && self.args == saved.join("\n")
        {
            return saved.clone();
        }
        self.args
            .split('\n')
            .filter(|argument| !argument.trim().is_empty())
            .map(str::to_owned)
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpServerFormMode {
    Add,
    Edit {
        name: String,
        config: McpServerConfig,
    },
    Import {
        name: String,
        transport: McpTransport,
        dropped: Vec<String>,
    },
}

impl McpServerFormMode {
    /// `None` for an agent server T3 cannot run, such as SSE.
    pub fn import(name: impl Into<String>, server: &AgentMcpServer) -> Option<Self> {
        Some(Self::Import {
            name: name.into(),
            transport: server.transport.clone()?,
            dropped: server.dropped.clone(),
        })
    }

    pub fn draft(&self) -> McpServerDraft {
        match self {
            Self::Add => McpServerDraft::new(""),
            Self::Edit { name, config } => McpServerDraft::from_transport(name, &config.transport),
            Self::Import {
                name, transport, ..
            } => McpServerDraft::from_transport(name, transport),
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Add => "Add an MCP server".to_owned(),
            Self::Edit { name, .. } => format!("Edit {name}"),
            Self::Import { name, .. } => format!("Add {name} to T3 Code"),
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            Self::Import { .. } => {
                "Every agent gets it from T3 Code. The agent's own config stays as it is."
            }
            Self::Add | Self::Edit { .. } => "Every agent in this environment gets it.",
        }
    }

    pub fn submit_label(&self) -> &'static str {
        match self {
            Self::Edit { .. } => "Save",
            Self::Add | Self::Import { .. } => "Add server",
        }
    }

    pub fn other_names(&self, names: &HashSet<String>) -> HashSet<String> {
        let editing = match self {
            Self::Edit { name, .. } => Some(name),
            Self::Add | Self::Import { .. } => None,
        };
        names
            .iter()
            .filter(|name| Some(*name) != editing)
            .cloned()
            .collect()
    }

    fn previous(&self) -> Option<&McpServerConfig> {
        match self {
            Self::Edit { config, .. } => Some(config),
            Self::Add | Self::Import { .. } => None,
        }
    }

    pub fn dropped(&self) -> &[String] {
        match self {
            Self::Import { dropped, .. } => dropped,
            Self::Add | Self::Edit { .. } => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpNameProblem {
    Invalid,
    Taken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpUrlProblem {
    Missing,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpVariableProblem {
    Name,
    Duplicate,
    Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpServerFormProblem {
    Name(McpNameProblem),
    Command,
    Url(McpUrlProblem),
    ClientId,
    Issuer,
    TokenEndpoint,
    Variable { id: u64, reason: McpVariableProblem },
}

impl McpServerFormProblem {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Name(McpNameProblem::Taken) => "T3 Code already has a server with this name.",
            Self::Name(McpNameProblem::Invalid) => {
                "Use lowercase letters, digits, - and _, starting with a letter."
            }
            Self::Command => "Enter the command that starts the server.",
            Self::Url(McpUrlProblem::Missing) => "Enter the server's URL.",
            Self::Url(McpUrlProblem::Invalid) | Self::Issuer | Self::TokenEndpoint => {
                "Enter an http:// or https:// URL."
            }
            Self::ClientId => "Enter the client ID you registered.",
            Self::Variable {
                reason: McpVariableProblem::Name,
                ..
            } => "Give it a name without spaces.",
            Self::Variable {
                reason: McpVariableProblem::Duplicate,
                ..
            } => "This name is already used above.",
            Self::Variable {
                reason: McpVariableProblem::Value,
                ..
            } => "Enter a value, or remove it.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerSave {
    pub name: String,
    pub config: McpServerConfig,
    /// The parent starts sign-in after the settings write when this is a new HTTP server.
    pub sign_in_after_save: bool,
}

impl McpServerSave {
    fn from_draft(mode: &McpServerFormMode, draft: &McpServerDraft) -> Self {
        let config = draft.config(mode.previous());
        let sign_in_after_save = !matches!(mode, McpServerFormMode::Edit { .. })
            && matches!(config.transport, McpTransport::Http { .. });
        Self {
            name: draft.name.trim().to_owned(),
            config,
            sign_in_after_save,
        }
    }

    /// Validate and produce the typed result. No settings write or sign-in happens here.
    pub fn from_form(
        mode: &McpServerFormMode,
        draft: &McpServerDraft,
        names: &HashSet<String>,
    ) -> Result<Self, McpServerFormProblem> {
        match draft.problem(&mode.other_names(names)) {
            Some(problem) => Err(problem),
            None => Ok(Self::from_draft(mode, draft)),
        }
    }
}

fn is_server_name(name: &str) -> bool {
    if name.is_empty()
        || name.chars().count() > MCP_SERVER_NAME_MAX_CHARS
        || RESERVED_MCP_SERVER_NAMES.contains(&name)
    {
        return false;
    }
    let mut chars = name.chars();
    chars.next().is_some_and(|ch| ch.is_ascii_lowercase())
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '-'))
}

fn is_optional_http_url(value: &str) -> bool {
    let value = value.trim();
    value.is_empty() || is_plain_http_url(value)
}

fn is_plain_http_url(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// `isHttpUrl`: a leading environment reference may supply the scheme.
fn is_http_url(url: &str) -> bool {
    let pattern = environment_reference_pattern();
    if pattern.find(url).is_some_and(|found| found.start() == 0) {
        return true;
    }
    let filled = pattern.replace_all(url, |captures: &regex::Captures<'_>| {
        let found = captures.get(0).expect("full environment reference");
        let prefix = &url[..found.start()];
        let port = prefix
            .rsplit_once(':')
            .is_some_and(|(_, tail)| tail.chars().all(|ch| ch.is_ascii_digit()));
        if port { "0" } else { "x" }
    });
    is_plain_http_url(&filled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_tools::{McpOAuth, McpOAuthSecret, McpVariableStoredAs};
    use serde_json::json;

    fn stdio() -> McpTransport {
        McpTransport::Stdio {
            command: "npx".to_owned(),
            args: vec!["-y".to_owned(), "server".to_owned()],
            env: Vec::new(),
        }
    }

    fn http() -> McpTransport {
        McpTransport::Http {
            url: "https://tracker.example/mcp".to_owned(),
            headers: Vec::new(),
            oauth: None,
        }
    }

    fn names(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn name_validation_matches_the_shared_contract() {
        assert!(is_server_name("linear"));
        assert!(is_server_name("linear-2"));
        assert!(is_server_name("a_b-9"));
        assert!(!is_server_name("Linear"));
        assert!(!is_server_name("2linear"));
        assert!(!is_server_name("t3-code"));
        assert!(!is_server_name("t3-code-direct"));
        assert!(!is_server_name(&"a".repeat(49)));

        let mut draft = McpServerDraft::new("linear");
        draft.command = "npx".to_owned();
        assert_eq!(
            draft.problem(&names(&["linear"])),
            Some(McpServerFormProblem::Name(McpNameProblem::Taken))
        );
        let edit = McpServerFormMode::Edit {
            name: "linear".to_owned(),
            config: McpServerConfig {
                enabled: true,
                transport: stdio(),
            },
        };
        assert!(McpServerSave::from_form(&edit, &draft, &names(&["linear"])).is_ok());
    }

    #[test]
    fn stdio_round_trip_keeps_arguments_and_moves_a_redacted_secret() {
        let config = McpServerConfig {
            enabled: false,
            transport: McpTransport::Stdio {
                command: "notes-mcp".to_owned(),
                args: vec!["--label".to_owned(), String::new(), "two\nlines".to_owned()],
                env: vec![McpVariable {
                    name: "API_KEY".to_owned(),
                    value: String::new(),
                    sensitive: true,
                    value_redacted: true,
                    stored_as: None,
                }],
            },
        };
        let draft = McpServerDraft::from_transport("notes", &config.transport);
        assert_eq!(
            McpServerSave::from_form(
                &McpServerFormMode::Edit {
                    name: "notes".to_owned(),
                    config: config.clone(),
                },
                &draft,
                &names(&["notes"]),
            )
            .expect("valid edit")
            .config,
            config
        );

        let mut renamed = draft.clone();
        renamed.variables[0].name = "TOKEN".to_owned();
        let saved = McpServerSave::from_form(
            &McpServerFormMode::Edit {
                name: "notes".to_owned(),
                config,
            },
            &renamed,
            &names(&["notes"]),
        )
        .expect("renamed secret");
        assert_eq!(
            saved.config.transport,
            McpTransport::Stdio {
                command: "notes-mcp".to_owned(),
                args: vec!["--label".to_owned(), String::new(), "two\nlines".to_owned()],
                env: vec![McpVariable {
                    name: "TOKEN".to_owned(),
                    value: String::new(),
                    sensitive: true,
                    value_redacted: true,
                    stored_as: Some(McpVariableStoredAs {
                        server: "notes".to_owned(),
                        variable: "API_KEY".to_owned(),
                    }),
                }],
            }
        );
    }

    #[test]
    fn http_variables_and_oauth_follow_redacted_value_semantics() {
        let config = McpServerConfig {
            enabled: true,
            transport: McpTransport::Http {
                url: "https://gmailmcp.googleapis.com/mcp/v1".to_owned(),
                headers: vec![McpVariable {
                    name: "Authorization".to_owned(),
                    value: String::new(),
                    sensitive: true,
                    value_redacted: true,
                    stored_as: None,
                }],
                oauth: Some(McpOAuth {
                    client_id: "client.apps.googleusercontent.com".to_owned(),
                    issuer: None,
                    token_endpoint: None,
                    client_secret: Some(McpOAuthSecret {
                        value: String::new(),
                        sensitive: true,
                        value_redacted: true,
                        stored_as: None,
                    }),
                }),
            },
        };
        let draft = McpServerDraft::from_transport("gmail", &config.transport);
        let saved = McpServerSave::from_form(
            &McpServerFormMode::Edit {
                name: "gmail".to_owned(),
                config: config.clone(),
            },
            &draft,
            &names(&["gmail"]),
        )
        .expect("saved OAuth client");
        assert_eq!(saved.config, config);
        assert!(!saved.sign_in_after_save);

        let mut replacement = draft;
        replacement.oauth.client_secret = "replacement".to_owned();
        let replaced = McpServerSave::from_form(
            &McpServerFormMode::Edit {
                name: "gmail".to_owned(),
                config,
            },
            &replacement,
            &names(&["gmail"]),
        )
        .expect("replacement secret");
        let McpTransport::Http { oauth, .. } = replaced.config.transport else {
            panic!("HTTP transport");
        };
        assert_eq!(
            oauth.and_then(|oauth| oauth.client_secret),
            Some(McpOAuthSecret {
                value: "replacement".to_owned(),
                sensitive: true,
                value_redacted: false,
                stored_as: None,
            })
        );

        let encoded = serde_json::to_value(&saved.config).expect("settings JSON");
        assert_eq!(
            encoded,
            json!({"enabled": true, "transport": {
                "type": "http",
                "url": "https://gmailmcp.googleapis.com/mcp/v1",
                "headers": [{
                    "name": "Authorization", "value": "", "sensitive": true,
                    "valueRedacted": true
                }],
                "oauth": {
                    "clientId": "client.apps.googleusercontent.com",
                    "clientSecret": {"value": "", "sensitive": true, "valueRedacted": true}
                }
            }})
        );
        assert!(!encoded.to_string().contains("secret value"));
    }

    #[test]
    fn validation_covers_urls_headers_and_manual_oauth() {
        let mut draft = McpServerDraft::from_transport("tracker", &http());
        draft.url = "${MCP_URL:-https://tracker.example/mcp}".to_owned();
        assert_eq!(draft.problem(&HashSet::new()), None);
        draft.url = "https://mcp.${MCP_DOMAIN}:${MCP_PORT}/mcp".to_owned();
        assert_eq!(draft.problem(&HashSet::new()), None);
        draft.url = "https://mcp.1${MCP_DOMAIN}:8${MCP_PORT}/mcp".to_owned();
        assert_eq!(draft.problem(&HashSet::new()), None);
        draft.url = "tracker.example/mcp?token=${MCP_TOKEN}".to_owned();
        assert_eq!(
            draft.problem(&HashSet::new()),
            Some(McpServerFormProblem::Url(McpUrlProblem::Invalid))
        );

        draft.url = "https://tracker.example/mcp".to_owned();
        draft.variables = vec![
            McpVariableDraft {
                id: 1,
                name: "Authorization".to_owned(),
                value: "token".to_owned(),
                sensitive: true,
                saved_as: None,
            },
            McpVariableDraft {
                id: 2,
                name: "authorization".to_owned(),
                value: "other".to_owned(),
                sensitive: true,
                saved_as: None,
            },
        ];
        assert_eq!(
            draft.problem(&HashSet::new()),
            Some(McpServerFormProblem::Variable {
                id: 2,
                reason: McpVariableProblem::Duplicate,
            })
        );

        draft.variables.clear();
        draft.oauth.manual = true;
        assert_eq!(
            draft.problem(&HashSet::new()),
            Some(McpServerFormProblem::ClientId)
        );
        draft.oauth.client_id = "client".to_owned();
        draft.oauth.issuer = "ftp://issuer.example".to_owned();
        assert_eq!(
            draft.problem(&HashSet::new()),
            Some(McpServerFormProblem::Issuer)
        );
        draft.oauth.issuer.clear();
        draft.oauth.token_endpoint = "https://issuer.example/token".to_owned();
        assert_eq!(draft.problem(&HashSet::new()), None);
        draft.oauth.manual = false;
        let config = draft.config(None);
        assert!(matches!(
            config.transport,
            McpTransport::Http { oauth: None, .. }
        ));
    }

    #[test]
    fn empty_sensitive_values_need_input_unless_a_secret_is_already_saved() {
        let mut draft = McpServerDraft::from_transport("tracker", &http());
        draft.variables = vec![McpVariableDraft {
            id: 1,
            name: "Authorization".to_owned(),
            value: String::new(),
            sensitive: true,
            saved_as: None,
        }];
        assert_eq!(
            draft.problem(&HashSet::new()),
            Some(McpServerFormProblem::Variable {
                id: 1,
                reason: McpVariableProblem::Value,
            })
        );

        draft.variables[0].saved_as = Some("Authorization".to_owned());
        assert_eq!(draft.problem(&HashSet::new()), None);
        let config = draft.config(None);
        assert_eq!(
            config.transport,
            McpTransport::Http {
                url: "https://tracker.example/mcp".to_owned(),
                headers: vec![McpVariable {
                    name: "Authorization".to_owned(),
                    value: String::new(),
                    sensitive: true,
                    value_redacted: true,
                    stored_as: None,
                }],
                oauth: None,
            }
        );

        draft.variables[0].sensitive = false;
        assert_eq!(draft.problem(&HashSet::new()), None);
    }

    #[test]
    fn save_result_only_asks_for_sign_in_on_a_new_http_server() {
        let mut http_draft = McpServerDraft::from_transport("tracker", &http());
        http_draft.name = "tracker".to_owned();
        assert!(
            McpServerSave::from_form(&McpServerFormMode::Add, &http_draft, &HashSet::new())
                .expect("new HTTP server")
                .sign_in_after_save
        );
        assert!(
            !McpServerSave::from_form(
                &McpServerFormMode::Edit {
                    name: "tracker".to_owned(),
                    config: McpServerConfig {
                        enabled: true,
                        transport: http(),
                    },
                },
                &http_draft,
                &names(&["tracker"]),
            )
            .expect("edited HTTP server")
            .sign_in_after_save
        );

        let mut stdio_draft = McpServerDraft::from_transport("local", &stdio());
        stdio_draft.name = "local".to_owned();
        assert!(
            !McpServerSave::from_form(&McpServerFormMode::Add, &stdio_draft, &HashSet::new())
                .expect("new command server")
                .sign_in_after_save
        );
    }

    #[test]
    fn argument_edits_drop_blank_lines_but_keep_the_typed_text() {
        let draft = McpServerDraft {
            args: "--label\n\n two words \n".to_owned(),
            saved_args: Some(vec!["old".to_owned()]),
            ..McpServerDraft::from_transport("local", &stdio())
        };
        assert_eq!(
            draft.arguments(),
            vec!["--label".to_owned(), " two words ".to_owned()]
        );
    }
}
