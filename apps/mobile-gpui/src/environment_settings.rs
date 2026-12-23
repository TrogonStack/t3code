use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

/// Which MCP servers come from T3, and which of the agents' own ones T3 keeps off.
#[derive(Default)]
pub struct AgentServers {
    ours: std::collections::HashSet<String>,
    /// None on a server that cannot turn them off.
    off: Option<Vec<String>>,
}

impl AgentServers {
    fn decode(settings: &Value) -> Self {
        let own = settings["mcpServers"].as_object().into_iter().flatten();
        let projects = settings["projectSettingsOverrides"].as_object();
        let projects = projects
            .into_iter()
            .flatten()
            .filter_map(|(_, project)| project["mcpServers"].as_object())
            .flatten()
            .filter(|(_, server)| !server["transport"].is_null());
        Self {
            ours: own.chain(projects).map(|(name, _)| name.clone()).collect(),
            off: settings["disabledAgentMcpServers"]
                .as_array()
                .map(|names| names.iter().filter_map(text).map(str::to_owned).collect()),
        }
    }

    pub fn is_off(&self, name: &str) -> bool {
        !self.ours.contains(name)
            && self
                .off
                .as_ref()
                .is_some_and(|off| off.iter().any(|off| off == name))
    }

    /// The servers that are off once this one is too, or None when it cannot be turned off here.
    /// Codex splits the keys of its overrides on every dot, so a dotted name never matches there.
    pub fn with_off(&self, name: &str) -> Option<Vec<String>> {
        let off = self.off.as_ref()?;
        (!name.contains('.') && !self.ours.contains(name)).then(|| {
            let others = off.iter().filter(|off| *off != name).cloned();
            others.chain([name.to_owned()]).collect()
        })
    }
}

pub struct Info {
    pub environment_id: Option<String>,
    pub file_limit: u64,
    pub scratch_workspace_root: Option<String>,
    pub hides_tags: bool,
    pub settles: bool,
    pub fresh_context: bool,
    pub streams_output: bool,
    pub snoozes: bool,
    pub force_stops: bool,
    pub ends_threads: bool,
    pub watches_requests: bool,
    pub opens_devin: bool,
    /// The environment runs browser tabs of its own, which can be streamed here.
    pub server_browser: bool,
    pub device_support: bool,
    pub preview_tunnel_off: bool,
    pub snooze_presets: Vec<crate::snooze::Preset>,
    /// The servers of agents whose sign-in notices the user turned off, once the settings are known.
    pub dismissed_sign_ins: Option<Vec<String>>,
    pub agent_servers: AgentServers,
    pub threads: crate::thread_controls::Values,
    pub catalog: crate::model_catalog::Catalog,
    pub features: crate::thread_features::Features,
    pub name: Option<String>,
    pub machine_symbol: &'static str,
    pub version: Option<String>,
    pub routes: Vec<Route>,
    pub providers: Vec<Provider>,
    pub limits: Vec<crate::usage_limits::Native>,
}

pub struct Route {
    pub name: &'static str,
    pub address: String,
}

pub struct Provider {
    pub instance: String,
    pub driver: String,
    pub name: String,
    pub status: &'static str,
    pub version: Option<String>,
    pub latest: Option<String>,
    pub update_available: bool,
    pub asks_usage: bool,
    /// Installed, signed in and able to run a turn now.
    pub ready: bool,
    pub offer: crate::provider_commands::Offer,
    pub models: Vec<crate::catalog::Offer>,
    pub badge: Option<ProviderBadge>,
    /// Instances with the same one can take over each other's conversations.
    pub continuation: Option<String>,
    /// Compacts a conversation left idle before it goes on.
    pub compacts_idle: bool,
    efforts: Vec<(String, String)>,
}

impl Provider {
    pub fn model_name<'a>(&'a self, slug: &'a str) -> &'a str {
        self.models
            .iter()
            .find(|model| model.slug == slug)
            .map_or(slug, |model| &model.name)
    }

    pub fn effort_name(&self, effort: &str) -> Option<&str> {
        label(&self.efforts, effort)
    }
}

fn label<'a>(labels: &'a [(String, String)], id: &str) -> Option<&'a str> {
    labels
        .iter()
        .find(|(known, _)| known == id)
        .map(|(_, label)| label.as_str())
}

fn efforts(model: &Value) -> impl Iterator<Item = (String, String)> {
    model["capabilities"]["optionDescriptors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|option| {
            option["type"] == "select"
                && (option["role"] == "reasoning"
                    || matches!(
                        option["id"].as_str(),
                        Some(
                            "reasoningEffort"
                                | "effort"
                                | "reasoning"
                                | "variant"
                                | "reasoning_effort"
                                | "thinking_level"
                                | "thought_level"
                        )
                    ))
        })
        .flat_map(|option| option["options"].as_array().into_iter().flatten())
        .filter_map(|choice| {
            Some((
                choice["id"].as_str()?.to_owned(),
                choice["label"].as_str()?.to_owned(),
            ))
        })
}

pub struct ProviderBadge {
    pub initials: String,
    pub colors: Option<(u32, u32)>,
}

fn idle_compaction<'a>(settings: &'a Value, instance: &str) -> Option<&'a str> {
    settings["providerInstances"][instance]["config"]["idleCompaction"]
        .as_str()
        .filter(|mode| *mode != "default")
        .or_else(|| settings["idleCompaction"].as_str())
        .or_else(|| settings["compactIdleThreads"].as_str())
}

fn display_name(instance: &str, driver: &str, supplied: Option<&str>) -> String {
    let kind = match driver {
        "codex" => "Codex",
        "claudeAgent" => "Claude",
        "cursor" => "Grok Build",
        "grok" => "Grok Build (legacy ACP)",
        "antigravity" => "Antigravity",
        "kiro" => "Kiro",
        "muse" => "Muse Code",
        "acpRegistry" => "ACP Registry",
        "pi" => "Pi",
        "opencode" => "OpenCode",
        _ => driver,
    };
    if let Some(name) = supplied.filter(|name| *name != kind) {
        return name.to_owned();
    }
    if instance == driver {
        return kind.to_owned();
    }
    let mut result = String::new();
    let mut previous = ' ';
    for ch in instance.chars() {
        if ch == '_' || ch == '-' || ch.is_whitespace() {
            previous = ' ';
            continue;
        }
        if !result.is_empty() && (previous == ' ' || previous.is_lowercase() && ch.is_uppercase()) {
            result.push(' ');
        }
        result.push(if previous.is_alphanumeric() {
            ch
        } else {
            ch.to_ascii_uppercase()
        });
        previous = ch;
    }
    if result.is_empty() {
        kind.to_owned()
    } else {
        result
    }
}

fn badge_initials(name: &str) -> String {
    static PUNCTUATION: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[\p{P}&&[^'’]]+").unwrap());
    let spaced = PUNCTUATION.replace_all(name, " ");
    let mut words = spaced
        .split_whitespace()
        .map(|word| word.trim_matches(['\'', '’']))
        .filter(|word| !word.is_empty());
    let Some(first) = words.next() else {
        return String::new();
    };
    let mut glyphs = first.graphemes(true);
    let initial = glyphs.next().unwrap_or_default();
    let next = if let Some(second) = words.next() {
        second.graphemes(true).next()
    } else {
        let mut lower = initial.ends_with(char::is_lowercase);
        let second = glyphs.clone().next();
        glyphs
            .find(|glyph| {
                let hump = lower && glyph.starts_with(char::is_uppercase);
                lower = glyph.ends_with(char::is_lowercase);
                hump
            })
            .or(second)
    };
    format!("{initial}{}", next.unwrap_or_default()).to_uppercase()
}

fn badge_colors(value: &str) -> Option<(u32, u32)> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let color = u32::from_str_radix(hex, 16).ok()?;
    let channel = |shift: u32| {
        let c = f64::from((color >> shift) & 255) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let l = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
    let ink = if (l + 0.05) / 0.05 >= 1.05 / (l + 0.05) {
        0
    } else {
        0xffffff
    };
    Some((color, ink))
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

impl Info {
    pub fn decode(config: &Value) -> Self {
        let environment = &config["environment"];
        let mut routes = Vec::new();
        for endpoint in config["directEndpoints"].as_array().into_iter().flatten() {
            let name = match endpoint["kind"].as_str() {
                Some("tailnet") => "Tailscale",
                Some("lan") => "LAN",
                _ => continue,
            };
            // Advertised endpoints are display hints. Only the paired route carries requests.
            let Some(url) = text(&endpoint["httpBaseUrl"]).and_then(|s| url::Url::parse(s).ok())
            else {
                continue;
            };
            if !matches!(url.scheme(), "http" | "https")
                || url.host().is_none()
                || url.query().is_some()
                || url.fragment().is_some()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                continue;
            }
            let address = url.as_str().trim_end_matches('/');
            if !routes.iter().any(|r: &Route| r.address == address) {
                routes.push(Route {
                    name,
                    address: address.to_owned(),
                });
            }
        }
        let allowed = &config["managedPolicy"]["limits"]["providers"]["allowedDrivers"];
        let providers = config["providers"]
            .as_array()
            .map_or(&[][..], |v| v.as_slice());
        let providers = providers
            .iter()
            .filter_map(|p| {
                let instance = text(&p["instanceId"])?;
                let driver = text(&p["driver"])?;
                if !allowed.is_null() && !allowed.as_array()?.iter().any(|v| v == driver) {
                    return None;
                }
                let instance_settings = &config["settings"]["providerInstances"][instance];
                let status = if p["enabled"] == false
                    || instance_settings["enabled"] == false
                    || instance_settings["config"]["enabled"] == false
                {
                    "Turned off"
                } else if p["installed"] == false {
                    "Not installed"
                } else if p["availability"] == "unavailable" {
                    "Unavailable"
                } else {
                    match p["auth"]["status"].as_str() {
                        Some("authenticated") => "Signed in",
                        Some("unauthenticated") => "Not signed in",
                        _ => "Sign-in status unknown",
                    }
                };
                let advisory = &p["versionAdvisory"];
                let name = display_name(instance, driver, text(&p["displayName"]));
                let colors = text(&p["accentColor"]).and_then(badge_colors);
                // Disabled instances still distinguish older threads, but don't
                // force the only enabled account to carry a badge.
                let shared = providers.iter().any(|other| {
                    other["driver"] == driver
                        && other["instanceId"] != instance
                        && (p["enabled"] == false || other["enabled"] != false)
                });
                let models = || p["models"].as_array().into_iter().flatten();
                let mut levels: Vec<(String, String)> = models().flat_map(efforts).collect();
                levels.sort();
                levels.dedup_by(|a, b| a.0 == b.0);
                Some(Provider {
                    efforts: levels,
                    instance: instance.to_owned(),
                    driver: driver.to_owned(),
                    badge: (colors.is_some() || shared).then(|| ProviderBadge {
                        initials: badge_initials(&name),
                        colors,
                    }),
                    name,
                    status,
                    version: text(p.get("installedVersion").unwrap_or(&p["version"]))
                        .map(str::to_owned),
                    latest: text(&advisory["latestVersion"]).map(str::to_owned),
                    update_available: advisory["status"] == "behind_latest",
                    ready: p["installed"] == true
                        && p["status"] == "ready"
                        && p["auth"]["status"] != "unauthenticated"
                        && p["availability"] != "unavailable",
                    offer: crate::provider_commands::Offer::read(p),
                    models: crate::catalog::offers(p),
                    continuation: text(&p["continuation"]["groupKey"]).map(str::to_owned),
                    compacts_idle: idle_compaction(&config["settings"], instance) != Some("off")
                        && p["slashCommands"].as_array().is_some_and(|commands| {
                            commands.iter().any(|command| command["name"] == "compact")
                        }),
                    asks_usage: p["enabled"] == true && instance_settings["usageAccess"].is_null(),
                })
            })
            .collect();
        Self {
            environment_id: text(&environment["environmentId"]).map(str::to_owned),
            file_limit: environment["capabilities"]["fileAttachments"]["maxUploadBytes"]
                .as_u64()
                .unwrap_or(0),
            scratch_workspace_root: text(&config["scratchWorkspaceRoot"]).map(str::to_owned),
            hides_tags: crate::shell_model::hidden_tags(&config["settings"])
                .next()
                .is_some(),
            settles: environment["capabilities"]["threadSettlement"] == true,
            fresh_context: environment["capabilities"]["freshContext"] == true,
            streams_output: environment["capabilities"]["commandOutputStreaming"] == true,
            snoozes: environment["capabilities"]["threadSnooze"] == true,
            force_stops: environment["capabilities"]["threadForceStop"] == true,
            ends_threads: environment["capabilities"]["threadStop"] == true,
            watches_requests: environment["capabilities"]["threadPullRequestWatch"] == true,
            opens_devin: config["availableEditors"]
                .as_array()
                .is_some_and(|editors| editors.iter().any(|editor| editor == "devin")),
            server_browser: environment["capabilities"]["serverBrowser"] == true,
            device_support: config["settings"]["enableDeviceSupport"] == true,
            preview_tunnel_off: config["settings"]["enablePreviewTunnel"] != true
                || config["managedPolicy"]["limits"]["previewTunnel"] == false,
            snooze_presets: crate::snooze::presets(&config["settings"]),
            dismissed_sign_ins: config["settings"]["dismissedMcpSignIns"]
                .as_array()
                .map(|names| names.iter().filter_map(text).map(str::to_owned).collect()),
            agent_servers: AgentServers::decode(&config["settings"]),
            threads: crate::thread_controls::Values::decode(config),
            catalog: crate::model_catalog::Catalog::decode(config),
            features: crate::thread_features::Features::decode(config),
            name: text(&environment["label"]).map(str::to_owned),
            machine_symbol: match text(&config["settings"]["environmentIcon"])
                .or_else(|| text(&environment["platform"]["machine"]))
            {
                Some("cloud") => "cloud",
                Some("linux") => "terminal",
                Some("desktop") => "desktopcomputer",
                Some("laptop") => "laptopcomputer",
                Some("mac-mini") => "macmini",
                Some("mac-studio") => "macstudio",
                _ => "server.rack",
            },
            version: text(&environment["serverVersion"]).map(str::to_owned),
            routes,
            providers,
            limits: crate::provider_limits::decode_limits(config).unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_agents_own_servers_can_be_turned_off() {
        let servers = AgentServers::decode(&json!({
            "mcpServers": {"mine": {}},
            "projectSettingsOverrides": {"p": {"mcpServers": {
                "shared": {"transport": {"type": "http"}},
                "flag": {"enabled": false}
            }}},
            "disabledAgentMcpServers": ["old", "mine"]
        }));
        assert!(servers.is_off("old") && !servers.is_off("mine"));
        assert_eq!(servers.with_off("flag").unwrap(), ["old", "mine", "flag"]);
        assert_eq!(servers.with_off("old").unwrap(), ["mine", "old"]);
        for name in ["mine", "shared", "a.b"] {
            assert!(servers.with_off(name).is_none());
        }
        assert!(AgentServers::decode(&json!({})).with_off("flag").is_none());
    }

    #[test]
    fn config_keeps_scoped_instances_and_only_safe_route_labels() {
        let info = Info::decode(&json!({
            "environment":{"label":"Studio","serverVersion":"1.0","platform":{"machine":"mac-studio"}},
            "managedPolicy":{"limits":{"providers":{"allowedDrivers":["codex"]}}},
            "directEndpoints":[
                {"kind":"tailnet","httpBaseUrl":"https://one.test/"},
                {"kind":"lan","httpBaseUrl":"https://one.test"},
                {"kind":"lan","httpBaseUrl":"https://two.test/?unused=1"},
                {"kind":"lan","httpBaseUrl":"file:///invalid"}
            ],
            "providers":[
                {"instanceId":"one","driver":"codex","displayName":"Codex (home)","accentColor":"#112233","enabled":true,"auth":{"status":"authenticated"},"version":"1","installedVersion":"2"},
                {"instanceId":"two","driver":"codex","displayName":"WorkPro","enabled":true,"auth":{"status":"unauthenticated"}},
                {"instanceId":"three","driver":"other"}
            ]
        }));
        assert_eq!(info.name.as_deref(), Some("Studio"));
        assert_eq!(info.machine_symbol, "macstudio");
        assert_eq!(info.routes.len(), 1);
        assert_eq!(info.routes[0].name, "Tailscale");
        assert_eq!(info.routes[0].address, "https://one.test");
        assert_eq!(info.providers.len(), 2);
        assert_eq!(info.providers[0].status, "Signed in");
        assert_eq!(info.providers[0].version.as_deref(), Some("2"));
        assert_eq!(info.providers[1].status, "Not signed in");
        let first = info.providers[0].badge.as_ref().unwrap();
        assert_eq!(first.initials, "CH");
        assert_eq!(first.colors, Some((0x112233, 0xffffff)));
        assert_eq!(info.providers[1].badge.as_ref().unwrap().initials, "WP");
        let other = Info::decode(&json!({
            "settings":{"environmentIcon":"cloud"},
            "environment":{"platform":{"machine":"laptop"}},
            "providers":[
                {"instanceId":"one","driver":"codex","accentColor":"#xyz","enabled":true},
                {"instanceId":"codex-old","driver":"codex","displayName":"Codex","enabled":false}
            ]
        }));
        assert_eq!(other.machine_symbol, "cloud");
        assert!(other.providers[0].badge.is_none());
        assert_eq!(other.providers[1].badge.as_ref().unwrap().initials, "CO");
    }
}
