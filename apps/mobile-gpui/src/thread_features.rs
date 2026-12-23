//! What an environment's config says the cards around an open thread may offer.
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Default)]
pub struct Features {
    pub moves_workspace: bool,
    pub turns_into_project: bool,
    pub shares_with_guests: bool,
    pub side_chats: bool,
    pub stops_threads: bool,
    pub links: bool,
    pub pairing_codes: bool,
    pub streams_output: bool,
    /// The host names its folders the Windows way.
    pub windows: bool,
    pub mac: bool,
    pub scripts: crate::terminal_session::Scripts,
    pub base_directory: String,
    pub sources: Vec<Source>,
    /// Every address the environment reports for itself, loopback left out.
    pub addresses: Vec<String>,
    models: HashMap<(String, String), Model>,
}

struct Model {
    name: String,
    options: Vec<Value>,
}

/// A secret provider a pending secret request can be answered from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub label: String,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    OnePassword,
    OpenBao,
    AwsSecretsManager,
}

fn matches(pattern: &str, value: &str) -> bool {
    static PATTERNS: LazyLock<HashMap<&str, regex::Regex>> = LazyLock::new(|| {
        [ACCOUNT, MOUNT, REGION, ONE_PASSWORD]
            .into_iter()
            .filter_map(|pattern| Some((pattern, regex::Regex::new(pattern).ok()?)))
            .collect()
    });
    PATTERNS
        .get(pattern)
        .is_some_and(|regex| regex.is_match(value))
}

const ACCOUNT: &str = r"^[A-Za-z0-9][A-Za-z0-9._-]*$";
const MOUNT: &str = r"^[A-Za-z0-9][A-Za-z0-9._/-]*$";
const REGION: &str = r"^[a-z]{2}(-[a-z]+)+-[0-9]+$";
const ONE_PASSWORD: &str = r"^op://[A-Za-z0-9._-](?:[A-Za-z0-9 ._-]*[A-Za-z0-9._-])?(?:/[A-Za-z0-9._-](?:[A-Za-z0-9 ._-]*[A-Za-z0-9._-])?){2,3}(?:\?[a-z-]+=[A-Za-z0-9_-]+)?$";

impl Source {
    fn read(id: &str, provider: &Value) -> Option<Self> {
        let config = &provider["config"];
        let text = |key: &str| config[key].as_str();
        let optional = |key: &str, accepts: &dyn Fn(&str) -> bool| match config.get(key) {
            None => true,
            Some(value) => value.as_str().is_some_and(accepts),
        };
        let (kind, valid) = match provider["kind"].as_str()? {
            "one_password" => (
                Kind::OnePassword,
                text("account").is_some_and(|v| v.len() <= 253 && matches(ACCOUNT, v)),
            ),
            "openbao" => (
                Kind::OpenBao,
                text("address").is_some_and(|v| {
                    v.trim().len() <= 1024
                        && url::Url::parse(v.trim())
                            .is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
                }) && optional("mount", &|v| v.len() <= 253 && matches(MOUNT, v))
                    && optional("namespace", &|v| !v.trim().is_empty() && v.len() <= 253)
                    && optional("auth", &|v| matches!(v, "token" | "env" | "cli")),
            ),
            "aws_secrets_manager" => (
                Kind::AwsSecretsManager,
                text("region").is_some_and(|v| matches(REGION, v))
                    && optional("profile", &|v| {
                        !v.is_empty()
                            && v.len() <= 64
                            && !v.starts_with('-')
                            && !v.chars().any(|c| c.is_whitespace() || c.is_control())
                    }),
            ),
            _ => return None,
        };
        valid.then(|| Self {
            id: id.to_owned(),
            label: provider["label"].as_str().unwrap_or(id).to_owned(),
            kind,
        })
    }

    pub fn placeholder(&self) -> &'static str {
        match self.kind {
            Kind::OnePassword => "op://vault/item/field",
            Kind::OpenBao => "path/to/secret#field",
            Kind::AwsSecretsManager => "prod/openai#api_key",
        }
    }

    /// The wording to show when a reference is not this source's, with `{example}` as its slot.
    pub fn invalid(&self) -> &'static str {
        match self.kind {
            Kind::OnePassword => "Use a 1Password reference like {example}.",
            Kind::OpenBao => "Use an OpenBao reference like path/to/secret#field.",
            Kind::AwsSecretsManager => {
                "Use an AWS Secrets Manager reference like name-or-arn or name-or-arn#key."
            }
        }
    }

    pub fn accepts(&self, reference: &str) -> bool {
        let reference = reference.trim();
        if reference.is_empty()
            || reference.chars().count() > 1024
            || reference.chars().any(char::is_control)
        {
            return false;
        }
        match self.kind {
            Kind::OnePassword => matches(ONE_PASSWORD, reference),
            Kind::OpenBao => reference.split_once('#').is_some_and(|(path, field)| {
                !path.is_empty() && !field.is_empty() && !path.starts_with('-')
            }),
            Kind::AwsSecretsManager => {
                let (id, key) = reference.split_once('#').unwrap_or((reference, "all"));
                !id.is_empty() && !key.is_empty() && !id.starts_with('-')
            }
        }
    }
}

/// The origin an address names, or nothing when only the same machine could reach it.
pub fn reachable(address: &str) -> Option<url::Url> {
    let url = url::Url::parse(address.trim()).ok()?;
    let local = match url.host()? {
        url::Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        url::Host::Ipv4(ip) => ip.is_loopback() || ip.is_unspecified(),
        url::Host::Ipv6(ip) => ip.is_loopback() || ip.is_unspecified(),
    };
    (!local && matches!(url.scheme(), "http" | "https")).then_some(url)
}

const EFFORTS: [&str; 7] = [
    "reasoningEffort",
    "effort",
    "reasoning",
    "variant",
    "reasoning_effort",
    "thinking_level",
    "thought_level",
];

fn option<'a>(selection: &'a Value, id: &str) -> Option<&'a Value> {
    match &selection["options"] {
        Value::Array(options) => options
            .iter()
            .find(|option| option["id"] == id)
            .map(|option| &option["value"]),
        options => options.get(id),
    }
}

impl Features {
    pub fn decode(config: &Value) -> Self {
        let capabilities = &config["environment"]["capabilities"];
        let has = |key: &str| capabilities[key] == true;
        let settings = &config["settings"];
        let mut models = HashMap::new();
        for provider in config["providers"].as_array().into_iter().flatten() {
            let Some(instance) = provider["instanceId"].as_str() else {
                continue;
            };
            for model in provider["models"].as_array().into_iter().flatten() {
                let Some(slug) = model["slug"].as_str() else {
                    continue;
                };
                let name = model["name"].as_str().unwrap_or(slug);
                let options = model["capabilities"]["optionDescriptors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|option| {
                        option["type"] == "select"
                            && (option["role"] == "reasoning"
                                || option["id"]
                                    .as_str()
                                    .is_some_and(|id| EFFORTS.contains(&id)))
                    })
                    .cloned()
                    .collect();
                models.insert(
                    (instance.to_owned(), slug.to_owned()),
                    Model {
                        name: name.to_owned(),
                        options,
                    },
                );
            }
        }
        Self {
            moves_workspace: has("threadWorkspaceMoves"),
            turns_into_project: has("threadProjectFromScratch"),
            shares_with_guests: settings["guestSharingEnabled"] == true
                && config["managedPolicy"]["limits"]["connect"] != false,
            side_chats: has("sideChats"),
            stops_threads: has("threadStop"),
            links: has("peerLinks") && settings["linkedEnvironmentsEnabled"] == true,
            pairing_codes: has("peerLinkPairingCodes"),
            streams_output: has("commandOutputStreaming"),
            windows: config["environment"]["platform"]["os"] == "windows",
            mac: config["environment"]["platform"]["os"] == "darwin",
            scripts: crate::terminal_session::Scripts::read(settings),
            base_directory: settings["addProjectBaseDirectory"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            sources: if config["secretRequestReferences"] == true {
                settings["secretProviders"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(id, provider)| Source::read(id, provider))
                    .collect()
            } else {
                Vec::new()
            },
            addresses: config["directEndpoints"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|endpoint| endpoint["httpBaseUrl"].as_str())
                .filter(|address| reachable(address).is_some())
                .map(|address| address.trim().to_owned())
                .collect(),
            models,
        }
    }

    pub fn model_name(&self, selection: &Value) -> String {
        let slug = selection["model"].as_str().unwrap_or_default();
        self.model(selection)
            .map_or_else(|| slug_name(slug), |model| model.name.clone())
    }

    fn model(&self, selection: &Value) -> Option<&Model> {
        let key = (
            selection["instanceId"].as_str()?.to_owned(),
            selection["model"].as_str()?.to_owned(),
        );
        self.models.get(&key)
    }

    /// The reasoning level the selection states, else the one the provider reported running.
    pub fn effort(&self, selection: &Value, reported: &Value) -> Option<String> {
        let options = &self.model(selection)?.options;
        let ordered = options
            .iter()
            .filter(|option| option["role"] == "reasoning")
            .chain(EFFORTS.iter().filter_map(|id| {
                options
                    .iter()
                    .find(|option| option["id"] == *id && option["role"] != "reasoning")
            }));
        for descriptor in ordered {
            let id = descriptor["id"].as_str()?;
            let explicit = option(selection, id);
            let told = (explicit.is_none()
                && selection["instanceId"] == reported["instanceId"]
                && selection["model"] == reported["model"])
                .then(|| option(reported, id))
                .flatten();
            let stated = explicit.or(told);
            if stated.is_none() && id != "variant" || stated.is_some_and(Value::is_boolean) {
                continue;
            }
            let value = stated.and_then(Value::as_str);
            let choices = descriptor["options"].as_array();
            let label = |value: &str| {
                choices?.iter().find(|choice| choice["id"] == value)?["label"].as_str()
            };
            let found = value.or(Some("t3:default")).and_then(label);
            let fallback = if told.is_some_and(|value| value == "default") {
                Some("Default")
            } else {
                (id == "variant").then_some("Unknown")
            };
            if let Some(label) = found.or(fallback) {
                return Some(label.to_owned());
            }
        }
        None
    }
}

fn slug_name(slug: &str) -> String {
    let (prefix, name) = slug.split_at(slug.rfind('/').map_or(0, |at| at + 1));
    let lower = name.to_ascii_lowercase();
    let versioned = |family: &str| {
        lower
            .strip_prefix(family)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    };
    let capital = |part: &str| {
        let mut chars = part.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(chars).collect()
        })
    };
    if versioned("gpt") {
        let mut parts = name.split('-');
        parts.next();
        let rest = parts.map(capital).collect::<Vec<_>>().join("-");
        return format!("{prefix}GPT-{rest}");
    }
    let claude = [
        "claude-opus",
        "claude-sonnet",
        "claude-haiku",
        "claude-fable",
    ];
    let families = ["gemini", "grok", "composer"];
    if !claude
        .iter()
        .chain(&families)
        .any(|family| versioned(family))
    {
        return slug.to_owned();
    }
    let mut parts: Vec<String> = name.split('-').map(capital).collect();
    let minor = parts.get(3).map_or(0, |part| {
        let end = part.find('[').unwrap_or(part.len());
        if part[..end].bytes().all(|b| b.is_ascii_digit()) {
            end
        } else {
            0
        }
    });
    if lower.starts_with("claude-") && (1..=2).contains(&minor) {
        let minor = parts.remove(3);
        parts[2] = format!("{}.{minor}", parts[2]);
    }
    format!("{prefix}{}", parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_source_is_offered_only_when_this_app_can_check_its_references() {
        let config = |on: bool| {
            json!({
                "secretRequestReferences": on,
                "settings": {"secretProviders": {
                    "work": {"kind":"one_password","label":"Work","config":{"account":"acme"}},
                    "broken": {"kind":"one_password","label":"Broken","config":{}},
                    "newer": {"kind":"unheard_of","label":"Newer","config":{}},
                    "aws": {"kind":"aws_secrets_manager","label":"AWS","config":{"region":"us-east-1"}}
                }}
            })
        };
        assert!(Features::decode(&config(false)).sources.is_empty());
        let sources = Features::decode(&config(true)).sources;
        let mut labels: Vec<_> = sources.iter().map(|s| s.label.as_str()).collect();
        labels.sort_unstable();
        assert_eq!(labels, ["AWS", "Work"]);
        let named = |label: &str| sources.iter().find(|s| s.label == label).unwrap();
        assert!(named("Work").accepts(" op://vault/my item/field "));
        assert!(!named("Work").accepts("op://vault/item"));
        assert!(named("AWS").accepts("prod/openai#api_key") && named("AWS").accepts("prod/openai"));
        assert!(!named("AWS").accepts("prod/openai#"));
    }

    #[test]
    fn an_effort_is_the_stated_one_and_never_the_catalog_default() {
        let features = Features::decode(&json!({"providers":[{"instanceId":"codex","models":[{
            "slug":"m","name":"Model","capabilities":{"optionDescriptors":[{
                "id":"effort","type":"select","currentValue":"low",
                "options":[{"id":"low","label":"Low"},{"id":"high","label":"High"}]
            }]}
        }]}]}));
        let bare = json!({"instanceId":"codex","model":"m"});
        let high =
            json!({"instanceId":"codex","model":"m","options":[{"id":"effort","value":"high"}]});
        assert_eq!(features.effort(&bare, &Value::Null), None);
        assert_eq!(
            features.effort(&high, &Value::Null).as_deref(),
            Some("High")
        );
        assert_eq!(features.effort(&bare, &high).as_deref(), Some("High"));
    }

    #[test]
    fn a_model_the_catalog_lacks_is_named_from_its_slug() {
        assert_eq!(slug_name("claude-opus-4-5"), "Claude Opus 4.5");
        assert_eq!(
            slug_name("claude-sonnet-4-20250514"),
            "Claude Sonnet 4 20250514"
        );
        assert_eq!(slug_name("openai/gpt-5.1-codex"), "openai/GPT-5.1-Codex");
        assert_eq!(slug_name("local-model"), "local-model");
    }
}
