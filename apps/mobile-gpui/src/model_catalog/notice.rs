//! Models a provider would offer after an update of its command line tool.

use serde_json::Value;

const STABLE_CASK: &str = "brew upgrade --cask claude-code";
const SWITCH_CASK: &str =
    "brew uninstall --cask claude-code && brew install --cask claude-code@latest";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Updates {
    models: Vec<(String, String, String)>,
    driver: String,
    latest: Option<String>,
    command: Option<String>,
}

/// `text` has the slots `{names}`, `{version}`, `{providerName}`, `{latestVersion}` and `{command}`.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateNotice {
    pub text: &'static str,
    pub names: Vec<String>,
    slots: Vec<(&'static str, String)>,
}

impl UpdateNotice {
    pub fn fill(&self, text: &str, names: &str) -> String {
        self.slots
            .iter()
            .fold(text.replace("{names}", names), |text, (slot, value)| {
                text.replace(slot, value)
            })
    }
}

/// A release sorts after the previews that led to it.
fn parse(version: &str) -> Option<([u64; 3], bool)> {
    let version = version.trim().trim_start_matches('v');
    let version = version.split('+').next()?;
    let (core, release) = version
        .split_once('-')
        .map_or((version, true), |(core, _)| (core, false));
    let mut parts = core.split('.').map(|part| part.parse().ok());
    let numbers = [
        parts.next()??,
        parts.next().unwrap_or(Some(0))?,
        parts.next().unwrap_or(Some(0))?,
    ];
    parts.next().is_none().then_some((numbers, release))
}

fn with_v(version: &str) -> String {
    format!("v{}", version.trim_start_matches('v'))
}

impl Updates {
    pub fn decode(provider: &Value) -> Self {
        let advisory = &provider["versionAdvisory"];
        Self {
            models: super::list(&provider["updateRequiredModels"])
                .filter_map(|model| {
                    Some((
                        super::text(&model["slug"])?,
                        super::text(&model["name"])?,
                        super::text(&model["minVersion"])?,
                    ))
                })
                .collect(),
            driver: super::text(&provider["driver"]).unwrap_or_default(),
            latest: super::text(&advisory["latestVersion"]),
            command: super::text(&advisory["updateCommand"]),
        }
    }

    pub fn any(&self) -> bool {
        !self.models.is_empty()
    }

    pub fn needs(&self, slug: &str) -> bool {
        self.models.iter().any(|(known, ..)| known == slug)
    }

    pub fn notice(&self, query: &str) -> Option<UpdateNotice> {
        let query = query.trim().to_lowercase();
        let models: Vec<_> = self
            .models
            .iter()
            .filter(|(slug, name, _)| {
                name.to_lowercase().contains(&query) || slug.to_lowercase().contains(&query)
            })
            .collect();
        let needed = models
            .iter()
            .map(|(_, _, version)| version)
            .max_by_key(|version| parse(version))?;
        let latest = self
            .latest
            .as_ref()
            .filter(|latest| match (parse(latest), parse(needed)) {
                (Some(latest), Some(needed)) => latest < needed,
                _ => false,
            });
        let codex = self.driver == "codex";
        let text = match latest {
            Some(_)
                if self.driver == "claudeAgent" && self.command.as_deref() == Some(STABLE_CASK) =>
            {
                "Using {names} requires {providerName} {version} or newer, but the claude-code Homebrew cask only has {latestVersion}. Switch to the claude-code@latest cask: {command}"
            }
            Some(_) if codex => {
                "Using {names} requires the Codex CLI {version} or newer, but the newest this install can update to is {latestVersion}. Install the Codex CLI another way or wait for a newer release."
            }
            Some(_) => {
                "Using {names} requires {providerName} {version} or newer, but the newest this install can update to is {latestVersion}. Install {providerName} another way or wait for a newer release."
            }
            None if codex => "Update the Codex CLI to {version} or newer to use {names}.",
            None => "Update {providerName} to {version} or newer to use {names}.",
        };
        let provider = match self.driver.as_str() {
            "claudeAgent" => "Claude Code",
            "antigravity" => "Antigravity",
            "codex" => "Codex",
            "cursor" => "Grok Build",
            "grok" => "Grok Build (legacy ACP)",
            "kiro" => "Kiro",
            "muse" => "Muse Code",
            "acpRegistry" => "ACP Registry",
            "pi" => "Pi",
            "opencode" => "OpenCode",
            driver => driver,
        };
        Some(UpdateNotice {
            text,
            names: models.iter().map(|(_, name, _)| name.clone()).collect(),
            slots: vec![
                ("{providerName}", provider.to_owned()),
                ("{version}", with_v(needed)),
                (
                    "{latestVersion}",
                    latest.map(|v| with_v(v)).unwrap_or_default(),
                ),
                ("{command}", SWITCH_CASK.to_owned()),
            ],
        })
    }
}
