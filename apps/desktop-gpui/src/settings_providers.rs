//! The Providers tab's model (`ProviderInstanceCard.tsx`, `ProviderSettingsPanel.tsx`): the
//! environment variables of one provider instance, how a row edit changes them, which rows a
//! save publishes, and the `server.updateSettings` payload that stores an instance.

use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// `ProviderAuthMethod`: one account choice the environment offers.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethod {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub account_email: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub can_remove: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthCredentialField {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub secret: bool,
}

/// `ProviderAuthInteraction`, tagged by its `type`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AuthInteraction {
    Browser {
        id: String,
        url: String,
        #[serde(default)]
        requires_consent: bool,
        #[serde(default)]
        accepts_callback: Option<bool>,
    },
    DeviceCode {
        id: String,
        url: String,
        user_code: String,
    },
    Terminal {
        id: String,
        #[serde(default)]
        output: String,
        #[serde(default)]
        output_offset: Option<u64>,
    },
    Credentials {
        id: String,
        #[serde(default)]
        fields: Vec<AuthCredentialField>,
    },
}

impl AuthInteraction {
    pub fn id(&self) -> &str {
        match self {
            Self::Browser { id, .. }
            | Self::DeviceCode { id, .. }
            | Self::Terminal { id, .. }
            | Self::Credentials { id, .. } => id,
        }
    }
}

/// `ProviderAuthState`, the initial value and each update of `provider.auth.subscribe`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthState {
    #[serde(default)]
    pub instance_id: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub flow_id: Option<String>,
    #[serde(default)]
    pub authorization_url: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub methods: Option<Vec<AuthMethod>>,
    #[serde(default)]
    pub interaction: Option<AuthInteraction>,
}

impl AuthState {
    pub fn active(&self) -> bool {
        matches!(self.phase.as_str(), "starting" | "waiting" | "verifying")
    }

    pub fn url(&self) -> Option<&str> {
        match self.interaction.as_ref() {
            Some(
                AuthInteraction::Browser { url, .. } | AuthInteraction::DeviceCode { url, .. },
            ) => Some(url),
            _ => self.authorization_url.as_deref(),
        }
    }
}

/// `ProviderInstallState`, the initial value and each update of `provider.install.subscribe`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallState {
    #[serde(default)]
    pub driver: String,
    #[serde(default)]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub downloaded_bytes: u64,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub executable_path: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub can_remove: bool,
    #[serde(default)]
    pub message: Option<String>,
}

impl InstallState {
    pub fn active(&self) -> bool {
        matches!(
            self.phase.as_str(),
            "downloading" | "extracting" | "verifying"
        )
    }
}

/// Call tokens, above every other range.
pub const TOKEN_BASE: u64 = 1 << 51;

const NAME_MAX_CHARS: usize = 128;

/// What a variable holds: a literal, or a reference the server resolves from a secret provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Secret { provider: String, reference: String },
}

/// `ProviderInstanceEnvironmentVariable` and `valueRedacted`, the marker for a stored literal the
/// server does not send back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub content: Content,
    pub sensitive: bool,
    pub redacted: Option<bool>,
}

impl Variable {
    /// `{id: provider-env-N, name: "", value: "", sensitive: true}`, the row "Add variable" makes.
    pub fn blank() -> Self {
        Self {
            name: String::new(),
            content: Content::Text(String::new()),
            sensitive: true,
            redacted: None,
        }
    }

    /// A typed value replaces a redacted one.
    pub fn with_text(mut self, text: String) -> Self {
        self.content = Content::Text(text);
        self.redacted = Some(false);
        self
    }

    /// `setVariableSecret`: a reference (or `None` for Value) drops the redaction marker.
    pub fn with_secret(mut self, secret: Option<(String, String)>) -> Self {
        self.content = match secret {
            Some((provider, reference)) => Content::Secret {
                provider,
                reference,
            },
            None => Content::Text(String::new()),
        };
        self.redacted = None;
        self
    }

    /// The lock toggle. Going sensitive keeps the marker; going plain clears it, since the saved
    /// literal cannot be shown.
    pub fn with_sensitive(mut self, sensitive: bool) -> Self {
        self.sensitive = sensitive;
        if !(sensitive && self.redacted.is_none()) {
            self.redacted = if sensitive {
                self.redacted
            } else {
                Some(false)
            };
        }
        self
    }

    pub fn is_redacted(&self) -> bool {
        self.redacted == Some(true)
    }
}

/// `ENVIRONMENT_VARIABLE_NAME_PATTERN` with the trimmed, non-empty and 128 character limits.
pub fn valid_name(name: &str) -> bool {
    let name = name.trim();
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.chars().count() <= NAME_MAX_CHARS
        && (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// `publishRows`: the rows to store, or `None` while a row with a bad name holds something the
/// user typed. A blank untouched row is skipped.
pub fn publish(rows: &[Variable]) -> Option<Vec<Variable>> {
    let mut published = Vec::new();
    for row in rows {
        let name = row.name.trim();
        if !valid_name(name) {
            let blank = name.is_empty()
                && row.content == Content::Text(String::new())
                && row.sensitive
                && row.redacted.is_none();
            if blank {
                continue;
            }
            return None;
        }
        published.push(Variable {
            name: name.to_owned(),
            ..row.clone()
        });
    }
    Some(published)
}

/// Reads a stored variable; a `secret` (or a reference as `value`) is a sensitive reference.
pub fn decode(instance: &Value) -> Vec<Variable> {
    let Some(list) = instance.get("environment").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let name = entry.get("name")?.as_str()?.to_owned();
            let reference = |value: &Value| {
                crate::secret_source::reference_of(value).map(|(provider, reference)| {
                    Content::Secret {
                        provider,
                        reference,
                    }
                })
            };
            let secret = entry
                .get("secret")
                .and_then(reference)
                .or_else(|| entry.get("value").and_then(reference));
            let (content, sensitive) = match secret {
                Some(content) => (content, true),
                None => (
                    Content::Text(entry.get("value")?.as_str().unwrap_or("").to_owned()),
                    entry.get("sensitive").and_then(Value::as_bool) == Some(true),
                ),
            };
            Some(Variable {
                name,
                content,
                sensitive,
                redacted: entry.get("valueRedacted").and_then(Value::as_bool),
            })
        })
        .collect()
}

/// The stored form: a reference is written beside an empty value.
pub fn encode(variable: &Variable) -> Value {
    let mut entry = Map::new();
    entry.insert("name".into(), json!(variable.name));
    match &variable.content {
        Content::Text(text) => {
            entry.insert("value".into(), json!(text));
        }
        Content::Secret {
            provider,
            reference,
        } => {
            entry.insert("value".into(), json!(""));
            entry.insert(
                "secret".into(),
                crate::secret_source::reference_value(provider, reference),
            );
        }
    }
    entry.insert("sensitive".into(), json!(variable.sensitive));
    if let Some(redacted) = variable.redacted
        && !matches!(variable.content, Content::Secret { .. })
    {
        entry.insert("valueRedacted".into(), json!(redacted));
    }
    Value::Object(entry)
}

/// The instance as stored once its variables are `variables`: `base` (the instance in the
/// settings, or `{driver}` for a default slot nothing configured) with `environment` replaced.
#[cfg(test)]
pub fn with_environment(base: &Value, variables: &[Variable]) -> Value {
    let mut instance = base.as_object().cloned().unwrap_or_default();
    if variables.is_empty() {
        instance.remove("environment");
    } else {
        instance.insert(
            "environment".into(),
            Value::Array(variables.iter().map(encode).collect()),
        );
    }
    Value::Object(instance)
}

/// The `server.updateSettings` payload that stores one instance (`persistInstance`).
pub fn upsert_payload(instance_id: &str, instance: &Value) -> Value {
    json!({
        "patch": {},
        "providerInstanceMutation": {
            "operation": "upsert",
            "instanceId": instance_id,
            "instance": instance,
        },
    })
}

/// The settings with `instance` stored, to show a save before the server answers.
pub fn apply_instance(settings: &mut Value, instance_id: &str, instance: &Value) {
    if !settings.is_object() {
        *settings = json!({});
    }
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    let stored = root.entry("providerInstances").or_insert_with(|| json!({}));
    if !stored.is_object() {
        *stored = json!({});
    }
    if let Some(stored) = stored.as_object_mut() {
        stored.insert(instance_id.to_owned(), instance.clone());
    }
}

/// `ServerProviderUpdateInput`; `targetVersion` is only the recommended-version install.
pub fn update_payload(driver: &str, instance_id: &str, target_version: Option<&str>) -> Value {
    let mut payload = json!({"provider": driver, "instanceId": instance_id});
    if let Some(target_version) = target_version {
        payload["targetVersion"] = json!(target_version);
    }
    payload
}

/// `AcpRegistryAcceptUrlAuthInput`.
pub fn accept_url_auth_payload(instance_id: &str, elicitation_id: &str) -> Value {
    json!({"instanceId": instance_id, "elicitationId": elicitation_id})
}

/// The instance in the settings, or `{driver}` while the default slot is unconfigured.
pub fn base_instance(settings: &Value, instance_id: &str, driver: &str) -> Value {
    settings
        .get("providerInstances")
        .and_then(|instances| instances.get(instance_id))
        .filter(|instance| instance.is_object())
        .cloned()
        .unwrap_or_else(|| json!({ "driver": driver }))
}

/// The drivers the Add provider dialog offers before its "Show more" fold.
pub const FEATURED_DRIVERS: [&str; 7] = [
    "codex",
    "claudeAgent",
    "cursor",
    "opencode",
    "antigravity",
    "muse",
    "pi",
];

/// The drivers behind "Show more".
pub const MORE_DRIVERS: [&str; 2] = ["fx", "kiro"];

/// Every regular driver the Add provider dialog offers.
pub const DRIVERS: [&str; 9] = [
    "codex",
    "claudeAgent",
    "cursor",
    "opencode",
    "antigravity",
    "muse",
    "pi",
    "fx",
    "kiro",
];

pub const ACP_REGISTRY_DRIVER: &str = "acpRegistry";

/// Registry entries that already have a first-class driver, hidden like the web dialog does.
pub const FIRST_CLASS_ACP_AGENTS: [&str; 8] = [
    "codex-acp",
    "claude-acp",
    "cursor",
    "grok-build",
    "opencode",
    "opencode-v2",
    "antigravity-acp",
    "pi-acp",
];

const INSTANCE_ID_MAX: usize = 64;
const SLUG_MAX: usize = 48;

/// The ids an instance may not take: the two built-in slots and every stored instance.
pub fn existing_ids(settings: &Value) -> HashSet<String> {
    let mut ids: HashSet<String> = ["codex", "claudeAgent"].map(str::to_owned).into();
    if let Some(stored) = settings.get("providerInstances").and_then(Value::as_object) {
        ids.extend(stored.keys().cloned());
    }
    ids
}

/// `validateInstanceId`: the message the dialog shows, or `None` when the id is usable.
pub fn validate_instance_id(id: &str, existing: &HashSet<String>) -> Option<String> {
    let id = id.trim();
    if id.is_empty() {
        return Some("Instance ID is required.".to_owned());
    }
    if id.chars().count() > INSTANCE_ID_MAX {
        return Some("Instance ID must be 64 characters or fewer.".to_owned());
    }
    let mut chars = id.chars();
    let starts = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    if !starts || !chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Some(
            "Instance ID must start with a letter and use only letters, digits, '-', or '_'."
                .to_owned(),
        );
    }
    existing
        .contains(id)
        .then(|| format!("An instance named '{id}' already exists."))
}

fn slug(label: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in label.trim().to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out.chars().take(SLUG_MAX).collect()
}

/// `deriveAvailableInstanceId`: the driver itself for a blank or default label, else
/// `<driver>_<slug>`, numbered until nothing stored has it.
pub fn derive_instance_id(
    driver: &str,
    driver_label: &str,
    label: &str,
    existing: &HashSet<String>,
) -> String {
    let base = if label.trim().is_empty() || label == driver_label {
        driver.to_owned()
    } else {
        let slug = slug(label);
        if slug.is_empty() {
            String::new()
        } else {
            format!("{driver}_{slug}")
        }
    };
    if base.is_empty() || !existing.contains(&base) {
        return base;
    }
    (2..)
        .map(|n| {
            let suffix = format!("_{n}");
            let keep: String = base.chars().take(INSTANCE_ID_MAX - suffix.len()).collect();
            format!("{keep}{suffix}")
        })
        .find(|candidate| !existing.contains(candidate))
        .unwrap_or(base)
}

/// The `server.updateSettings` payload that adds a plain instance.
#[cfg(test)]
pub fn create_payload(instance_id: &str, driver: &str, label: &str) -> Value {
    let mut instance = json!({ "driver": driver, "enabled": true });
    if !label.trim().is_empty() {
        instance["displayName"] = json!(label.trim());
    }
    if driver == "codex" {
        instance["config"] = json!({ "setupMode": "existing" });
    }
    json!({
        "patch": {},
        "providerInstanceMutation": {
            "operation": "create",
            "instanceId": instance_id,
            "instance": instance,
        },
    })
}

/// The `server.updateSettings` payload that adds a fully configured instance.
pub fn create_instance_payload(instance_id: &str, instance: &Value) -> Value {
    json!({
        "patch": {},
        "providerInstanceMutation": {
            "operation": "create",
            "instanceId": instance_id,
            "instance": instance,
        },
    })
}

/// The instance an Add provider wizard creates. Codex always uses an existing CLI home; managed
/// ChatGPT profiles are a separate flow this client does not expose.
pub fn new_instance(
    driver: &str,
    label: &str,
    accent_color: &str,
    config: &Value,
    environment: &[Value],
) -> Value {
    let mut instance = json!({ "driver": driver, "enabled": true });
    if !label.trim().is_empty() {
        instance["displayName"] = json!(label.trim());
    }
    if let Some(accent) = crate::providers::normalize_accent(accent_color) {
        instance["accentColor"] = json!(format!("#{accent:06x}"));
    }
    let mut config = config
        .get("config")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if driver == "codex" {
        config.insert("setupMode".into(), json!("existing"));
    }
    if !config.is_empty() {
        instance["config"] = Value::Object(config);
    }
    if !environment.is_empty() {
        instance["environment"] = Value::Array(environment.to_vec());
    }
    instance
}

/// The instance with its optional top-level accent marker set.
pub fn with_accent_color(instance: &Value, accent_color: &str) -> Value {
    let mut instance = instance.clone();
    if let Some(object) = instance.as_object_mut() {
        match crate::providers::normalize_accent(accent_color) {
            Some(accent) => {
                object.insert("accentColor".into(), json!(format!("#{accent:06x}")));
            }
            None => {
                object.remove("accentColor");
            }
        }
    }
    instance
}

/// The `server.updateSettings` payload that removes an instance.
pub fn remove_payload(instance_id: &str) -> Value {
    json!({
        "patch": {},
        "providerInstanceMutation": { "operation": "remove", "instanceId": instance_id },
    })
}

/// The settings without `instance_id`, to show a removal before the server answers.
pub fn forget_instance(settings: &mut Value, instance_id: &str) {
    if let Some(stored) = settings
        .get_mut("providerInstances")
        .and_then(Value::as_object_mut)
    {
        stored.remove(instance_id);
    }
}

/// The control a Runtime row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Text,
    Password,
    Select,
}

/// One option of a select Runtime field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeOption {
    pub value: &'static str,
    pub label: &'static str,
}

/// One field of a driver's Runtime section, mirroring its `providerSettingsForm` annotations.
pub struct RuntimeField {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub placeholder: &'static str,
    pub control: Control,
    pub options: &'static [RuntimeOption],
    /// `clearWhenEmpty: "omit"`; false stores an empty string instead (`persist`).
    pub clear_when_empty: bool,
    /// A `SettingsSecretValue`: the server stores it apart and offers secret providers.
    pub secret: bool,
    /// Shown only while another field holds one of these values.
    pub visible_when: Option<(&'static str, &'static [&'static str])>,
    /// The schema's string check. An invalid value stays in the input and is not saved.
    pub accepts: Option<fn(&str) -> bool>,
}

impl RuntimeField {
    const fn text(
        key: &'static str,
        label: &'static str,
        description: &'static str,
        placeholder: &'static str,
    ) -> Self {
        Self {
            key,
            label,
            description,
            placeholder,
            control: Control::Text,
            options: &[],
            clear_when_empty: true,
            secret: false,
            visible_when: None,
            accepts: None,
        }
    }

    const fn persistent_text(
        key: &'static str,
        label: &'static str,
        description: &'static str,
        placeholder: &'static str,
    ) -> Self {
        Self {
            clear_when_empty: false,
            ..Self::text(key, label, description, placeholder)
        }
    }

    const fn secret(
        key: &'static str,
        label: &'static str,
        description: &'static str,
        placeholder: &'static str,
    ) -> Self {
        Self {
            control: Control::Password,
            secret: true,
            ..Self::text(key, label, description, placeholder)
        }
    }

    const fn select(
        key: &'static str,
        label: &'static str,
        description: &'static str,
        options: &'static [RuntimeOption],
    ) -> Self {
        Self {
            control: Control::Select,
            options,
            ..Self::text(key, label, description, "")
        }
    }
}

const CODEX_FIELDS: [RuntimeField; 4] = [
    RuntimeField::text(
        "binaryPath",
        "Binary path",
        "Path to the Codex binary used by this instance.",
        "codex",
    ),
    RuntimeField::text(
        "homePath",
        "CODEX_HOME path",
        "Custom Codex home and config directory.",
        "~/.codex",
    ),
    RuntimeField::text(
        "shadowHomePath",
        "Shadow home path",
        "Account-specific Codex home. Keeps auth.json separate while sharing state from CODEX_HOME.",
        "~/.codex-t3/personal",
    ),
    RuntimeField::text(
        "launchArgs",
        "Launch arguments",
        "Additional CLI arguments passed to codex app-server on session start.",
        "",
    ),
];

const CLAUDE_FIELDS: [RuntimeField; 5] = [
    RuntimeField::text(
        "binaryPath",
        "Binary path",
        "Path to the Claude binary used by this instance.",
        "claude",
    ),
    RuntimeField::text(
        "homePath",
        "CLAUDE_CONFIG_DIR path",
        "Custom Claude home and config directory. Keeps .claude.json and .claude separate.",
        "~/.claude",
    ),
    RuntimeField {
        accepts: Some(valid_auto_compact_window),
        ..RuntimeField::text(
            "autoCompactWindow",
            "Auto-compact after",
            "Compact after 100,000 to 1,000,000 tokens. Leave empty to use Claude's default.",
            "e.g. 300000",
        )
    },
    RuntimeField::select(
        "idleCompaction",
        "Compact idle threads",
        "When to compact an idle thread over 200,000 tokens: after you return, just before its prompt cache expires, or never. Overrides the default in Providers > Advanced.",
        &[
            RuntimeOption {
                value: "default",
                label: "Use default",
            },
            RuntimeOption {
                value: "onReturn",
                label: "When you return",
            },
            RuntimeOption {
                value: "beforeCacheExpires",
                label: "Before the cache expires (beta)",
            },
            RuntimeOption {
                value: "off",
                label: "Never",
            },
        ],
    ),
    RuntimeField::text(
        "launchArgs",
        "Launch arguments",
        "Additional CLI arguments passed on session start.",
        "e.g. --chrome",
    ),
];

const ANTIGRAVITY_AUTH_METHODS: [RuntimeOption; 4] = [
    RuntimeOption {
        value: "oauth-personal",
        label: "Google account",
    },
    RuntimeOption {
        value: "oauth-business",
        label: "Gemini Enterprise",
    },
    RuntimeOption {
        value: "gemini-api-key",
        label: "Gemini API key",
    },
    RuntimeOption {
        value: "agent-platform",
        label: "Agent Platform (Vertex AI)",
    },
];

const ANTIGRAVITY_FIELDS: [RuntimeField; 5] = [
    RuntimeField::select(
        "authMethod",
        "Sign-in method",
        "Google account and Gemini Enterprise use your existing plan. Gemini API key and Agent Platform charge per use to your key or Google Cloud project.",
        &ANTIGRAVITY_AUTH_METHODS,
    ),
    RuntimeField {
        visible_when: Some(("authMethod", &["gemini-api-key", "agent-platform"])),
        ..RuntimeField::secret(
            "apiKey",
            "API key",
            "Gemini or Vertex AI express key. Stored separately on the host.",
            "Optional",
        )
    },
    RuntimeField {
        visible_when: Some(("authMethod", &["oauth-business", "agent-platform"])),
        ..RuntimeField::text(
            "gcpProject",
            "GCP project",
            "Required for Gemini Enterprise. Agent Platform uses it when no API key is set.",
            "my-project-id",
        )
    },
    RuntimeField {
        visible_when: Some(("authMethod", &["oauth-business", "agent-platform"])),
        ..RuntimeField::text(
            "gcpLocation",
            "GCP location",
            "Region for Gemini Enterprise or Agent Platform.",
            "us-central1",
        )
    },
    RuntimeField::persistent_text(
        "binaryPath",
        "Binary path",
        "Custom ACP executable. Leave empty to select automatically.",
        "Automatic",
    ),
];

const FX_FIELDS: [RuntimeField; 1] = [RuntimeField::text(
    "binaryPath",
    "Binary path",
    "Path to the fx binary. All fx instances on this machine share its fx login.",
    "fx",
)];

const KIRO_FIELDS: [RuntimeField; 1] = [RuntimeField::text(
    "binaryPath",
    "Binary path",
    "Path to the Kiro CLI binary.",
    "kiro-cli",
)];

const MUSE_FIELDS: [RuntimeField; 1] = [RuntimeField::text(
    "binaryPath",
    "Binary path",
    "Path to the Muse Code binary on this environment. Sign in with muse login on that host.",
    "muse",
)];

const OPENCODE_FIELDS: [RuntimeField; 3] = [
    RuntimeField::text(
        "binaryPath",
        "Binary path",
        "Path to the OpenCode binary.",
        "opencode",
    ),
    RuntimeField::text(
        "serverUrl",
        "Server URL",
        "Leave blank to let T3 Code spawn the server when needed.",
        "http://127.0.0.1:4096",
    ),
    RuntimeField::secret(
        "serverPassword",
        "Server password",
        "Stored separately on the host.",
        "Optional",
    ),
];

const PI_FIELDS: [RuntimeField; 2] = [
    RuntimeField::text(
        "binaryPath",
        "Binary path",
        "Path to the Pi coding agent binary.",
        "pi",
    ),
    RuntimeField::text(
        "launchArgs",
        "Launch arguments",
        "Additional CLI arguments passed to pi --mode rpc on session start.",
        "",
    ),
];

const ACP_REGISTRY_FIELDS: [RuntimeField; 4] = [
    RuntimeField::select(
        "source",
        "ACP source",
        "",
        &[
            RuntimeOption {
                value: "registry",
                label: "ACP Registry",
            },
            RuntimeOption {
                value: "local",
                label: "Local command",
            },
        ],
    ),
    RuntimeField::persistent_text(
        "agentId",
        "Registry agent ID",
        "Agent identifier from the official ACP Registry, for example 'devin'.",
        "devin",
    ),
    RuntimeField::text(
        "commandPath",
        "Executable override",
        "Executable on this environment. For registry agents, this overrides the distribution executable while keeping its arguments and environment.",
        "Registry default",
    ),
    RuntimeField::text(
        "authMethodId",
        "Authentication method",
        "Optional ACP authentication method ID. By default, the first agent-managed method is selected.",
        "auto",
    ),
];

/// `CLAUDE_AUTO_COMPACT_WINDOW_PATTERN`: empty, a six-digit non-zero number, or 1000000.
pub fn valid_auto_compact_window(value: &str) -> bool {
    value.is_empty()
        || value == "1000000"
        || (value.len() == 6
            && value
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_digit() && first != '0')
            && value.chars().all(|c| c.is_ascii_digit()))
}

/// The Runtime fields this client knows; other drivers keep what the server stored.
pub fn runtime_fields(driver: &str) -> &'static [RuntimeField] {
    match driver {
        "codex" => &CODEX_FIELDS,
        "claudeAgent" => &CLAUDE_FIELDS,
        "antigravity" => &ANTIGRAVITY_FIELDS,
        "fx" => &FX_FIELDS,
        "kiro" => &KIRO_FIELDS,
        "muse" => &MUSE_FIELDS,
        "opencode" => &OPENCODE_FIELDS,
        "pi" => &PI_FIELDS,
        "acpRegistry" => &ACP_REGISTRY_FIELDS,
        _ => &[],
    }
}

/// Drivers with a `ProviderClientDefinition`, even when their form has no Runtime fields.
pub fn has_settings_form(driver: &str) -> bool {
    matches!(
        driver,
        "codex"
            | "claudeAgent"
            | "cursor"
            | "fx"
            | "opencode"
            | "antigravity"
            | "kiro"
            | "muse"
            | "pi"
            | "acpRegistry"
    )
}

/// `readsUsage` on the web: the drivers with a usage presentation.
pub fn reads_usage(driver: &str) -> bool {
    matches!(
        driver,
        "codex" | "claudeAgent" | "grok" | "cursor" | "opencode" | "antigravity" | "pi" | "muse"
    )
}

/// The badge a driver's client definition carries, when the snapshot has none.
pub fn driver_badge(driver: &str) -> Option<&'static str> {
    match driver {
        "kiro" => Some("Early Access"),
        _ => None,
    }
}

/// A Runtime field as stored, or empty.
pub fn runtime_value(instance: &Value, key: &str) -> String {
    instance["config"][key].as_str().unwrap_or("").to_owned()
}

/// The value a select shows: an unset key falls back to its first option.
pub fn runtime_select_value(instance: &Value, field: &RuntimeField) -> String {
    let stored = runtime_value(instance, field.key);
    if !stored.is_empty() || field.options.iter().any(|option| option.value == stored) {
        return stored;
    }
    field
        .options
        .first()
        .map_or("", |option| option.value)
        .to_owned()
}

/// Whether a Runtime field belongs on the form for `driver` and the stored config.
pub fn runtime_field_visible(driver: &str, stored: &Value, spec: &RuntimeField) -> bool {
    if driver == ACP_REGISTRY_DRIVER && spec.key != "source" && spec.key != "commandPath" {
        let local = runtime_fields(driver)
            .iter()
            .find(|candidate| candidate.key == "source")
            .is_some_and(|source| runtime_select_value(stored, source) == "local");
        if local {
            return false;
        }
    }
    let Some((controller, values)) = spec.visible_when else {
        return true;
    };
    let configured = if spec.secret {
        crate::secret_source::is_set(&runtime_secret_saved(stored, spec.key))
    } else {
        !runtime_value(stored, spec.key).is_empty()
    };
    if configured {
        return true;
    }
    let Some(controller) = runtime_fields(driver)
        .iter()
        .find(|candidate| candidate.key == controller)
    else {
        return true;
    };
    values.contains(&runtime_select_value(stored, controller).as_str())
}

/// Whether another instance already uses this ACP Registry agent.
pub fn acp_registry_agent_configured(settings: &Value, agent_id: &str) -> bool {
    settings
        .get("providerInstances")
        .and_then(Value::as_object)
        .is_some_and(|instances| {
            instances.values().any(|instance| {
                instance.get("driver").and_then(Value::as_str) == Some(ACP_REGISTRY_DRIVER)
                    && instance["config"]["source"].as_str() != Some("local")
                    && instance["config"]["agentId"].as_str() == Some(agent_id)
            })
        })
}

/// Only the official registry CDN may supply an agent icon.
pub fn official_acp_registry_icon_url(icon: &str) -> Option<String> {
    let url = url::Url::parse(icon).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("cdn.agentclientprotocol.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

fn config_object(instance: &Value) -> Option<serde_json::Map<String, Value>> {
    instance.get("config").and_then(Value::as_object).cloned()
}

fn with_config(mut instance: Value, config: serde_json::Map<String, Value>) -> Value {
    if let Some(object) = instance.as_object_mut() {
        if config.is_empty() {
            object.remove("config");
        } else {
            object.insert("config".into(), Value::Object(config));
        }
    }
    instance
}

/// The literal launch arguments of a local ACP Registry instance, in order.
pub fn command_args(instance: &Value) -> Vec<String> {
    instance
        .get("config")
        .and_then(|config| config.get("commandArgs"))
        .and_then(Value::as_array)
        .map(|args| {
            args.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// `instance` with its literal launch arguments replaced. Always stores the array, even empty,
/// matching the web editor; every other config key is preserved.
pub fn with_command_args(instance: &Value, args: &[String]) -> Value {
    let mut config = config_object(instance).unwrap_or_default();
    config.insert("commandArgs".to_owned(), json!(args));
    with_config(instance.clone(), config)
}

/// `instance` with one Runtime field set. An empty value drops the key unless the field persists it.
pub fn with_runtime(instance: &Value, key: &str, value: &str) -> Value {
    let mut config = config_object(instance).unwrap_or_default();
    let value = value.trim();
    if value.is_empty() {
        config.remove(key);
    } else {
        config.insert(key.to_owned(), json!(value));
    }
    with_config(instance.clone(), config)
}

/// `instance` with a Runtime field set from its form control.
pub fn with_runtime_field(instance: &Value, field: &RuntimeField, value: &str) -> Value {
    if field.control == Control::Select {
        let mut config = config_object(instance).unwrap_or_default();
        if field
            .options
            .first()
            .is_some_and(|first| first.value == value)
        {
            config.remove(field.key);
        } else {
            config.insert(field.key.to_owned(), json!(value));
        }
        return with_config(instance.clone(), config);
    }
    if field.clear_when_empty {
        return with_runtime(instance, field.key, value);
    }
    let mut config = config_object(instance).unwrap_or_default();
    let value = value.trim();
    if value.is_empty() {
        config.insert(field.key.to_owned(), json!(""));
    } else {
        config.insert(field.key.to_owned(), json!(value));
    }
    with_config(instance.clone(), config)
}

/// The stored value of a secret Runtime field, as `SecretField::load` reads it.
pub fn runtime_secret_saved(instance: &Value, key: &str) -> Value {
    let Some(value) = instance.get("config").and_then(|config| config.get(key)) else {
        return Value::Null;
    };
    if crate::secret_source::reference_of(value).is_some() {
        return value.clone();
    }
    match value.as_str() {
        Some(crate::secret_source::REDACTED) => crate::secret_source::stored_literal(),
        Some(text) if !text.is_empty() => Value::String(text.to_owned()),
        _ => Value::Null,
    }
}

/// Whether `submission` is what the secret Runtime field already stores.
pub fn runtime_secret_matches(instance: &Value, key: &str, submission: &Option<Value>) -> bool {
    let saved = runtime_secret_saved(instance, key);
    match submission {
        Some(value) => value == &saved,
        None => !crate::secret_source::is_set(&saved),
    }
}

/// `instance` with a secret Runtime field replaced by a literal, a reference, or nothing.
pub fn with_runtime_secret(instance: &Value, key: &str, value: Option<Value>) -> Value {
    let mut config = config_object(instance).unwrap_or_default();
    match value {
        Some(value @ Value::Object(_)) => {
            config.insert(key.to_owned(), value);
        }
        Some(Value::String(text)) if !text.trim().is_empty() => {
            config.insert(key.to_owned(), json!(text.trim()));
        }
        _ => {
            config.remove(key);
        }
    }
    with_config(instance.clone(), config)
}

/// A driver's Setup environment field (`ProviderEnvironmentField`).
#[derive(Clone, Copy)]
pub struct EnvironmentField {
    pub name: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub placeholder: &'static str,
    pub sensitive: bool,
}

const CURSOR_ENV_FIELDS: [EnvironmentField; 1] = [EnvironmentField {
    name: "CURSOR_API_KEY",
    label: "Grok Build API key",
    description: "Optional. Overrides browser sign-in for this provider.",
    placeholder: "Paste API key",
    sensitive: true,
}];

const KIRO_ENV_FIELDS: [EnvironmentField; 1] = [EnvironmentField {
    name: "KIRO_API_KEY",
    label: "Kiro API key",
    description: "Optional. Signs in without `kiro-cli login` (Kiro Pro and above).",
    placeholder: "Paste API key",
    sensitive: true,
}];

/// The dedicated environment fields this client knows, kept out of the generic Variables list.
pub fn environment_fields(driver: &str) -> &'static [EnvironmentField] {
    match driver {
        "cursor" => &CURSOR_ENV_FIELDS,
        "kiro" => &KIRO_ENV_FIELDS,
        _ => &[],
    }
}

pub fn environment_field_names(driver: &str) -> impl Iterator<Item = &'static str> {
    environment_fields(driver).iter().map(|field| field.name)
}

/// The stored entry of one dedicated environment field.
pub fn environment_entry(instance: &Value, name: &str) -> Option<Value> {
    instance
        .get("environment")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("name").and_then(Value::as_str) == Some(name))
        .cloned()
}

/// What a dedicated field's control loads: a reference, a stored literal, or nothing.
pub fn environment_field_saved(instance: &Value, name: &str) -> Value {
    let Some(entry) = environment_entry(instance, name) else {
        return Value::Null;
    };
    if let Some(secret) = entry.get("secret")
        && crate::secret_source::reference_of(secret).is_some()
    {
        return secret.clone();
    }
    if let Some(value) = entry.get("value")
        && crate::secret_source::reference_of(value).is_some()
    {
        return value.clone();
    }
    if entry.get("valueRedacted").and_then(Value::as_bool) == Some(true) {
        return crate::secret_source::stored_literal();
    }
    match entry.get("value").and_then(Value::as_str) {
        Some(text) if !text.is_empty() => Value::String(text.to_owned()),
        _ => Value::Null,
    }
}

pub fn environment_field_matches(instance: &Value, name: &str, submission: &Option<Value>) -> bool {
    let saved = environment_field_saved(instance, name);
    match submission {
        Some(value) => value == &saved,
        None => !crate::secret_source::is_set(&saved),
    }
}

/// `instance` with a dedicated environment field replaced by a literal, a reference, or nothing.
pub fn with_environment_field(
    instance: &Value,
    field: &EnvironmentField,
    value: Option<Value>,
) -> Value {
    let mut instance = instance.clone();
    let mut environment: Vec<Value> = instance
        .get("environment")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    environment.retain(|entry| entry.get("name").and_then(Value::as_str) != Some(field.name));
    let entry = match value {
        Some(Value::Object(reference)) => Some(json!({
            "name": field.name,
            "value": "",
            "sensitive": true,
            "secret": Value::Object(reference),
        })),
        Some(Value::String(text)) if !text.trim().is_empty() => Some(json!({
            "name": field.name,
            "value": text.trim(),
            "sensitive": field.sensitive,
        })),
        _ => None,
    };
    environment.extend(entry);
    if let Some(object) = instance.as_object_mut() {
        if environment.is_empty() {
            object.remove("environment");
        } else {
            object.insert("environment".into(), Value::Array(environment));
        }
    }
    instance
}

/// The generic Variables list, without the driver's dedicated environment fields.
pub fn decode_variables(instance: &Value, driver: &str) -> Vec<Variable> {
    let dedicated: Vec<&str> = environment_field_names(driver).collect();
    decode(instance)
        .into_iter()
        .filter(|variable| !dedicated.contains(&variable.name.as_str()))
        .collect()
}

/// `instance` with the generic Variables list stored, keeping its dedicated environment fields.
pub fn with_variables(instance: &Value, driver: &str, variables: &[Variable]) -> Value {
    let dedicated: Vec<&str> = environment_field_names(driver).collect();
    let mut environment: Vec<Value> = instance
        .get("environment")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| {
            entry
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| dedicated.contains(&name))
        })
        .collect();
    environment.extend(variables.iter().map(encode));
    let mut next = instance.clone();
    if let Some(object) = next.as_object_mut() {
        if environment.is_empty() {
            object.remove("environment");
        } else {
            object.insert("environment".into(), Value::Array(environment));
        }
    }
    next
}
#[cfg(test)]
mod tests {
    use super::*;

    fn plain(name: &str, value: &str) -> Variable {
        Variable {
            name: name.to_owned(),
            content: Content::Text(value.to_owned()),
            sensitive: false,
            redacted: None,
        }
    }

    #[test]
    fn names_follow_the_web_pattern() {
        for ok in ["API_KEY", "_x", "a1", " PADDED "] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", "  ", "1ABC", "A-B", "A B", &"A".repeat(129)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(valid_name(&"A".repeat(128)));
    }

    #[test]
    fn a_literal_encodes_with_its_flags() {
        let secret = Variable {
            name: "API_KEY".into(),
            content: Content::Text("abc".into()),
            sensitive: true,
            redacted: Some(false),
        };
        assert_eq!(
            encode(&secret),
            json!({"name": "API_KEY", "value": "abc", "sensitive": true, "valueRedacted": false})
        );
        assert_eq!(
            encode(&plain("MODE", "fast")),
            json!({"name": "MODE", "value": "fast", "sensitive": false})
        );
    }

    #[test]
    fn a_reference_encodes_beside_an_empty_value() {
        let variable = Variable {
            name: "API_KEY".into(),
            content: Content::Secret {
                provider: "vault".into(),
                reference: "op://Vault/item/FIELD".into(),
            },
            sensitive: true,
            redacted: Some(true),
        };
        assert_eq!(
            encode(&variable),
            json!({
                "name": "API_KEY",
                "value": "",
                "sensitive": true,
                "secret": {"provider": "vault", "reference": "op://Vault/item/FIELD"},
            })
        );
    }

    #[test]
    fn decode_reads_the_stored_and_the_inline_reference() {
        let reference = json!({"provider": "vault", "reference": "op://Vault/item/FIELD"});
        let instance = json!({"driver": "codex", "environment": [
            {"name": "A", "value": "", "sensitive": false, "secret": reference},
            {"name": "B", "value": reference, "sensitive": false},
            {"name": "C", "value": "", "sensitive": true, "valueRedacted": true},
            {"name": "D", "value": "x"},
        ]});
        let rows = decode(&instance);
        let secret = Content::Secret {
            provider: "vault".into(),
            reference: "op://Vault/item/FIELD".into(),
        };
        assert_eq!((&rows[0].content, rows[0].sensitive), (&secret, true));
        assert_eq!((&rows[1].content, rows[1].sensitive), (&secret, true));
        assert!(rows[2].sensitive && rows[2].is_redacted());
        assert_eq!(rows[3], plain("D", "x"));
    }

    #[test]
    fn a_decoded_row_encodes_back_the_same() {
        let stored = json!({"driver": "codex", "environment": [
            {"name": "A", "value": "", "sensitive": true, "valueRedacted": true},
            {"name": "B", "value": "x", "sensitive": false},
        ]});
        assert_eq!(
            with_environment(&stored, &decode(&stored)),
            stored,
            "unchanged rows round-trip"
        );
    }

    #[test]
    fn typing_replaces_a_redacted_value() {
        let redacted = Variable {
            name: "API_KEY".into(),
            content: Content::Text(String::new()),
            sensitive: true,
            redacted: Some(true),
        };
        let typed = redacted.with_text("new".into());
        assert_eq!(typed.redacted, Some(false));
        assert_eq!(typed.content, Content::Text("new".into()));
    }

    #[test]
    fn the_lock_toggle_keeps_or_clears_the_marker() {
        let redacted = Variable {
            sensitive: true,
            redacted: Some(true),
            ..Variable::blank()
        };
        assert_eq!(redacted.clone().with_sensitive(true).redacted, Some(true));
        assert_eq!(redacted.with_sensitive(false).redacted, Some(false));
        let fresh = Variable::blank();
        assert_eq!(fresh.clone().with_sensitive(true).redacted, None);
        let plain = fresh.with_sensitive(false);
        assert_eq!((plain.sensitive, plain.redacted), (false, Some(false)));
        assert_eq!(plain.with_sensitive(true).redacted, Some(false));
    }

    #[test]
    fn a_secret_drops_the_marker_and_value_clears_it() {
        let row = Variable {
            redacted: Some(true),
            ..Variable::blank()
        };
        let picked = row
            .clone()
            .with_secret(Some(("vault".into(), "op://V/i/F".into())));
        assert_eq!(picked.redacted, None);
        assert!(matches!(picked.content, Content::Secret { .. }));
        let cleared = picked.with_secret(None);
        assert_eq!(cleared.content, Content::Text(String::new()));
    }

    #[test]
    fn publishing_skips_blank_rows_and_stops_on_a_bad_name() {
        let blank = Variable::blank();
        let good = plain(" MODE ", "fast");
        let rows = publish(&[blank.clone(), good.clone()]).expect("publishes");
        assert_eq!(rows, vec![plain("MODE", "fast")]);

        let typed_value = Variable {
            content: Content::Text("abc".into()),
            ..Variable::blank()
        };
        assert_eq!(publish(&[good.clone(), typed_value]), None);
        assert_eq!(
            publish(&[plain("", "")]),
            None,
            "a plain empty row was touched"
        );
        assert_eq!(publish(&[plain("1BAD", "")]), None);
        let marked = Variable {
            redacted: Some(false),
            ..Variable::blank()
        };
        assert_eq!(publish(&[marked]), None);
    }

    #[test]
    fn the_payload_replaces_the_environment_only() {
        let base = json!({"driver": "codex", "displayName": "Work", "config": {"k": 1},
            "environment": [{"name": "OLD", "value": "x", "sensitive": false}]});
        let instance = with_environment(&base, &[plain("MODE", "fast")]);
        assert_eq!(instance["displayName"], "Work");
        assert_eq!(instance["config"], json!({"k": 1}));
        assert_eq!(instance["environment"].as_array().map(Vec::len), Some(1));
        let payload = upsert_payload("codex_work", &instance);
        assert_eq!(payload["patch"], json!({}));
        assert_eq!(
            payload["providerInstanceMutation"]["operation"],
            json!("upsert")
        );
        assert_eq!(
            payload["providerInstanceMutation"]["instanceId"],
            json!("codex_work")
        );
        assert!(with_environment(&base, &[]).get("environment").is_none());
    }

    #[test]
    fn an_unconfigured_slot_starts_from_its_driver() {
        let settings =
            json!({"providerInstances": {"codex": {"driver": "codex", "enabled": false}}});
        assert_eq!(
            base_instance(&settings, "claudeAgent", "claudeAgent"),
            json!({"driver": "claudeAgent"})
        );
        assert_eq!(base_instance(&settings, "codex", "codex")["enabled"], false);
        let mut shown = settings.clone();
        apply_instance(&mut shown, "claudeAgent", &json!({"driver": "claudeAgent"}));
        assert!(shown["providerInstances"]["claudeAgent"].is_object());
    }

    fn ids(list: &[&str]) -> HashSet<String> {
        list.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn instance_ids_follow_the_web_rules() {
        let taken = ids(&["codex", "claudeAgent", "codex_work"]);
        assert_eq!(
            validate_instance_id(" ", &taken).as_deref(),
            Some("Instance ID is required.")
        );
        assert_eq!(
            validate_instance_id(&"a".repeat(65), &taken).as_deref(),
            Some("Instance ID must be 64 characters or fewer.")
        );
        for bad in ["1abc", "a b", "-a"] {
            assert!(validate_instance_id(bad, &taken).is_some_and(|m| m.contains("start with")));
        }
        assert_eq!(
            validate_instance_id("codex_work", &taken).as_deref(),
            Some("An instance named 'codex_work' already exists.")
        );
        assert_eq!(validate_instance_id("cursor_two-b", &taken), None);
    }

    #[test]
    fn derived_ids_number_past_taken_ones() {
        let taken = ids(&["codex", "codex_work", "codex_work_2"]);
        assert_eq!(derive_instance_id("cursor", "Cursor", "", &taken), "cursor");
        assert_eq!(
            derive_instance_id("cursor", "Cursor", "Cursor", &taken),
            "cursor"
        );
        assert_eq!(derive_instance_id("codex", "Codex", "", &taken), "codex_2");
        assert_eq!(
            derive_instance_id("codex", "Codex", "Work", &taken),
            "codex_work_3"
        );
        assert_eq!(
            derive_instance_id("codex", "Codex", "My  Team's Key!", &taken),
            "codex_my_team_s_key"
        );
        assert_eq!(derive_instance_id("codex", "Codex", "***", &taken), "");
    }

    #[test]
    fn create_and_remove_payloads_match_the_contract() {
        let create = create_payload("codex_work", "codex", " Work ");
        let mutation = &create["providerInstanceMutation"];
        assert_eq!(mutation["operation"], "create");
        assert_eq!(mutation["instanceId"], "codex_work");
        assert_eq!(mutation["instance"]["displayName"], "Work");
        assert_eq!(mutation["instance"]["config"]["setupMode"], "existing");
        let plain = create_payload("cursor", "cursor", "  ");
        assert!(plain["providerInstanceMutation"]["instance"]["displayName"].is_null());
        assert!(plain["providerInstanceMutation"]["instance"]["config"].is_null());
        let remove = remove_payload("codex_work");
        assert_eq!(remove["providerInstanceMutation"]["operation"], "remove");
        let mut settings = json!({"providerInstances": {"codex_work": {"driver": "codex"}}});
        forget_instance(&mut settings, "codex_work");
        assert_eq!(settings["providerInstances"], json!({}));
    }

    #[test]
    fn update_and_auth_payloads_match_the_scoped_contracts() {
        assert_eq!(
            update_payload("codex", "codex_work", None),
            json!({"provider": "codex", "instanceId": "codex_work"})
        );
        assert_eq!(
            update_payload("codex", "codex_work", Some("1.5.0")),
            json!({
                "provider": "codex",
                "instanceId": "codex_work",
                "targetVersion": "1.5.0"
            })
        );
        assert_eq!(
            accept_url_auth_payload("acpRegistry_antigravity", "google-login-1"),
            json!({
                "instanceId": "acpRegistry_antigravity",
                "elicitationId": "google-login-1"
            })
        );
    }

    #[test]
    fn runtime_fields_drop_empty_values() {
        let base = json!({"driver": "codex", "config": {"binaryPath": "codex"}});
        let set = with_runtime(&base, "homePath", " ~/.codex ");
        assert_eq!(runtime_value(&set, "homePath"), "~/.codex");
        assert_eq!(runtime_value(&set, "binaryPath"), "codex");
        let cleared = with_runtime(&set, "binaryPath", "  ");
        assert!(cleared["config"].get("binaryPath").is_none());
        assert_eq!(
            runtime_fields("claudeAgent")[1].label,
            "CLAUDE_CONFIG_DIR path"
        );
        assert!(runtime_fields("cursor").is_empty());
    }

    #[test]
    fn runtime_fields_cover_the_web_driver_forms() {
        let keys = |driver: &str| {
            runtime_fields(driver)
                .iter()
                .map(|field| field.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            keys("claudeAgent"),
            [
                "binaryPath",
                "homePath",
                "autoCompactWindow",
                "idleCompaction",
                "launchArgs"
            ]
        );
        assert_eq!(
            keys("opencode"),
            ["binaryPath", "serverUrl", "serverPassword"]
        );
        assert_eq!(keys("pi"), ["binaryPath", "launchArgs"]);
        assert_eq!(keys("fx"), ["binaryPath"]);
        assert_eq!(keys("kiro"), ["binaryPath"]);
        assert_eq!(keys("muse"), ["binaryPath"]);
        assert_eq!(
            keys("antigravity"),
            [
                "authMethod",
                "apiKey",
                "gcpProject",
                "gcpLocation",
                "binaryPath"
            ]
        );
        assert!(has_settings_form("cursor"));
        assert!(!has_settings_form("grok"));
        assert!(reads_usage("cursor"));
        assert!(!reads_usage("kiro"));
        assert_eq!(driver_badge("kiro"), Some("Early Access"));
    }

    #[test]
    fn auto_compact_window_rejects_values_the_schema_rejects() {
        for ok in ["", "100000", "300000", "999999", "1000000"] {
            assert!(valid_auto_compact_window(ok), "{ok}");
        }
        for bad in [
            "0", "99999", "1000001", "12345", "1234567", "30000a", " 300000 ",
        ] {
            assert!(!valid_auto_compact_window(bad), "{bad}");
        }
    }

    #[test]
    fn selects_and_persistent_fields_follow_the_web_writes() {
        let idle = runtime_fields("claudeAgent")
            .iter()
            .find(|field| field.key == "idleCompaction")
            .unwrap();
        let base = json!({"driver": "claudeAgent"});
        assert_eq!(runtime_select_value(&base, idle), "default");
        let set = with_runtime_field(&base, idle, "onReturn");
        assert_eq!(set["config"]["idleCompaction"], "onReturn");
        assert_eq!(runtime_select_value(&set, idle), "onReturn");
        let default = with_runtime_field(&set, idle, "default");
        assert!(default["config"].get("idleCompaction").is_none());

        let binary = runtime_fields("antigravity")
            .iter()
            .find(|field| field.key == "binaryPath")
            .unwrap();
        let persisted = with_runtime_field(&base, binary, "  ");
        assert_eq!(persisted["config"]["binaryPath"], "");
    }

    #[test]
    fn secret_runtime_values_keep_references_and_redaction() {
        let base = json!({"driver": "opencode", "config": {
            "serverPassword": crate::secret_source::REDACTED,
        }});
        let saved = runtime_secret_saved(&base, "serverPassword");
        assert_eq!(saved, crate::secret_source::stored_literal());
        assert!(!runtime_secret_matches(&base, "serverPassword", &None));
        assert!(runtime_secret_matches(
            &base,
            "serverPassword",
            &Some(saved.clone())
        ));

        let reference = crate::secret_source::reference_value("work", "prod/opencode#password");
        let set = with_runtime_secret(&base, "serverPassword", Some(reference.clone()));
        assert_eq!(set["config"]["serverPassword"], reference);
        assert!(runtime_secret_matches(
            &set,
            "serverPassword",
            &Some(reference)
        ));
        let literal = with_runtime_secret(&set, "serverPassword", Some(json!(" secret ")));
        assert_eq!(literal["config"]["serverPassword"], "secret");
        let cleared = with_runtime_secret(&literal, "serverPassword", None);
        assert!(cleared.get("config").is_none());
    }

    #[test]
    fn dedicated_environment_fields_stay_out_of_the_generic_list() {
        let base = json!({"driver": "kiro", "environment": [
            {"name": "KIRO_API_KEY", "value": "", "sensitive": true, "valueRedacted": true},
            {"name": "OTHER", "value": "x", "sensitive": false},
        ]});
        let generic = decode_variables(&base, "kiro");
        assert_eq!(generic, vec![plain("OTHER", "x")]);
        let round_trip = with_variables(&base, "kiro", &generic);
        assert_eq!(round_trip["environment"].as_array().map(Vec::len), Some(2));
        assert_eq!(round_trip["environment"][0]["name"], "KIRO_API_KEY");

        let field = &environment_fields("kiro")[0];
        assert_eq!(
            environment_field_saved(&base, "KIRO_API_KEY"),
            crate::secret_source::stored_literal()
        );
        assert!(!environment_field_matches(&base, "KIRO_API_KEY", &None));
        let reference = crate::secret_source::reference_value("work", "kiro/api-key");
        let set = with_environment_field(&base, field, Some(reference.clone()));
        assert_eq!(set["environment"][0]["name"], "OTHER");
        let stored = set["environment"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "KIRO_API_KEY")
            .unwrap();
        assert_eq!(stored["secret"], reference);
        assert_eq!(stored["sensitive"], true);
        assert_eq!(stored["value"], "");
        assert!(environment_field_matches(
            &set,
            "KIRO_API_KEY",
            &Some(reference)
        ));
        let removed = with_environment_field(&set, field, None);
        assert!(environment_entry(&removed, "KIRO_API_KEY").is_none());
        assert!(environment_entry(&removed, "OTHER").is_some());
    }

    #[test]
    fn the_add_wizard_lists_the_web_driver_groups() {
        assert_eq!(
            FEATURED_DRIVERS,
            [
                "codex",
                "claudeAgent",
                "cursor",
                "opencode",
                "antigravity",
                "muse",
                "pi"
            ]
        );
        assert_eq!(MORE_DRIVERS, ["fx", "kiro"]);
        assert!(DRIVERS.contains(&"cursor"));
        assert!(!DRIVERS.contains(&"grok"));
        assert!(!DRIVERS.contains(&ACP_REGISTRY_DRIVER));
    }

    #[test]
    fn a_new_instance_carries_identity_accent_and_runtime_config() {
        let config = json!({"config": {"binaryPath": "/opt/claude", "launchArgs": "--chrome"}});
        let instance = new_instance("claudeAgent", " Work ", "#1d4ed8", &config, &[]);
        assert_eq!(
            instance,
            json!({
                "driver": "claudeAgent",
                "enabled": true,
                "displayName": "Work",
                "accentColor": "#1d4ed8",
                "config": {"binaryPath": "/opt/claude", "launchArgs": "--chrome"},
            })
        );
        let payload = create_instance_payload("claudeAgent_work", &instance);
        assert_eq!(payload["patch"], json!({}));
        assert_eq!(
            payload["providerInstanceMutation"],
            json!({
                "operation": "create",
                "instanceId": "claudeAgent_work",
                "instance": instance,
            })
        );
    }

    #[test]
    fn codex_creates_always_use_the_existing_cli_home() {
        let config = json!({"config": {"setupMode": "managed", "homePath": "~/.codex"}});
        let instance = new_instance("codex", "", "", &config, &[]);
        assert_eq!(instance["config"]["setupMode"], "existing");
        assert_eq!(instance["config"]["homePath"], "~/.codex");
        assert!(instance.get("displayName").is_none());
        assert!(instance.get("accentColor").is_none());
    }

    #[test]
    fn acp_fields_follow_the_selected_source() {
        let registry = json!({"config": {"agentId": "devin"}});
        let local = json!({"config": {"source": "local"}});
        let agent = runtime_fields(ACP_REGISTRY_DRIVER)
            .iter()
            .find(|field| field.key == "agentId")
            .unwrap();
        let command = runtime_fields(ACP_REGISTRY_DRIVER)
            .iter()
            .find(|field| field.key == "commandPath")
            .unwrap();
        assert!(runtime_field_visible(ACP_REGISTRY_DRIVER, &registry, agent));
        assert!(!runtime_field_visible(ACP_REGISTRY_DRIVER, &local, agent));
        assert!(runtime_field_visible(ACP_REGISTRY_DRIVER, &local, command));
    }

    #[test]
    fn auth_state_decodes_the_supported_interactions() {
        let state: AuthState = serde_json::from_value(json!({
            "instanceId": "codex_work",
            "phase": "waiting",
            "flowId": "flow-1",
            "authorizationUrl": null,
            "methods": [{"id": "chatgpt", "name": "ChatGPT", "description": null}],
            "interaction": {
                "type": "browser",
                "id": "interaction-1",
                "url": "https://example.com/sign-in",
                "requiresConsent": true,
                "acceptsCallback": true
            }
        }))
        .unwrap();
        assert!(state.active());
        assert_eq!(state.url(), Some("https://example.com/sign-in"));
        assert_eq!(state.methods.unwrap()[0].id, "chatgpt");
        assert!(matches!(
            state.interaction,
            Some(AuthInteraction::Browser {
                requires_consent: true,
                accepts_callback: Some(true),
                ..
            })
        ));
    }

    #[test]
    fn registry_icons_are_limited_to_the_official_cdn() {
        assert_eq!(
            official_acp_registry_icon_url("https://cdn.agentclientprotocol.com/agent.svg"),
            Some("https://cdn.agentclientprotocol.com/agent.svg".to_owned())
        );
        assert_eq!(
            official_acp_registry_icon_url("https://example.com/agent.svg"),
            None
        );
        assert_eq!(
            official_acp_registry_icon_url("http://cdn.agentclientprotocol.com/agent.svg"),
            None
        );
    }
}
