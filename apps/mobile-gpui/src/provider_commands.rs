//! The skills and slash commands a provider offers, per working folder.
//! Ported from packages/client-runtime `providerSkills`.
use crate::composer_trigger::{Named, rank_skills, score_slash_skill};
use serde_json::Value;
use std::collections::HashSet;

const FRESH_MS: i64 = 5 * 60_000;

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub display: Option<String>,
    /// The file with its instructions, when it is one.
    pub path: Option<String>,
    short: Option<String>,
    description: Option<String>,
    enabled: bool,
    by_people: bool,
    /// The SF Symbol for where the skill comes from.
    pub symbol: &'static str,
}

impl Skill {
    fn read(value: &Value) -> Option<Self> {
        let path = value["path"]
            .as_str()
            .unwrap_or_default()
            .replace('\\', "/");
        let scope = value["scope"].as_str().unwrap_or_default();
        let plugin = ["/.codex/plugins/", "/.agents/plugins/"]
            .iter()
            .any(|part| path.contains(part));
        let symbol = if plugin {
            "square.grid.2x2"
        } else {
            match scope.trim().to_lowercase().as_str() {
                "repo" | "repository" | "project" | "workspace" | "local" => "folder",
                "user" | "personal" => "person.crop.circle",
                "system" => "gearshape",
                _ => "cube",
            }
        };
        Some(Self {
            name: value["name"]
                .as_str()
                .filter(|name| !name.is_empty())?
                .to_owned(),
            display: text(&value["displayName"]),
            path: text(&value["path"]).filter(|path| {
                let scheme = path.split_once("://").map(|(scheme, _)| scheme);
                scheme.is_none_or(|scheme| scheme.contains('/'))
            }),
            short: text(&value["shortDescription"]),
            description: text(&value["description"]),
            enabled: value["enabled"] == true,
            by_people: value["userInvocable"] != false,
            symbol,
        })
    }

    pub fn title(&self) -> &str {
        self.display.as_deref().unwrap_or(&self.name)
    }

    pub fn detail(&self) -> &str {
        self.short
            .as_deref()
            .or(self.description.as_deref())
            .unwrap_or_default()
    }

    fn key(&self) -> String {
        self.name.trim().to_lowercase()
    }

    fn named(&self) -> Named<'_> {
        Named {
            name: &self.name,
            display: self.display.as_deref(),
            short: self.short.as_deref(),
            description: self.description.as_deref(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    commands: Vec<Command>,
    skills: Vec<Skill>,
}

impl Catalog {
    fn read(value: &Value) -> Self {
        let list = |key: &str| value[key].as_array().into_iter().flatten();
        Self {
            commands: list("slashCommands")
                .filter_map(|command| {
                    Some(Command {
                        name: command["name"].as_str()?.to_owned(),
                        description: text(&command["description"]).unwrap_or_default(),
                    })
                })
                .collect(),
            skills: list("skills").filter_map(Skill::read).collect(),
        }
    }

    pub fn every_skill(&self) -> &[Skill] {
        &self.skills
    }

    /// Claude Code lists each skill as a command too, and the skill is the one to show.
    pub fn commands(&self) -> impl Iterator<Item = &Command> {
        let skills: HashSet<_> = self
            .skills
            .iter()
            .filter(|skill| skill.enabled && skill.by_people)
            .map(Skill::key)
            .collect();
        self.commands
            .iter()
            .filter(move |command| !skills.contains(&command.name.trim().to_lowercase()))
    }

    fn invocable(&self) -> Vec<&Skill> {
        let mut seen = HashSet::new();
        self.skills
            .iter()
            .filter(|skill| skill.enabled && skill.by_people)
            .filter(|skill| seen.insert(skill.key()))
            .collect()
    }

    /// The skills under the `/` menu's commands.
    pub fn slash_skills(&self, query: &str) -> Vec<&Skill> {
        let mut found: Vec<_> = self
            .invocable()
            .into_iter()
            .filter_map(|skill| Some((score_slash_skill(&skill.named(), query)?, skill)))
            .collect();
        found.sort_by_key(|(score, _)| *score);
        found.into_iter().map(|(_, skill)| skill).collect()
    }

    pub fn skills(&self, query: &str) -> Vec<&Skill> {
        let skills = self.invocable();
        let names: Vec<_> = skills.iter().map(|skill| skill.named()).collect();
        rank_skills(&names, query)
            .into_iter()
            .map(|at| skills[at])
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Workspace {
    folder: String,
    checked_ms: Option<i64>,
    pending: bool,
    catalog: Catalog,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    base: Catalog,
    workspaces: Vec<Workspace>,
}

impl Offer {
    pub fn read(provider: &Value) -> Self {
        Self {
            base: Catalog::read(provider),
            workspaces: provider["workspaceSnapshots"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|snapshot| {
                    Some(Workspace {
                        folder: snapshot["cwd"].as_str()?.to_owned(),
                        checked_ms: crate::shell_model::at(snapshot, "checkedAt"),
                        pending: snapshot["slashCommandsPending"] == true
                            || snapshot["modelsPending"] == true,
                        catalog: Catalog::read(snapshot),
                    })
                })
                .collect(),
        }
    }

    fn workspace(&self, folder: Option<&str>) -> Option<&Workspace> {
        let folder = folder?;
        self.workspaces.iter().find(|w| w.folder == folder)
    }

    pub fn at(&self, folder: Option<&str>) -> &Catalog {
        self.workspace(folder)
            .map_or(&self.base, |workspace| &workspace.catalog)
    }

    /// Whether the server scanned this folder recently and found everything.
    pub fn current(&self, folder: &str, now_ms: i64) -> bool {
        self.workspace(Some(folder)).is_some_and(|workspace| {
            !workspace.pending
                && workspace
                    .checked_ms
                    .is_some_and(|checked| now_ms - checked < FRESH_MS)
        })
    }
}

/// When a folder's skills were last asked for, so typing never repeats a scan.
#[derive(Default)]
pub struct Scan {
    folder: Option<(String, String)>,
    asked_ms: i64,
    attempts: u8,
}

impl Scan {
    pub fn due(&mut self, instance: &str, folder: &str, offer: &Offer, now_ms: i64) -> bool {
        const RETRY_MS: i64 = 10_000;
        const ATTEMPTS: u8 = 3;
        let same = self
            .folder
            .as_ref()
            .is_some_and(|(a, b)| a == instance && b == folder);
        if !same {
            *self = Self {
                folder: Some((instance.to_owned(), folder.to_owned())),
                ..Self::default()
            };
        }
        if offer.current(folder, now_ms) {
            self.attempts = 0;
            return false;
        }
        let age = now_ms - self.asked_ms;
        if age >= FRESH_MS {
            self.attempts = 0;
        } else if self.attempts >= ATTEMPTS || (self.attempts > 0 && age < RETRY_MS) {
            return false;
        }
        self.asked_ms = now_ms;
        self.attempts += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn provider() -> Value {
        json!({
            "slashCommands":[{"name":"compact","description":"Shrink"},{"name":"Review"}],
            "skills":[
                {"name":"review","path":"/home/u/.agents/plugins/a","enabled":true,"description":"Long","shortDescription":"Short"},
                {"name":"Review","path":"/x","enabled":true},
                {"name":"agent-only","path":"/x","scope":"user","enabled":true,"userInvocable":false},
                {"name":"off","path":"/x","enabled":false}
            ],
            "workspaceSnapshots":[{"cwd":"/repo","checkedAt":"2026-01-01T00:00:00.000Z",
                "slashCommands":[{"name":"ship"}],"skills":[]}]
        })
    }

    #[test]
    fn a_folder_with_its_own_scan_replaces_the_providers_list() {
        let offer = Offer::read(&provider());
        let names = |folder| {
            let commands = offer.at(folder).commands();
            commands.map(|c| c.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names(None), ["compact"]);
        assert_eq!(names(Some("/elsewhere")), ["compact"]);
        assert_eq!(names(Some("/repo")), ["ship"]);
        let skills = |found: Vec<&Skill>| found.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(skills(offer.at(None).slash_skills("skill")), ["review"]);
        assert_eq!(skills(offer.at(None).skills("")), ["review"]);
        let review = offer.at(None).skills("")[0];
        assert_eq!(
            (review.symbol, review.detail()),
            ("square.grid.2x2", "Short")
        );
    }

    #[test]
    fn a_stale_folder_is_scanned_again_but_never_on_every_key() {
        let offer = Offer::read(&provider());
        let checked =
            crate::shell_model::at(&provider()["workspaceSnapshots"][0], "checkedAt").unwrap();
        let mut scan = Scan::default();
        assert!(!scan.due("claude", "/repo", &offer, checked + 1));
        let now = checked + FRESH_MS;
        assert!(scan.due("claude", "/repo", &offer, now));
        assert!(!scan.due("claude", "/repo", &offer, now + 9_999));
        assert!(scan.due("claude", "/repo", &offer, now + 10_000));
        assert!(scan.due("claude", "/repo", &offer, now + 20_000));
        assert!(!scan.due("claude", "/repo", &offer, now + 40_000));
        assert!(scan.due("claude", "/other", &offer, now + 40_001));
    }
}
