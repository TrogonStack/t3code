//! The thread list read model: a plain reduction of `orchestration.subscribeShell` items.

use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadRow {
    pub id: String,
    pub title: String,
    pub project_id: String,
    pub project: String,
    pub writable: bool,
    pub status: String,
    pub updated_ms: Option<i64>,
    pub provider: String,
    pub pinned: bool,
    pub state: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub root: String,
    pub default_model: Option<(String, String)>,
}

impl Project {
    fn read(project: &Value) -> Option<Self> {
        let model = &project["defaultModelSelection"];
        Some(Self {
            id: text(project, "id")?.into(),
            title: text(project, "title")?.into(),
            root: text(project, "workspaceRoot").unwrap_or_default().into(),
            default_model: text(model, "instanceId")
                .zip(text(model, "model"))
                .map(|(instance, slug)| (instance.into(), slug.into())),
        })
    }
}

fn present(thread: &Value, key: &str) -> bool {
    thread.get(key).is_some_and(|v| !v.is_null())
}

fn state(thread: &Value) -> Option<&'static str> {
    match text(thread, "activityRunStatus") {
        Some("preparing" | "starting" | "running") => return Some("Working"),
        Some("waiting") => return Some("Waiting"),
        _ => {}
    }
    if present(thread, "pendingRuntimeRequest") {
        return Some("Waiting");
    }
    if present(thread, "lastError") {
        return Some("Failed");
    }
    if present(thread, "settledAt") || present(thread, "latestRunCompletedAt") {
        return Some("Done");
    }
    None
}

#[derive(Default)]
pub struct Shell {
    projects: HashMap<String, Project>,
    threads: HashMap<String, Value>,
    sequence: i64,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn listed(thread: &Value) -> bool {
    ["archivedAt", "deletedAt"]
        .iter()
        .all(|key| thread.get(key).is_none_or(Value::is_null))
}

impl Shell {
    pub fn projects(&self) -> Vec<Project> {
        let mut projects: Vec<_> = self.projects.values().cloned().collect();
        projects.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));
        projects
    }

    pub fn has_project(&self, id: &str) -> bool {
        self.projects.contains_key(id)
    }

    pub fn message_running(&self, id: &str) -> Option<bool> {
        let thread = self.threads.get(id)?;
        crate::compose::accepts_messages(thread).then(|| present(thread, "activeRunId"))
    }

    pub fn apply(&mut self, item: &Value) -> bool {
        match text(item, "kind") {
            Some("snapshot") => {
                let snapshot = &item["snapshot"];
                let list = |key: &str| snapshot.get(key).and_then(Value::as_array).cloned();
                let projects = list("projects")
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Project::read)
                    .map(|p| (p.id.clone(), p))
                    .collect::<Vec<_>>();
                // A follow-up snapshot carrying resolved identity roots only enriches projects.
                let enrichment = item
                    .get("resolvedRepositoryIdentityRoots")
                    .and_then(Value::as_array)
                    .is_some_and(|roots| !roots.is_empty());
                if enrichment {
                    self.projects.extend(projects);
                    return true;
                }
                self.projects = projects.into_iter().collect();
                self.threads = list("threads")
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|t| Some((text(&t, "id")?.to_owned(), t)))
                    .collect();
                self.sequence = snapshot
                    .get("snapshotSequence")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                true
            }
            Some(
                kind
                @ ("project.updated" | "project.removed" | "thread.updated" | "thread.removed"),
            ) => {
                if !self.advance(item) {
                    return false;
                }
                match kind {
                    "project.updated" => {
                        if let Some(project) = Project::read(&item["project"]) {
                            self.projects.insert(project.id.clone(), project);
                        }
                    }
                    "project.removed" => {
                        if let Some(id) = text(item, "projectId") {
                            self.projects.remove(id);
                        }
                    }
                    "thread.updated" => {
                        let thread = &item["thread"];
                        if let Some(id) = text(thread, "id") {
                            if text(item, "location") == Some("archive") {
                                self.threads.remove(id);
                            } else {
                                self.threads.insert(id.to_owned(), thread.clone());
                            }
                        }
                    }
                    _ => {
                        if let Some(id) = text(item, "threadId") {
                            self.threads.remove(id);
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn advance(&mut self, item: &Value) -> bool {
        let Some(sequence) = item.get("sequence").and_then(Value::as_i64) else {
            return false;
        };
        if sequence <= self.sequence {
            return false;
        }
        self.sequence = sequence;
        true
    }

    /// Most recently updated first.
    pub fn rows(&self) -> Vec<ThreadRow> {
        let mut rows: Vec<ThreadRow> = self
            .threads
            .values()
            .filter(|thread| listed(thread))
            .map(|thread| ThreadRow {
                id: text(thread, "id").unwrap_or_default().to_owned(),
                title: text(thread, "title").unwrap_or_default().to_owned(),
                project_id: text(thread, "projectId").unwrap_or_default().to_owned(),
                writable: crate::compose::accepts_messages(thread),
                project: text(thread, "projectId")
                    .and_then(|id| self.projects.get(id))
                    .map(|p| p.title.clone())
                    .unwrap_or_default(),
                status: text(thread, "status").unwrap_or("idle").to_owned(),
                updated_ms: text(thread, "updatedAt").and_then(timestamp_ms),
                provider: text(thread, "providerInstanceId")
                    .unwrap_or_default()
                    .to_owned(),
                pinned: present(thread, "pinnedAt"),
                state: state(thread),
            })
            .collect();
        rows.sort_by(|a, b| {
            b.updated_ms
                .cmp(&a.updated_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        rows
    }
}

/// Epoch milliseconds of `2026-06-20T00:00:00.000Z` (UTC, optional fraction).
pub fn timestamp_ms(text: &str) -> Option<i64> {
    let num = |from: usize, len: usize| text.get(from..from + len)?.parse::<i64>().ok();
    let (year, month, day) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (hour, minute, second) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    let millis = text
        .get(19..)
        .and_then(|rest| rest.strip_prefix('.'))
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .take(3)
                .collect::<String>()
        })
        .filter(|digits| !digits.is_empty())
        .map_or(0, |digits| {
            digits.parse::<i64>().unwrap_or(0) * 10_i64.pow(3 - digits.len() as u32)
        });
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + millis)
}

pub fn relative_time(updated_ms: Option<i64>, now_ms: i64) -> String {
    let Some(updated) = updated_ms else {
        return String::new();
    };
    let seconds = ((now_ms - updated) / 1000).max(0);
    match seconds {
        0..=59 => "now".to_owned(),
        60..=3599 => format!("{}m", seconds / 60),
        3600..=86_399 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNAPSHOT: &str = include_str!("../../desktop-gpui/tests/fixtures/shell-snapshot.json");
    const THREAD_UPDATED: &str =
        include_str!("../../desktop-gpui/tests/fixtures/shell-thread-updated.json");

    fn item(text: &str) -> Value {
        serde_json::from_str(text).expect("fixture")
    }

    #[test]
    fn snapshot_then_thread_update_lists_threads_with_their_project() {
        let mut shell = Shell::default();
        assert!(shell.apply(&item(SNAPSHOT)));
        let rows = shell.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].project, "Project");
        assert!(shell.apply(&item(THREAD_UPDATED)));
        assert_eq!(shell.rows().len(), 2);
        assert!(
            !shell.apply(&item(THREAD_UPDATED)),
            "stale sequence is ignored"
        );
    }

    #[test]
    fn find_tracks_project_renames_and_preserves_thread_identity_and_order() {
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "threads":[
                {"id":"a","projectId":"p","title":"Schedule"},
                {"id":"b","projectId":"q","title":"CAFÉ menu","updatedAt":"2026-06-20T00:00:00Z"},
                {"id":"c","projectId":"q","title":"Schedule"}
            ],
            "projects":[{"id":"p","title":"Café"}]
        }}));
        let ids = |shell: &Shell, query: &str| {
            crate::search::Results::default()
                .ranked(shell.rows().iter(), query, 0)
                .into_iter()
                .map(|row| row.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&shell, "  café "), ["b", "a"]);
        shell.apply(&serde_json::json!({"kind":"project.updated","sequence":1,
            "project":{"id":"p","title":"Bakery"}}));
        assert_eq!(ids(&shell, "café"), ["b"]);
        assert!(ids(&shell, "missing").is_empty());
        assert_eq!(ids(&shell, "  "), ["b", "a", "c"]);
    }

    #[test]
    fn removal_drops_the_thread() {
        let mut shell = Shell::default();
        shell.apply(&item(SNAPSHOT));
        let id = shell.rows()[0].id.clone();
        let removed = serde_json::json!({"kind":"thread.removed","sequence":99,"threadId":id,"location":"active"});
        assert!(shell.apply(&removed));
        assert!(shell.rows().is_empty());
    }

    #[test]
    fn an_enrichment_snapshot_keeps_the_threads() {
        let mut shell = Shell::default();
        shell.apply(
            &serde_json::json!({"kind":"snapshot","snapshot":{"snapshotSequence":1,
            "threads":[{"id":"t","projectId":"p","title":"x"}],"projects":[]}}),
        );
        shell.apply(
            &serde_json::json!({"kind":"snapshot","resolvedRepositoryIdentityRoots":["/r"],
            "snapshot":{"snapshotSequence":1,"threads":[],"projects":[{"id":"p","title":"Proj"}]}}),
        );
        let rows = shell.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].project, "Proj");
    }

    #[test]
    fn timestamps_and_relative_time() {
        assert_eq!(timestamp_ms("1970-01-01T00:00:01.500Z"), Some(1500));
        assert_eq!(
            timestamp_ms("2026-06-20T00:00:00.000Z"),
            Some(1_781_913_600_000)
        );
        assert_eq!(relative_time(Some(0), 90_000), "1m");
        assert_eq!(relative_time(Some(0), 3 * 86_400_000), "3d");
    }
}
